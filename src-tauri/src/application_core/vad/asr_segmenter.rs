use std::collections::VecDeque;

use super::{ProbabilityModel, SpeechSegment, VadConfig, VadSegmenter};
use crate::application_core::{
    domain::{ASR_CHUNK_SAMPLES, AudioFrame, NORMALIZED_SAMPLE_RATE, SplitReason, VadDiagnostics},
    error::CoreError,
};

struct MeasuredFrame {
    frame: AudioFrame,
    probability: f32,
}

struct PendingSegment {
    start: u64,
    end: u64,
    reason: SplitReason,
}

/// Groups VAD utterances using their continuous source audio, including intervening silence.
/// The ASR limit applies to elapsed samples, rather than the sum of voiced samples.
pub struct AsrSegmenter<M> {
    vad: VadSegmenter<M>,
    frames: VecDeque<MeasuredFrame>,
    pending: Option<PendingSegment>,
    end_threshold: f32,
}

impl<M: ProbabilityModel> AsrSegmenter<M> {
    pub fn new(model: M, config: VadConfig) -> Result<Self, CoreError> {
        let config = config.validate()?;
        let max_ms = (ASR_CHUNK_SAMPLES * 1_000 / NORMALIZED_SAMPLE_RATE as usize) as u32;
        // A continuous utterance must also fit in a single engine request.
        let config = VadConfig {
            max_segment_duration_ms: config.max_segment_duration_ms.min(max_ms),
            target_segment_duration_ms: config.target_segment_duration_ms.min(max_ms),
            ..config
        };
        Ok(Self {
            vad: VadSegmenter::new(model, config)?,
            frames: VecDeque::new(),
            pending: None,
            end_threshold: config.end_threshold,
        })
    }

    pub fn process_frame(&mut self, frame: AudioFrame) -> Result<Vec<SpeechSegment>, CoreError> {
        let end = frame.start_sample + frame.samples.len() as u64;
        let (segments, probability) = self.vad.process_frame_with_probability(frame.clone())?;
        self.frames.push_back(MeasuredFrame { frame, probability });
        let mut ready = self.accept(segments)?;
        // An utterance ending just before the limit needs time for VAD's silence confirmation.
        // Keep it until VAD emits it; an open utterance is itself limited to one ASR window.
        if self.pending.as_ref().is_some_and(|pending| {
            let limit = pending.start + ASR_CHUNK_SAMPLES as u64;
            end >= limit
                && self
                    .vad
                    .active_start_sample()
                    .is_none_or(|start| start >= limit)
        }) {
            ready.push(self.emit_pending()?);
        }
        self.prune();
        Ok(ready)
    }

    pub fn flush(&mut self, finalize: bool) -> Result<Vec<SpeechSegment>, CoreError> {
        let segments = self.vad.flush(finalize);
        let ready = if finalize {
            let mut ready = self.accept(segments)?;
            if self.pending.is_some() {
                ready.push(self.emit_pending()?);
            }
            ready
        } else {
            self.pending = None;
            Vec::new()
        };
        self.frames.clear();
        Ok(ready)
    }

    fn accept(&mut self, segments: Vec<SpeechSegment>) -> Result<Vec<SpeechSegment>, CoreError> {
        let mut ready = Vec::new();
        for segment in segments {
            let end = segment.end_sample();
            if let Some(pending) = &self.pending {
                if segment.start_sample < pending.end {
                    return Err(CoreError::InvalidArgument("VAD utterances overlap".into()));
                }
                if end - pending.start > ASR_CHUNK_SAMPLES as u64 {
                    ready.push(self.emit_pending()?);
                }
            }
            if let Some(pending) = &mut self.pending {
                pending.end = end;
                pending.reason = segment.split_reason;
            } else {
                self.pending = Some(PendingSegment {
                    start: segment.start_sample,
                    end,
                    reason: segment.split_reason,
                });
            }
        }
        Ok(ready)
    }

    fn emit_pending(&mut self) -> Result<SpeechSegment, CoreError> {
        let pending = self.pending.take().ok_or_else(|| {
            CoreError::InvalidArgument("ASR grouping has no pending segment".into())
        })?;
        let mut audio = Vec::with_capacity((pending.end - pending.start) as usize);
        let mut weighted_probability = 0.0_f64;
        let mut peak_probability = 0.0_f32;
        let mut speech_samples = 0;
        for measured in &self.frames {
            let frame = &measured.frame;
            let start = pending.start.max(frame.start_sample);
            let end = pending
                .end
                .min(frame.start_sample + frame.samples.len() as u64);
            if start >= end {
                continue;
            }
            let len = (end - start) as usize;
            let offset = (start - frame.start_sample) as usize;
            audio.extend_from_slice(&frame.samples[offset..offset + len]);
            weighted_probability += f64::from(measured.probability) * len as f64;
            peak_probability = peak_probability.max(measured.probability);
            if measured.probability >= self.end_threshold {
                speech_samples += len;
            }
        }
        if audio.len() != (pending.end - pending.start) as usize || audio.len() > ASR_CHUNK_SAMPLES
        {
            return Err(CoreError::InvalidArgument(
                "ASR grouping lost source samples or exceeded the request limit".into(),
            ));
        }
        let segment = SpeechSegment {
            start_sample: pending.start,
            split_reason: pending.reason,
            vad: VadDiagnostics {
                mean_probability: (weighted_probability / audio.len() as f64) as f32,
                peak_probability,
                speech_ratio: speech_samples as f32 / audio.len() as f32,
            },
            audio,
        };
        segment.validate()?;
        Ok(segment)
    }

    fn prune(&mut self) {
        let keep_from = self
            .vad
            .retained_start_sample()
            .into_iter()
            .chain(self.pending.as_ref().map(|pending| pending.start))
            .min();
        while self.frames.front().is_some_and(|measured| {
            keep_from.is_none_or(|start| {
                measured.frame.start_sample + measured.frame.samples.len() as u64 <= start
            })
        }) {
            self.frames.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application_core::domain::VAD_FRAME_SAMPLES;

    struct Model(VecDeque<f32>);

    impl ProbabilityModel for Model {
        fn reset(&mut self) {}

        fn probability(&mut self, _: &[f32; VAD_FRAME_SAMPLES]) -> Result<f32, CoreError> {
            Ok(self.0.pop_front().unwrap())
        }
    }

    fn config() -> VadConfig {
        VadConfig {
            min_speech_duration_ms: 32,
            min_silence_duration_ms: 64,
            speech_pad_ms: 0,
            ..VadConfig::default()
        }
    }

    fn source(length: usize) -> Vec<f32> {
        (0..length)
            .map(|sample| (sample % 997) as f32 / 997.0)
            .collect()
    }

    fn process(
        segmenter: &mut AsrSegmenter<Model>,
        audio: &[f32],
        offset: u64,
    ) -> Vec<SpeechSegment> {
        let mut ready = Vec::new();
        for (index, samples) in audio.chunks(VAD_FRAME_SAMPLES).enumerate() {
            ready.extend(
                segmenter
                    .process_frame(AudioFrame {
                        start_sample: offset + (index * VAD_FRAME_SAMPLES) as u64,
                        samples: samples.to_vec(),
                    })
                    .unwrap(),
            );
            let retained: usize = segmenter
                .frames
                .iter()
                .map(|item| item.frame.samples.len())
                .sum();
            assert!(retained <= 2 * ASR_CHUNK_SAMPLES + VAD_FRAME_SAMPLES);
        }
        ready
    }

    #[test]
    fn utterances_include_exact_gap_audio_and_measured_diagnostics() {
        let probabilities = [vec![0.9; 8], vec![0.1; 6], vec![0.9; 4]].concat();
        let audio = source(probabilities.len() * VAD_FRAME_SAMPLES - 123);
        let mut segmenter = AsrSegmenter::new(Model(probabilities.into()), config()).unwrap();
        assert!(process(&mut segmenter, &audio, 17).is_empty());
        let segments = segmenter.flush(true).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_sample, 17);
        assert_eq!(segments[0].end_sample(), 17 + audio.len() as u64);
        assert_eq!(segments[0].audio, audio);
        let speech_samples = audio.len() - 6 * VAD_FRAME_SAMPLES;
        let expected = (speech_samples as f32 * 0.9 + (6 * VAD_FRAME_SAMPLES) as f32 * 0.1)
            / audio.len() as f32;
        assert!((segments[0].vad.mean_probability - expected).abs() < 1e-6);
        assert!(
            (segments[0].vad.speech_ratio - speech_samples as f32 / audio.len() as f32).abs()
                < 1e-6
        );
        assert_eq!(segments[0].vad.peak_probability, 0.9);
    }

    #[test]
    fn continuous_speech_respects_the_engine_limit_without_dropping_the_partial_tail() {
        let audio = source(2 * ASR_CHUNK_SAMPLES + 123);
        let count = audio.len().div_ceil(VAD_FRAME_SAMPLES);
        let mut segmenter = AsrSegmenter::new(Model(vec![0.9; count].into()), config()).unwrap();
        let mut segments = process(&mut segmenter, &audio, 93);
        segments.extend(segmenter.flush(true).unwrap());
        assert_eq!(
            segments
                .iter()
                .map(|item| item.audio.len())
                .collect::<Vec<_>>(),
            [ASR_CHUNK_SAMPLES, ASR_CHUNK_SAMPLES, 123]
        );
        assert_eq!(segments[0].start_sample, 93);
        for pair in segments.windows(2) {
            assert_eq!(pair[0].end_sample(), pair[1].start_sample);
        }
        assert_eq!(
            segments.last().unwrap().end_sample(),
            93 + audio.len() as u64
        );
        assert_eq!(
            segments
                .into_iter()
                .flat_map(|item| item.audio)
                .collect::<Vec<_>>(),
            audio
        );
    }

    #[test]
    fn elapsed_time_including_silence_limits_grouping() {
        let count = 2 * ASR_CHUNK_SAMPLES / VAD_FRAME_SAMPLES;
        let mut probabilities = vec![0.0; count];
        probabilities[..8].fill(0.9);
        probabilities[1_000..1_008].fill(0.9);
        let audio = source(count * VAD_FRAME_SAMPLES);
        let mut segmenter = AsrSegmenter::new(Model(probabilities.into()), config()).unwrap();
        let mut segments = process(&mut segmenter, &audio, 1_000_000);
        segments.extend(segmenter.flush(true).unwrap());
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].audio, audio[..8 * VAD_FRAME_SAMPLES]);
        assert_eq!(
            segments[1].audio,
            audio[1_000 * VAD_FRAME_SAMPLES..1_008 * VAD_FRAME_SAMPLES]
        );
        assert!(
            segments
                .iter()
                .all(|item| item.audio.len() <= ASR_CHUNK_SAMPLES)
        );
    }

    #[test]
    fn speech_ending_before_the_limit_can_wait_for_vad_silence_confirmation() {
        let mut probabilities = vec![0.0; 976];
        probabilities[..8].fill(0.9);
        probabilities[900..930].fill(0.9);
        let audio = source(probabilities.len() * VAD_FRAME_SAMPLES);
        let mut segmenter = AsrSegmenter::new(
            Model(probabilities.into()),
            VadConfig {
                min_silence_duration_ms: 800,
                ..config()
            },
        )
        .unwrap();
        let mut segments = process(&mut segmenter, &audio, 0);
        segments.extend(segmenter.flush(true).unwrap());
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].audio, audio[..930 * VAD_FRAME_SAMPLES]);
    }

    #[test]
    fn silence_and_unconfirmed_blips_do_not_create_asr_requests() {
        let count = 2 * ASR_CHUNK_SAMPLES / VAD_FRAME_SAMPLES;
        let mut probabilities = vec![0.0; count];
        probabilities[4] = 0.9;
        let audio = source(count * VAD_FRAME_SAMPLES);
        let mut segmenter =
            AsrSegmenter::new(Model(probabilities.into()), VadConfig::default()).unwrap();
        assert!(process(&mut segmenter, &audio, 0).is_empty());
        assert!(segmenter.flush(true).unwrap().is_empty());
    }

    #[test]
    fn discard_resets_pending_audio_and_sample_contiguity() {
        let audio = source(8 * VAD_FRAME_SAMPLES);
        let mut segmenter = AsrSegmenter::new(Model(vec![0.9; 16].into()), config()).unwrap();
        process(&mut segmenter, &audio, 0);
        assert!(segmenter.flush(false).unwrap().is_empty());
        process(&mut segmenter, &audio, 100_000);
        let segments = segmenter.flush(true).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].start_sample, 100_000);
        assert_eq!(segments[0].audio, audio);
    }
}
