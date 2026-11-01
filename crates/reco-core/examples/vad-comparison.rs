//! Export native PCM and compare VAD probabilities through the production segmenter.
use std::{
    env,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    time::Instant,
};

use reco_core::application_core::{
    domain::{
        ASR_CHUNK_SAMPLES, AudioFrame, NORMALIZED_SAMPLE_RATE, SplitReason, VAD_FRAME_SAMPLES,
    },
    error::CoreError,
    media::NormalizedFileDecoder,
    vad::{AsrSegmenter, ProbabilityModel, SileroOnnx, SpeechSegment, VadConfig, VadSegmenter},
};
use serde::Serialize;

struct CapturedModel<'a> {
    probability: &'a std::cell::Cell<f32>,
}

enum Segmenter<'a> {
    Native(VadSegmenter<CapturedModel<'a>>),
    Asr(AsrSegmenter<CapturedModel<'a>>),
}

impl Segmenter<'_> {
    fn process_frame(&mut self, frame: AudioFrame) -> Result<Vec<SpeechSegment>, CoreError> {
        match self {
            Self::Native(segmenter) => segmenter.process_frame(frame),
            Self::Asr(segmenter) => segmenter.process_frame(frame),
        }
    }

    fn flush(&mut self) -> Result<Vec<SpeechSegment>, CoreError> {
        match self {
            Self::Native(segmenter) => Ok(segmenter.flush(true)),
            Self::Asr(segmenter) => segmenter.flush(true),
        }
    }
}

impl ProbabilityModel for CapturedModel<'_> {
    fn reset(&mut self) {}
    fn probability(&mut self, _: &[f32; VAD_FRAME_SAMPLES]) -> Result<f32, CoreError> {
        Ok(self.probability.get())
    }
}

#[derive(Serialize)]
struct Segment {
    start_sample: u64,
    end_sample: u64,
    emitted_at_sample: u64,
    split_reason: SplitReason,
}

#[derive(Serialize)]
struct Report {
    sample_rate: u32,
    frame_samples: usize,
    samples: u64,
    model_processing_ms: f64,
    segmentation_ms: f64,
    config: VadConfig,
    asr_chunk_samples: Option<usize>,
    probabilities: Vec<f32>,
    segments: Vec<Segment>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(2);
    }
}

fn reject_same_file(input: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let input = input.canonicalize()?;
    let output = match output.canonicalize() {
        Ok(output) => output,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let same_file = input == output;
    #[cfg(unix)]
    let same_file = {
        use std::os::unix::fs::MetadataExt;
        let input = input.metadata()?;
        let output = output.metadata()?;
        same_file || (input.dev(), input.ino()) == (output.dev(), output.ino())
    };
    if same_file {
        return Err("output files must be distinct from the input and each other".into());
    }
    Ok(())
}

fn reject_output_symlink(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err("output path must not be a symbolic link".into())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(2..=7).contains(&args.len()) {
        return Err(
            "usage: vad-comparison INPUT REPORT [PROBABILITIES_JSON|-] [SILENCE_MS] [TARGET_MS] [MAX_MS] [native|asr]"
                .into(),
        );
    }
    let group_for_asr = match args.get(6).map(String::as_str) {
        None | Some("native") => false,
        Some("asr") => true,
        Some(_) => return Err("segmentation mode must be native or asr".into()),
    };
    let report_path = Path::new(&args[1]);
    let input_path = Path::new(&args[0]);
    reject_output_symlink(report_path)?;
    reject_same_file(input_path, report_path)?;
    let recorded: Option<Vec<f32>> = args
        .get(2)
        .filter(|value| *value != "-")
        .map(|path| -> Result<_, Box<dyn std::error::Error>> {
            reject_same_file(Path::new(path), report_path)?;
            Ok(serde_json::from_reader(File::open(path)?)?)
        })
        .transpose()?;
    if recorded.as_ref().is_some_and(|values| {
        values
            .iter()
            .any(|p| !p.is_finite() || !(0.0..=1.0).contains(p))
    }) {
        return Err("probabilities must be finite and in [0, 1]".into());
    }
    if recorded.is_none() {
        let pcm_path = report_path.with_extension("f32");
        if report_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("f32"))
        {
            return Err("report path must differ from the companion .f32 path".into());
        }
        reject_output_symlink(&pcm_path)?;
        reject_same_file(input_path, &pcm_path)?;
        if report_path.try_exists()? {
            reject_same_file(report_path, &pcm_path)?;
        }
    }
    let mut config = VadConfig::default();
    if let Some(value) = args.get(3) {
        config.min_silence_duration_ms = value.parse()?;
    }
    if let Some(value) = args.get(4) {
        config.target_segment_duration_ms = value.parse()?;
    }
    if let Some(value) = args.get(5) {
        config.max_segment_duration_ms = value.parse()?;
    }
    config.validate()?;
    let mut model = if recorded.is_none() {
        let mut model = SileroOnnx::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/vad/silero_vad.onnx"),
        )?;
        for _ in 0..32 {
            model.probability(&[0.0; VAD_FRAME_SAMPLES])?;
        }
        model.reset();
        Some(model)
    } else {
        None
    };
    let mut pcm = if recorded.is_none() {
        Some(BufWriter::new(File::create(
            report_path.with_extension("f32"),
        )?))
    } else {
        None
    };
    let probability = std::cell::Cell::new(0.0);
    let captured = CapturedModel {
        probability: &probability,
    };
    let mut segmenter = if group_for_asr {
        Segmenter::Asr(AsrSegmenter::new(captured, config)?)
    } else {
        Segmenter::Native(VadSegmenter::new(captured, config)?)
    };
    let mut decoder = NormalizedFileDecoder::open(input_path, None, 0)?;
    let mut report = Report {
        sample_rate: NORMALIZED_SAMPLE_RATE,
        frame_samples: VAD_FRAME_SAMPLES,
        samples: 0,
        model_processing_ms: 0.0,
        segmentation_ms: 0.0,
        config,
        asr_chunk_samples: group_for_asr.then_some(ASR_CHUNK_SAMPLES),
        probabilities: Vec::new(),
        segments: Vec::new(),
    };
    while let Some(frame) = decoder.next_frame()? {
        let mut padded = [0.0; VAD_FRAME_SAMPLES];
        padded[..frame.samples.len()].copy_from_slice(&frame.samples);
        let value = match model.as_mut() {
            Some(model) => {
                let started = Instant::now();
                let result = model.probability(&padded)?;
                report.model_processing_ms += started.elapsed().as_secs_f64() * 1_000.0;
                result
            }
            None => *recorded
                .as_ref()
                .unwrap()
                .get(report.probabilities.len())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "not enough probabilities")
                })?,
        };
        if let Some(pcm) = pcm.as_mut() {
            for value in &frame.samples {
                pcm.write_all(&value.to_le_bytes())?;
            }
        }
        probability.set(value);
        report.probabilities.push(value);
        report.samples = frame.start_sample + frame.samples.len() as u64;
        let started = Instant::now();
        let segments = segmenter.process_frame(AudioFrame {
            start_sample: frame.start_sample,
            samples: frame.samples,
        })?;
        report.segmentation_ms += started.elapsed().as_secs_f64() * 1_000.0;
        for segment in segments {
            report.segments.push(Segment {
                start_sample: segment.start_sample,
                end_sample: segment.end_sample(),
                emitted_at_sample: report.samples,
                split_reason: segment.split_reason,
            });
        }
    }
    if recorded
        .as_ref()
        .is_some_and(|values| values.len() != report.probabilities.len())
    {
        return Err("too many probabilities".into());
    }
    for segment in segmenter.flush()? {
        report.segments.push(Segment {
            start_sample: segment.start_sample,
            end_sample: segment.end_sample(),
            emitted_at_sample: report.samples,
            split_reason: segment.split_reason,
        });
    }
    if let Some(mut pcm) = pcm {
        pcm.flush()?;
    }
    let mut output = BufWriter::new(File::create(report_path)?);
    serde_json::to_writer(&mut output, &report)?;
    output.flush()?;
    println!(
        "{} samples, {} segments, {:.2} ms inference",
        report.samples,
        report.segments.len(),
        report.model_processing_ms
    );
    Ok(())
}
