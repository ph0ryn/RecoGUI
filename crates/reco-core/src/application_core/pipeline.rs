use std::{path::PathBuf, sync::Arc};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use uuid::Uuid;

use crate::{
    application_core::{
        domain::{AudioFrame, LifecycleStopReason, NORMALIZED_SAMPLE_RATE},
        error::CoreError,
        media::{FileIdentity, NormalizedFileDecoder},
        vad::{AsrSegmenter, SileroOnnx, SpeechSegment, VadConfig, VadSegmenter},
        worker::{
            AsrEngine, SegmentTranscribeRequest, SegmentTranscriptionResult,
            WorkerTranscriptionConfig,
        },
    },
    audio_capture::{AudioCaptureManager, CaptureEvent, CaptureSource, CaptureStartToken},
};

const ASR_QUEUE_CAPACITY: usize = 2;
// Bound live catch-up audio to three minutes of PCM (about 11 MiB).
const LIVE_BUFFER_SAMPLES: u32 = 180 * NORMALIZED_SAMPLE_RATE;
type BufferedSpeech = (SpeechSegment, Option<OwnedSemaphorePermit>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineEnd {
    Natural,
    Pause,
    UserStop,
    Lifecycle(LifecycleStopReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineControl {
    Run,
    Finish(PipelineEnd),
}

#[derive(Clone)]
pub enum PipelineSource {
    File {
        path: PathBuf,
        identity: FileIdentity,
    },
    Live {
        source: CaptureSource,
        token: CaptureStartToken,
    },
}

pub struct PipelineSpec {
    pub session_id: String,
    pub run_id: String,
    pub model_repo_id: String,
    pub model_revision: String,
    pub model_file_name: String,
    pub language: Option<String>,
    pub next_segment_index: u32,
    pub resume_sample: u64,
    pub source: PipelineSource,
    pub loaded_worker: Option<AsrEngine>,
    pub vad_asset: PathBuf,
    pub vad_config: VadConfig,
    pub transcription_config: WorkerTranscriptionConfig,
}

pub enum PipelineEvent {
    CaptureStarted {
        session_id: String,
        run_id: String,
        acknowledgement: oneshot::Sender<bool>,
    },
    Ready {
        session_id: String,
        run_id: String,
        acknowledgement: oneshot::Sender<bool>,
    },
    Segment {
        session_id: String,
        run_id: String,
        index: u32,
        speech: SpeechSegment,
        transcription: Box<SegmentTranscriptionResult>,
        acknowledgement: oneshot::Sender<bool>,
    },
    Progress {
        session_id: String,
        run_id: String,
        processed_sample: u64,
        queued_segments: u8,
    },
    Finished {
        session_id: String,
        run_id: String,
        end: PipelineEnd,
        resume_sample: u64,
        worker: Option<AsrEngine>,
    },
    Failed {
        session_id: String,
        run_id: String,
        error: CoreError,
    },
}

pub struct PipelineHandle {
    control: watch::Sender<PipelineControl>,
}

impl PipelineHandle {
    pub fn finish(&self, end: PipelineEnd) {
        let _ = self.control.send(PipelineControl::Finish(end));
    }
}

pub fn spawn_pipeline(
    spec: PipelineSpec,
    audio: Arc<AudioCaptureManager>,
    events: mpsc::Sender<PipelineEvent>,
) -> PipelineHandle {
    let (control, receiver) = watch::channel(PipelineControl::Run);
    tokio::spawn(async move {
        let session_id = spec.session_id.clone();
        let run_id = spec.run_id.clone();
        let result = run_pipeline(spec, audio, events.clone(), receiver).await;
        if let Err(error) = result {
            let _ = events
                .send(PipelineEvent::Failed {
                    session_id,
                    run_id,
                    error,
                })
                .await;
        }
    });
    PipelineHandle { control }
}

async fn run_pipeline(
    mut spec: PipelineSpec,
    audio: Arc<AudioCaptureManager>,
    events: mpsc::Sender<PipelineEvent>,
    control: watch::Receiver<PipelineControl>,
) -> Result<(), CoreError> {
    let prepared = match prepare_source(&spec, audio.clone()).await {
        Ok(prepared) => prepared,
        Err(error) => {
            cancel_reserved_source(&spec, &audio);
            return match spec.loaded_worker.take() {
                Some(worker) => finish_worker(worker, Err(error)).await,
                None => Err(error),
            };
        }
    };
    run_prepared_pipeline(spec, audio, events, control, prepared).await
}

async fn run_prepared_pipeline(
    mut spec: PipelineSpec,
    audio: Arc<AudioCaptureManager>,
    events: mpsc::Sender<PipelineEvent>,
    control: watch::Receiver<PipelineControl>,
    prepared: PreparedSource,
) -> Result<(), CoreError> {
    let mut resume_sample = spec.resume_sample;
    let live = matches!(&prepared, PreparedSource::Live(..));
    if live {
        let (acknowledgement, accepted) = oneshot::channel();
        if events
            .send(PipelineEvent::CaptureStarted {
                session_id: spec.session_id.clone(),
                run_id: spec.run_id.clone(),
                acknowledgement,
            })
            .await
            .is_err()
        {
            stop_prepared_source(prepared, audio).await;
            return match spec.loaded_worker.take() {
                Some(worker) => finish_worker(worker, Err(CoreError::StoreClosed)).await,
                None => Err(CoreError::StoreClosed),
            };
        }
        if !accepted.await.unwrap_or(false) {
            stop_prepared_source(prepared, audio).await;
            return match spec.loaded_worker.take() {
                Some(worker) => finish_worker(worker, Ok(())).await,
                None => Ok(()),
            };
        }
    }
    let needs_load = spec.loaded_worker.is_none();
    let worker = if let Some(worker) = spec.loaded_worker.take() {
        worker
    } else {
        match AsrEngine::launch().await {
            Ok(worker) => worker,
            Err(error) => {
                stop_prepared_source(prepared, audio).await;
                return Err(error);
            }
        }
    };
    let capacity = if live {
        (LIVE_BUFFER_SAMPLES
            / (spec.vad_config.min_speech_duration_ms * NORMALIZED_SAMPLE_RATE / 1_000)
            + 1) as usize
    } else {
        ASR_QUEUE_CAPACITY
    };
    let buffer = live.then(|| Arc::new(Semaphore::new(LIVE_BUFFER_SAMPLES as usize)));
    let (speech_sender, mut speech_receiver) = mpsc::channel(capacity);
    let source_control = control.clone();
    let source_audio = audio.clone();
    let mut producer = tokio::spawn(async move {
        let result = produce_speech(
            prepared,
            source_audio.clone(),
            source_control,
            speech_sender,
            buffer,
        )
        .await;
        if result.is_err() {
            source_audio.request_stop();
        }
        result
    });
    let mut producer_finished = false;
    let mut produced = None;
    if needs_load {
        let mut cancelled_end = None;
        let result = {
            let loading = worker.load_model(
                spec.model_repo_id.clone(),
                spec.model_revision.clone(),
                spec.model_file_name.clone(),
            );
            tokio::pin!(loading);
            let preparing = async {
                tokio::select! {
                result = &mut loading => result.map(|_| ()),
                result = &mut producer => {
                    producer_finished = true;
                    match result {
                        Ok(Ok(done)) => {
                            produced = Some(done);
                            if live && speech_receiver.is_empty() {
                                Ok(())
                            } else {
                                loading.await.map(|_| ())
                            }
                        }
                        Ok(Err((error, _))) => Err(error),
                        Err(error) => Err(CoreError::BlockingTask(error.to_string())),
                    }
                }
                }
            };
            tokio::select! {
                result = preparing => result,
                end = wait_for_file_lifecycle_stop(control.clone()), if !live => {
                    match end {
                        Ok(end) => { cancelled_end = Some(end); Ok(()) }
                        Err(error) => Err(error),
                    }
                }
            }
        };
        if let Err(error) = result {
            audio.request_stop();
            drop(speech_receiver);
            if !producer_finished {
                let _ = producer.await;
            }
            return finish_worker(worker, Err(error)).await;
        }
        if let Some(end) = cancelled_end {
            drop(speech_receiver);
            if !producer_finished {
                let _ = producer.await;
            }
            finish_worker(worker, Ok(())).await?;
            events
                .send(PipelineEvent::Finished {
                    session_id: spec.session_id,
                    run_id: spec.run_id,
                    end,
                    resume_sample: spec.resume_sample,
                    worker: None,
                })
                .await
                .map_err(|_| CoreError::StoreClosed)?;
            return Ok(());
        }
        if live && producer_finished && speech_receiver.is_empty() {
            let (end, resume_sample) = produced.expect("live capture finished successfully");
            finish_worker(worker, Ok(())).await?;
            events
                .send(PipelineEvent::Finished {
                    session_id: spec.session_id,
                    run_id: spec.run_id,
                    end,
                    resume_sample,
                    worker: None,
                })
                .await
                .map_err(|_| CoreError::StoreClosed)?;
            return Ok(());
        }
    }

    let (acknowledgement, accepted) = oneshot::channel();
    if events
        .send(PipelineEvent::Ready {
            session_id: spec.session_id.clone(),
            run_id: spec.run_id.clone(),
            acknowledgement,
        })
        .await
        .is_err()
    {
        audio.request_stop();
        drop(speech_receiver);
        if !producer_finished {
            let _ = producer.await;
        }
        return finish_worker(worker, Err(CoreError::StoreClosed)).await;
    }
    if !accepted.await.unwrap_or(false) {
        audio.request_stop();
        drop(speech_receiver);
        if !producer_finished {
            let _ = producer.await;
        }
        return finish_worker(worker, Ok(())).await;
    }

    let mut next_index = spec.next_segment_index;
    let mut requested_end = PipelineEnd::Natural;
    let processing = async {
        while let Some((speech, _buffer_permit)) = speech_receiver.recv().await {
            if let PipelineControl::Finish(end) = *control.borrow() {
                requested_end = end;
            }
            let job_id = Uuid::new_v4().to_string();
            let request = SegmentTranscribeRequest {
                session_id: spec.session_id.clone(),
                run_id: spec.run_id.clone(),
                job_id: job_id.clone(),
                segment_index: next_index,
                start_sample: speech.start_sample,
                end_sample: speech.end_sample(),
                sample_rate: NORMALIZED_SAMPLE_RATE,
                split_reason: speech.split_reason,
                language: spec.language.clone(),
                vad: speech.vad.clone(),
                options: spec.transcription_config.clone(),
            };
            let transcription = worker.transcribe_segment(&request, &speech.audio).await?;
            if transcription.session_id != spec.session_id
                || transcription.run_id != spec.run_id
                || transcription.job_id != job_id
                || transcription.segment_index != next_index
            {
                return Err(CoreError::WorkerProtocol(
                    "worker echoed a different session, run, job, or segment identity".into(),
                ));
            }
            let speech_end = speech.end_sample();
            let (acknowledgement, committed) = oneshot::channel();
            events
                .send(PipelineEvent::Segment {
                    session_id: spec.session_id.clone(),
                    run_id: spec.run_id.clone(),
                    index: next_index,
                    speech,
                    transcription: Box::new(transcription),
                    acknowledgement,
                })
                .await
                .map_err(|_| CoreError::StoreClosed)?;
            if !committed.await.unwrap_or(false) {
                return Err(CoreError::StoreClosed);
            }
            resume_sample = resume_sample.max(speech_end);
            next_index = next_index
                .checked_add(1)
                .ok_or_else(|| CoreError::InvalidArgument("segment index overflow".into()))?;
            let queued_segments = u8::try_from(speech_receiver.len()).unwrap_or(u8::MAX);
            let _ = events
                .send(PipelineEvent::Progress {
                    session_id: spec.session_id.clone(),
                    run_id: spec.run_id.clone(),
                    processed_sample: resume_sample,
                    queued_segments,
                })
                .await;
        }
        Ok::<(), CoreError>(())
    }
    .await;
    if let Err(error) = processing {
        audio.request_stop();
        drop(speech_receiver);
        if !producer_finished {
            let _ = producer.await;
        }
        return finish_worker(worker, Err(error)).await;
    }

    let producer_result = if let Some(done) = produced {
        Ok(done)
    } else {
        match producer.await {
            Ok(result) => result,
            Err(error) => {
                return finish_worker(worker, Err(CoreError::BlockingTask(error.to_string())))
                    .await;
            }
        }
    };
    match producer_result {
        Ok((end, final_sample)) => {
            resume_sample = resume_sample.max(final_sample);
            if end != PipelineEnd::Natural {
                requested_end = end;
            }
        }
        Err((error, final_sample)) => {
            let _ = final_sample;
            return finish_worker(worker, Err(error)).await;
        }
    }
    if let PipelineControl::Finish(end) = *control.borrow() {
        requested_end = end;
    }
    let worker = if requested_end == PipelineEnd::Natural {
        Some(worker)
    } else {
        finish_worker(worker, Ok(())).await?;
        None
    };
    if let Err(error) = events
        .send(PipelineEvent::Finished {
            session_id: spec.session_id,
            run_id: spec.run_id,
            end: requested_end,
            resume_sample,
            worker,
        })
        .await
    {
        if let PipelineEvent::Finished {
            worker: Some(worker),
            ..
        } = error.0
        {
            finish_worker(worker, Ok(())).await?;
        }
        return Err(CoreError::StoreClosed);
    }
    Ok(())
}

fn cancel_reserved_source(spec: &PipelineSpec, audio: &AudioCaptureManager) {
    if let PipelineSource::Live { token, .. } = &spec.source {
        audio.cancel_reserved(token);
    }
}

enum PreparedSource {
    File(Box<NormalizedFileDecoder>, Box<AsrSegmenter<SileroOnnx>>),
    Live(
        tokio::sync::mpsc::Receiver<CaptureEvent>,
        Box<VadSegmenter<SileroOnnx>>,
    ),
}

async fn prepare_source(
    spec: &PipelineSpec,
    audio: Arc<AudioCaptureManager>,
) -> Result<PreparedSource, CoreError> {
    let vad_asset = spec.vad_asset.clone();
    let vad_config = spec.vad_config;
    let resume_sample = spec.resume_sample;
    match &spec.source {
        PipelineSource::File { path, identity } => {
            let path = path.clone();
            let identity = identity.clone();
            tokio::task::spawn_blocking(move || {
                let decoder = NormalizedFileDecoder::open(&path, Some(&identity), resume_sample)?;
                let vad = AsrSegmenter::new(SileroOnnx::load(&vad_asset)?, vad_config)?;
                Ok(PreparedSource::File(Box::new(decoder), Box::new(vad)))
            })
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
        }
        PipelineSource::Live { source, token } => {
            let vad = tokio::task::spawn_blocking(move || {
                VadSegmenter::new(SileroOnnx::load(&vad_asset)?, vad_config)
            })
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))??;
            let source = source.clone();
            let token = token.clone();
            let receiver = tokio::task::spawn_blocking(move || {
                audio.start_reserved(token, source, resume_sample)
            })
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
            .map_err(|error| CoreError::AudioNormalize(error.to_string()))?;
            Ok(PreparedSource::Live(receiver, Box::new(vad)))
        }
    }
}

async fn produce_speech(
    source: PreparedSource,
    audio: Arc<AudioCaptureManager>,
    control: watch::Receiver<PipelineControl>,
    speech: mpsc::Sender<BufferedSpeech>,
    buffer: Option<Arc<Semaphore>>,
) -> Result<(PipelineEnd, u64), (CoreError, u64)> {
    match source {
        PreparedSource::File(mut decoder, mut vad) => tokio::task::spawn_blocking(move || {
            let mut final_sample = 0;
            let mut end = PipelineEnd::Natural;
            loop {
                if let PipelineControl::Finish(requested) = *control.borrow() {
                    end = requested;
                    break;
                }
                let frame = decoder
                    .next_frame()
                    .map_err(|error| (error, final_sample))?;
                let Some(frame) = frame else {
                    break;
                };
                final_sample = frame.start_sample + frame.samples.len() as u64;
                for segment in vad
                    .process_frame(frame)
                    .map_err(|error| (error, final_sample))?
                {
                    speech
                        .blocking_send((segment, None))
                        .map_err(|_| (CoreError::StoreClosed, final_sample))?;
                }
            }
            for segment in vad.flush(true).map_err(|error| (error, final_sample))? {
                final_sample = final_sample.max(segment.end_sample());
                speech
                    .blocking_send((segment, None))
                    .map_err(|_| (CoreError::StoreClosed, final_sample))?;
            }
            Ok((end, final_sample))
        })
        .await
        .map_err(|error| (CoreError::BlockingTask(error.to_string()), 0))?,
        PreparedSource::Live(mut receiver, mut vad) => {
            let buffer = buffer.expect("live source has a PCM buffer budget");
            let mut control = control;
            let mut final_sample = 0;
            let mut end = PipelineEnd::Natural;
            let mut stopping = false;
            loop {
                let event = if stopping {
                    receiver.recv().await
                } else {
                    tokio::select! {
                        changed = control.changed() => {
                            if changed.is_err() {
                                audio.request_stop();
                                return Err((CoreError::StoreClosed, final_sample));
                            }
                            if let PipelineControl::Finish(requested) = *control.borrow() {
                                end = requested;
                                stopping = true;
                                audio.request_stop();
                            }
                            continue;
                        }
                        event = receiver.recv() => event,
                    }
                };
                match event {
                    Some(CaptureEvent::Started { .. }) => {}
                    Some(CaptureEvent::Frame(frame)) => {
                        final_sample = frame.start_sample + frame.samples.len() as u64;
                        for segment in vad
                            .process_frame(AudioFrame {
                                start_sample: frame.start_sample,
                                samples: frame.samples,
                            })
                            .map_err(|error| (error, final_sample))?
                        {
                            send_live_speech(&speech, &buffer, segment)
                                .await
                                .map_err(|error| (error, final_sample))?;
                        }
                    }
                    Some(CaptureEvent::Error(error)) => {
                        return Err((CoreError::AudioNormalize(error.to_string()), final_sample));
                    }
                    Some(CaptureEvent::Ended) | None => break,
                }
            }
            for segment in vad.flush(true) {
                final_sample = final_sample.max(segment.end_sample());
                send_live_speech(&speech, &buffer, segment)
                    .await
                    .map_err(|error| (error, final_sample))?;
            }
            let wait_audio = audio.clone();
            tokio::task::spawn_blocking(move || wait_audio.wait_stopped())
                .await
                .map_err(|error| (CoreError::BlockingTask(error.to_string()), final_sample))?;
            if end == PipelineEnd::Natural {
                if let PipelineControl::Finish(requested) = *control.borrow() {
                    end = requested;
                } else {
                    return Err((
                        CoreError::AudioNormalize("live audio source ended unexpectedly".into()),
                        final_sample,
                    ));
                }
            }
            Ok((end, final_sample))
        }
    }
}

async fn send_live_speech(
    speech: &mpsc::Sender<BufferedSpeech>,
    buffer: &Arc<Semaphore>,
    segment: SpeechSegment,
) -> Result<(), CoreError> {
    let permit = buffer
        .clone()
        .try_acquire_many_owned(segment.audio.len() as u32)
        .map_err(|_| {
            CoreError::AudioNormalize(
                "transcription cannot keep up: live audio buffer exceeded 180 seconds".into(),
            )
        })?;
    speech
        .send((segment, Some(permit)))
        .await
        .map_err(|_| CoreError::StoreClosed)
}

async fn stop_prepared_source(source: PreparedSource, audio: Arc<AudioCaptureManager>) {
    let is_live = matches!(source, PreparedSource::Live(_, _));
    if is_live {
        audio.request_stop();
    }
    drop(source);
    if is_live {
        let wait_audio = audio.clone();
        let _ = tokio::task::spawn_blocking(move || wait_audio.wait_stopped()).await;
    }
}

async fn finish_worker(worker: AsrEngine, result: Result<(), CoreError>) -> Result<(), CoreError> {
    match (result, worker.shutdown().await) {
        (Err(error), Err(shutdown)) => Err(CoreError::WorkerExited(format!(
            "{error}; ASR shutdown also failed: {shutdown}"
        ))),
        (Err(error), Ok(_)) => Err(error),
        (Ok(()), shutdown) => shutdown.map(|_| ()),
    }
}

pub(crate) async fn shutdown_worker(worker: AsrEngine) {
    let _ = worker.shutdown().await;
}

async fn wait_for_file_lifecycle_stop(
    mut control: watch::Receiver<PipelineControl>,
) -> Result<PipelineEnd, CoreError> {
    loop {
        if let PipelineControl::Finish(end @ PipelineEnd::Lifecycle(_)) =
            *control.borrow_and_update()
        {
            return Ok(end);
        }
        control
            .changed()
            .await
            .map_err(|_| CoreError::StoreClosed)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application_core::domain::{VAD_FRAME_SAMPLES, VadDiagnostics};

    fn fixture_live_spec(audio: &AudioCaptureManager) -> PipelineSpec {
        let token = audio.reserve_start().unwrap();
        audio.cancel_reserved(&token);
        let config = crate::application_core::config::pipeline_config_for_model(Some(
            std::env::var("RECOGUI_TEST_MODEL_FILE").unwrap(),
        ))
        .unwrap();
        PipelineSpec {
            session_id: "live-session".into(),
            run_id: "live-run".into(),
            model_repo_id: std::env::var("RECOGUI_TEST_MODEL_REPO").unwrap(),
            model_revision: std::env::var("RECOGUI_TEST_MODEL_REVISION").unwrap(),
            model_file_name: std::env::var("RECOGUI_TEST_MODEL_FILE").unwrap(),
            language: Some("Japanese".into()),
            next_segment_index: 0,
            resume_sample: 0,
            source: PipelineSource::Live {
                source: CaptureSource::Microphone { device_id: None },
                token,
            },
            loaded_worker: None,
            vad_asset: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/vad/silero_vad.onnx"),
            vad_config: config.vad,
            transcription_config: config.transcription,
        }
    }

    #[test]
    fn asr_queue_is_fixed_to_two_segments() {
        assert_eq!(ASR_QUEUE_CAPACITY, 2);
    }

    #[test]
    fn lifecycle_stop_reason_is_preserved_by_pipeline_control() {
        assert_eq!(
            PipelineControl::Finish(PipelineEnd::Lifecycle(LifecycleStopReason::SystemSleep)),
            PipelineControl::Finish(PipelineEnd::Lifecycle(LifecycleStopReason::SystemSleep))
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn live_buffer_rejects_overflow_and_releases_committed_audio() {
        let buffer = Arc::new(Semaphore::new(8_000));
        let (sender, mut receiver) = mpsc::channel(3);
        let segment = || SpeechSegment {
            start_sample: 0,
            audio: vec![0.25; 4_000],
            split_reason: crate::application_core::domain::SplitReason::Silence,
            vad: VadDiagnostics {
                mean_probability: 0.5,
                peak_probability: 0.5,
                speech_ratio: 0.5,
            },
        };
        send_live_speech(&sender, &buffer, segment()).await.unwrap();
        send_live_speech(&sender, &buffer, segment()).await.unwrap();
        assert!(matches!(
            send_live_speech(&sender, &buffer, segment()).await,
            Err(CoreError::AudioNormalize(message)) if message.contains("buffer exceeded")
        ));
        let queued = receiver.recv().await.unwrap();
        assert_eq!(queued.0.audio, vec![0.25; 4_000]);
        assert_eq!(buffer.available_permits(), 0);
        drop(queued);
        send_live_speech(&sender, &buffer, segment()).await.unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    #[ignore = "requires RECOGUI_TEST_AUDIO: a WAV under 30 seconds with at least three utterances"]
    async fn live_audio_precedes_model_readiness_and_drains_after_early_stop() {
        if super::super::worker::test_runtime::isolate(
            "application_core::pipeline::tests::live_audio_precedes_model_readiness_and_drains_after_early_stop",
        ) {
            return;
        }
        use std::{env, time::Duration};

        let release = PathBuf::from(env::var("RECOGUI_FIXTURE_RELEASE").unwrap());
        if release.exists() {
            std::fs::remove_file(&release).unwrap();
        }
        let log = PathBuf::from(env::var("RECOGUI_FIXTURE_LOG").unwrap());
        super::super::worker::test_runtime::install(
            super::super::worker::test_runtime::TestRuntimeConfig {
                log: log.clone(),
                scenario: "loadingGated".into(),
                release: Some(release.clone()),
            },
        );
        std::fs::write(&log, b"").unwrap();
        let audio = Arc::new(AudioCaptureManager::default());
        let spec = fixture_live_spec(&audio);
        let vad_asset = spec.vad_asset.clone();
        let vad_config = spec.vad_config;
        let mut decoder = NormalizedFileDecoder::open(
            &PathBuf::from(env::var("RECOGUI_TEST_AUDIO").unwrap()),
            None,
            0,
        )
        .unwrap();
        let mut samples = Vec::new();
        while let Some(frame) = decoder.next_frame().unwrap() {
            samples.extend_from_slice(&frame.samples);
        }
        assert!(samples.len() < 30 * NORMALIZED_SAMPLE_RATE as usize);
        let mut expected_vad =
            VadSegmenter::new(SileroOnnx::load(&vad_asset).unwrap(), vad_config).unwrap();
        let mut expected = Vec::new();
        for (index, chunk) in samples.chunks(VAD_FRAME_SAMPLES).enumerate() {
            expected.extend(
                expected_vad
                    .process_frame(AudioFrame {
                        start_sample: (index * VAD_FRAME_SAMPLES) as u64,
                        samples: chunk.to_vec(),
                    })
                    .unwrap(),
            );
        }
        expected.extend(expected_vad.flush(true));
        assert!(
            expected.len() >= 3,
            "input must exceed the old two-segment queue"
        );

        let (capture, captured) = mpsc::channel(64);
        let prepared = PreparedSource::Live(
            captured,
            Box::new(VadSegmenter::new(SileroOnnx::load(&vad_asset).unwrap(), vad_config).unwrap()),
        );
        let (events, mut event_receiver) = mpsc::channel(16);
        let (control, controlled) = watch::channel(PipelineControl::Run);
        let task = tokio::spawn(run_prepared_pipeline(
            spec, audio, events, controlled, prepared,
        ));
        let first = tokio::time::timeout(Duration::from_secs(1), event_receiver.recv())
            .await
            .expect("recording must be reported before model readiness")
            .unwrap();
        let PipelineEvent::CaptureStarted {
            acknowledgement, ..
        } = first
        else {
            panic!("recording must start before the model is ready");
        };
        acknowledgement.send(true).unwrap();

        tokio::time::timeout(Duration::from_secs(10), async {
            for (index, chunk) in samples.chunks(VAD_FRAME_SAMPLES).enumerate() {
                capture
                    .send(CaptureEvent::Frame(AudioFrame {
                        start_sample: (index * VAD_FRAME_SAMPLES) as u64,
                        samples: chunk.to_vec(),
                    }))
                    .await
                    .unwrap();
            }
        })
        .await
        .expect("recording must keep accepting audio while the model is unavailable");
        assert!(
            event_receiver.try_recv().is_err(),
            "model must remain gated"
        );
        control
            .send(PipelineControl::Finish(PipelineEnd::UserStop))
            .unwrap();
        capture.send(CaptureEvent::Ended).await.unwrap();
        std::fs::write(&release, b"ready").unwrap();

        let mut received = Vec::new();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match event_receiver.recv().await.unwrap() {
                    PipelineEvent::Ready {
                        acknowledgement, ..
                    } => {
                        acknowledgement.send(true).unwrap();
                    }
                    PipelineEvent::Segment {
                        speech,
                        acknowledgement,
                        ..
                    } => {
                        received.push(speech);
                        acknowledgement.send(true).unwrap();
                    }
                    PipelineEvent::Finished {
                        end,
                        resume_sample,
                        worker,
                        ..
                    } => {
                        assert_eq!(end, PipelineEnd::UserStop);
                        assert_eq!(resume_sample, samples.len() as u64);
                        assert!(worker.is_none());
                        break;
                    }
                    PipelineEvent::Progress { .. } => {}
                    _ => panic!("unexpected live pipeline event"),
                }
            }
        })
        .await
        .expect("buffered recording must drain after model readiness");
        task.await.unwrap().unwrap();
        assert_eq!(
            received, expected,
            "early audio and segment order must be preserved"
        );

        let records: Vec<serde_json::Value> = std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|record: &serde_json::Value| record["event"] == "completion")
            .collect();
        assert_eq!(records.len(), expected.len());
        for (record, segment) in records.iter().zip(expected) {
            let actual: Vec<f32> = serde_json::from_value(record["samples"].clone()).unwrap();
            assert_eq!(actual, segment.audio);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn live_empty_stop_pause_and_source_failure_cancel_model_loading() {
        if super::super::worker::test_runtime::isolate(
            "application_core::pipeline::tests::live_empty_stop_pause_and_source_failure_cancel_model_loading",
        ) {
            return;
        }
        use crate::audio_capture::AudioCaptureError;
        use std::{env, time::Duration};

        let release = PathBuf::from(env::var("RECOGUI_FIXTURE_RELEASE").unwrap());
        let log = PathBuf::from(env::var("RECOGUI_FIXTURE_LOG").unwrap());
        super::super::worker::test_runtime::install(
            super::super::worker::test_runtime::TestRuntimeConfig {
                log: log.clone(),
                scenario: "loadingGated".into(),
                release: Some(release.clone()),
            },
        );
        for end in [Some(PipelineEnd::UserStop), Some(PipelineEnd::Pause), None] {
            if release.exists() {
                std::fs::remove_file(&release).unwrap();
            }
            std::fs::write(&log, b"").unwrap();
            let audio = Arc::new(AudioCaptureManager::default());
            let spec = fixture_live_spec(&audio);
            let (capture, captured) = mpsc::channel(64);
            let prepared = PreparedSource::Live(
                captured,
                Box::new(
                    VadSegmenter::new(SileroOnnx::load(&spec.vad_asset).unwrap(), spec.vad_config)
                        .unwrap(),
                ),
            );
            let (events, mut event_receiver) = mpsc::channel(16);
            let (control, controlled) = watch::channel(PipelineControl::Run);
            let task = tokio::spawn(run_prepared_pipeline(
                spec, audio, events, controlled, prepared,
            ));
            let PipelineEvent::CaptureStarted {
                acknowledgement, ..
            } = event_receiver.recv().await.unwrap()
            else {
                panic!("recording must start before model readiness");
            };
            acknowledgement.send(true).unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while !std::fs::read_to_string(&log)
                    .unwrap()
                    .contains("\"event\":\"start\"")
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("fixture server must start");
            assert!(event_receiver.try_recv().is_err());

            if let Some(end) = end {
                control.send(PipelineControl::Finish(end)).unwrap();
                capture.send(CaptureEvent::Ended).await.unwrap();
            } else {
                capture
                    .send(CaptureEvent::Error(AudioCaptureError::Device(
                        "disconnected".into(),
                    )))
                    .await
                    .unwrap();
            }
            let result = tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .expect("empty recording or failed input must not wait for model readiness")
                .unwrap();
            if let Some(expected) = end {
                result.unwrap();
                let PipelineEvent::Finished {
                    end,
                    resume_sample,
                    worker,
                    ..
                } = event_receiver.recv().await.unwrap()
                else {
                    panic!("empty recording must finish without model readiness");
                };
                assert_eq!(end, expected);
                assert_eq!(resume_sample, 0);
                assert!(worker.is_none());
            } else {
                assert!(
                    matches!(result, Err(CoreError::AudioNormalize(message)) if message.contains("disconnected"))
                );
            }
            assert!(
                std::fs::read_to_string(&log)
                    .unwrap()
                    .contains("\"event\":\"unload\""),
                "cancelled native runtime must be released before completion"
            );
            assert!(!release.exists(), "test must never release model readiness");
        }
    }
}
