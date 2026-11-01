use std::{
    env, io,
    path::{Path, PathBuf},
    time::Instant,
};

use reco_core::application_core::{
    domain::{AudioFrame, NORMALIZED_SAMPLE_RATE, VAD_FRAME_SAMPLES},
    media::{NormalizedFileDecoder, PcmNormalizer},
    vad::{ProbabilityModel, SileroOnnx},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

const MEASURED_REPEATS: usize = 3;
const NORMALIZER_INPUT_CHUNK_FRAMES: usize = 2_048;
const VAD_WARMUP_FRAMES: usize = 32;

#[derive(Debug)]
struct Arguments {
    vad_frames: usize,
    wav_path: PathBuf,
}

#[derive(Serialize)]
struct Report {
    measured_repeats: usize,
    warmup_repeats: usize,
    vad: BenchmarkResult,
    decoder: BenchmarkResult,
    normalizers: Vec<BenchmarkResult>,
}

#[derive(Serialize)]
struct BenchmarkResult {
    name: String,
    load_ms: f64,
    processing_ms: f64,
    frames_per_second: f64,
    audio_seconds: f64,
    output_checksum: String,
}

#[derive(Default)]
struct FrameStats {
    frames: u64,
    samples: u64,
    digest: Sha256,
}

impl FrameStats {
    fn push(&mut self, frame: AudioFrame) {
        self.frames += 1;
        self.samples += frame.samples.len() as u64;
        self.digest.update(frame.start_sample.to_le_bytes());
        self.digest
            .update((frame.samples.len() as u64).to_le_bytes());
        for sample in frame.samples {
            self.digest.update(sample.to_bits().to_le_bytes());
        }
    }

    fn finish(self) -> (u64, u64, String) {
        (
            self.frames,
            self.samples,
            format!("{:x}", self.digest.finalize()),
        )
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        eprintln!("usage: runtime-performance --vad-frames N --wav PATH");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let arguments =
        parse_arguments().map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let vad_asset =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/vad/silero_vad.onnx");

    let report = Report {
        measured_repeats: MEASURED_REPEATS,
        warmup_repeats: 1,
        vad: benchmark_vad(&vad_asset, arguments.vad_frames)?,
        decoder: benchmark_decoder(&arguments.wav_path)?,
        normalizers: benchmark_normalizers()?,
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn parse_arguments() -> Result<Arguments, String> {
    let mut arguments = env::args().skip(1);
    let mut vad_frames = None;
    let mut wav_path = None;

    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--vad-frames" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--vad-frames requires a positive integer".to_owned())?;
                let value = value
                    .parse::<usize>()
                    .map_err(|_| "--vad-frames must be a positive integer".to_owned())?;
                if value == 0 {
                    return Err("--vad-frames must be greater than zero".into());
                }
                vad_frames = Some(value);
            }
            "--wav" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--wav requires a path".to_owned())?;
                if value.is_empty() {
                    return Err("--wav requires a non-empty path".into());
                }
                wav_path = Some(PathBuf::from(value));
            }
            "--help" | "-h" => {
                return Err("usage: runtime-performance --vad-frames N --wav PATH".into());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(Arguments {
        vad_frames: vad_frames.ok_or_else(|| "--vad-frames is required".to_owned())?,
        wav_path: wav_path.ok_or_else(|| "--wav is required".to_owned())?,
    })
}

fn benchmark_vad(
    path: &Path,
    frame_count: usize,
) -> Result<BenchmarkResult, Box<dyn std::error::Error>> {
    let load_started = Instant::now();
    let mut model = SileroOnnx::load(path)?;
    let load_ms = elapsed_ms(load_started);
    let input = fixed_vad_frame();

    for _ in 0..VAD_WARMUP_FRAMES.min(frame_count) {
        model.probability(&input)?;
    }

    let mut processing_ms = 0.0;
    let mut measured_frames = 0_u64;
    let mut measured_audio_seconds = 0.0;
    let mut output_checksum = None;
    for _ in 0..MEASURED_REPEATS {
        model.reset();
        let mut digest = Sha256::new();
        let started = Instant::now();
        for _ in 0..frame_count {
            let probability = model.probability(&input)?;
            digest.update(probability.to_bits().to_le_bytes());
        }
        processing_ms += elapsed_ms(started);
        let checksum = format!("{:x}", digest.finalize());
        if let Some(expected) = &output_checksum {
            if expected != &checksum {
                return Err("VAD output checksum changed between repeats".into());
            }
        } else {
            output_checksum = Some(checksum);
        }
        measured_frames += frame_count as u64;
        measured_audio_seconds =
            frame_count as f64 * VAD_FRAME_SAMPLES as f64 / NORMALIZED_SAMPLE_RATE as f64;
    }

    Ok(result(
        "vad".into(),
        load_ms,
        processing_ms / MEASURED_REPEATS as f64,
        measured_frames / MEASURED_REPEATS as u64,
        measured_audio_seconds,
        output_checksum.expect("at least one measured VAD repeat"),
    ))
}

fn benchmark_decoder(path: &Path) -> Result<BenchmarkResult, Box<dyn std::error::Error>> {
    let _ = process_decoder(path)?;

    let mut load_ms = 0.0;
    let mut processing_ms = 0.0;
    let mut measured_frames = 0_u64;
    let mut measured_audio_seconds = 0.0;
    let mut output_checksum = None;
    for _ in 0..MEASURED_REPEATS {
        let load_started = Instant::now();
        let decoder = NormalizedFileDecoder::open(path, None, 0)?;
        load_ms += elapsed_ms(load_started);

        let processing_started = Instant::now();
        let (frames, samples, checksum) = process_decoder_instance(decoder)?;
        processing_ms += elapsed_ms(processing_started);
        if let Some(expected) = &output_checksum {
            if expected != &checksum {
                return Err("decoder output checksum changed between repeats".into());
            }
        } else {
            output_checksum = Some(checksum);
        }
        measured_frames += frames;
        measured_audio_seconds = samples as f64 / NORMALIZED_SAMPLE_RATE as f64;
    }

    Ok(result(
        "decoder".into(),
        load_ms / MEASURED_REPEATS as f64,
        processing_ms / MEASURED_REPEATS as f64,
        measured_frames / MEASURED_REPEATS as u64,
        measured_audio_seconds,
        output_checksum.expect("at least one measured decoder repeat"),
    ))
}

fn process_decoder(path: &Path) -> Result<(u64, u64, String), Box<dyn std::error::Error>> {
    let decoder = NormalizedFileDecoder::open(path, None, 0)?;
    process_decoder_instance(decoder)
}

fn process_decoder_instance(
    mut decoder: NormalizedFileDecoder,
) -> Result<(u64, u64, String), Box<dyn std::error::Error>> {
    let mut stats = FrameStats::default();
    while let Some(frame) = decoder.next_frame()? {
        stats.push(frame);
    }
    Ok(stats.finish())
}

fn benchmark_normalizers() -> Result<Vec<BenchmarkResult>, Box<dyn std::error::Error>> {
    [
        ("16k_mono", 16_000, 1),
        ("48k_stereo", 48_000, 2),
        ("96k_6ch", 96_000, 6),
    ]
    .into_iter()
    .map(|(label, sample_rate, channels)| {
        let input = fixed_audio(sample_rate, channels);
        let mut load_ms = 0.0;
        let mut processing_ms = 0.0;
        let mut measured_frames = 0_u64;
        let mut measured_audio_seconds = 0.0;
        let mut output_checksum = None;

        let mut warmup = PcmNormalizer::new(sample_rate, channels, 0)?;
        for chunk in input.chunks(NORMALIZER_INPUT_CHUNK_FRAMES * channels as usize) {
            let _ = warmup.push_interleaved(chunk)?;
        }
        let _ = warmup.finish()?;

        for _ in 0..MEASURED_REPEATS {
            let load_started = Instant::now();
            let mut normalizer = PcmNormalizer::new(sample_rate, channels, 0)?;
            load_ms += elapsed_ms(load_started);

            let processing_started = Instant::now();
            let mut stats = FrameStats::default();
            for chunk in input.chunks(NORMALIZER_INPUT_CHUNK_FRAMES * channels as usize) {
                for frame in normalizer.push_interleaved(chunk)? {
                    stats.push(frame);
                }
            }
            for frame in normalizer.finish()? {
                stats.push(frame);
            }
            processing_ms += elapsed_ms(processing_started);

            let (frames, samples, checksum) = stats.finish();
            if let Some(expected) = &output_checksum {
                if expected != &checksum {
                    return Err(format!("normalizer output checksum changed for {label}").into());
                }
            } else {
                output_checksum = Some(checksum);
            }
            measured_frames += frames;
            measured_audio_seconds = samples as f64 / NORMALIZED_SAMPLE_RATE as f64;
        }

        Ok(result(
            label.into(),
            load_ms / MEASURED_REPEATS as f64,
            processing_ms / MEASURED_REPEATS as f64,
            measured_frames / MEASURED_REPEATS as u64,
            measured_audio_seconds,
            output_checksum.expect("at least one measured normalizer repeat"),
        ))
    })
    .collect()
}

fn fixed_vad_frame() -> [f32; VAD_FRAME_SAMPLES] {
    std::array::from_fn(|index| (index % 31) as f32 / 31.0 - 0.5)
}

fn fixed_audio(sample_rate: u32, channels: u16) -> Vec<f32> {
    let frames = sample_rate as usize * 60;
    let channels = channels as usize;
    let mut samples = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        let base = (frame % 997) as f32 / 997.0 - 0.5;
        for channel in 0..channels {
            samples.push(base + channel as f32 * 0.001);
        }
    }
    samples
}

fn result(
    name: String,
    load_ms: f64,
    processing_ms: f64,
    frames: u64,
    audio_seconds: f64,
    output_checksum: String,
) -> BenchmarkResult {
    BenchmarkResult {
        name,
        load_ms,
        processing_ms,
        frames_per_second: frames as f64 / (processing_ms / 1_000.0),
        audio_seconds,
        output_checksum,
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}
