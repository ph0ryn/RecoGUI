use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};

use tokio::sync::{mpsc, oneshot};

use super::native_model::{NativeModel, TranscriptionOutput, ensure_open};

use super::{
    ModelLoadResult, ModelUnloadResult, ModelsListResult, SegmentTranscribeRequest,
    SegmentTranscriptionResult, ShutdownResult, model_catalog::ModelCatalog,
};
use crate::application_core::{
    domain::{ASR_CHUNK_SAMPLES, TranscriptionDiagnostics},
    error::CoreError,
};

const DRIVER_CHANNEL_CAPACITY: usize = 16;

enum DriverCommand {
    ListModels(oneshot::Sender<Result<ModelsListResult, CoreError>>),
    LoadModel {
        repo_id: String,
        revision: String,
        file_name: String,
        reply: oneshot::Sender<Result<ModelLoadResult, CoreError>>,
    },
    Transcribe {
        request: SegmentTranscribeRequest,
        samples: Vec<f32>,
        reply: oneshot::Sender<Result<SegmentTranscriptionResult, CoreError>>,
    },
    UnloadModel(oneshot::Sender<Result<ModelUnloadResult, CoreError>>),
    Shutdown(oneshot::Sender<Result<ShutdownResult, CoreError>>),
}

/// Serializes the embedded model's lifecycle and inference on its owning thread.
pub struct AsrEngine {
    sender: mpsc::Sender<DriverCommand>,
    task: Option<thread::JoinHandle<()>>,
    closed: Arc<AtomicBool>,
}

impl AsrEngine {
    pub async fn launch() -> Result<Self, CoreError> {
        let (sender, receiver) = mpsc::channel(DRIVER_CHANNEL_CAPACITY);
        let closed = Arc::new(AtomicBool::new(false));
        let thread_closed = closed.clone();
        let task = thread::Builder::new()
            .name("reco-asr".into())
            .spawn(move || run_engine(receiver, thread_closed))?;
        Ok(Self {
            sender,
            task: Some(task),
            closed,
        })
    }

    pub async fn list_models(&self) -> Result<ModelsListResult, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(DriverCommand::ListModels(reply))
            .await
            .map_err(|_| CoreError::WorkerClosed)?;
        response.await.map_err(|_| CoreError::WorkerClosed)?
    }

    pub async fn load_model(
        &self,
        repo_id: impl Into<String>,
        revision: impl Into<String>,
        file_name: impl Into<String>,
    ) -> Result<ModelLoadResult, CoreError> {
        let repo_id = repo_id.into();
        let revision = revision.into();
        let file_name = file_name.into();
        if repo_id.trim().is_empty() || revision.trim().is_empty() || file_name.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "model repository, revision, and GGUF filename are required".into(),
            ));
        }
        let (reply, response) = oneshot::channel();
        self.sender
            .send(DriverCommand::LoadModel {
                repo_id,
                revision,
                file_name,
                reply,
            })
            .await
            .map_err(|_| CoreError::WorkerClosed)?;
        response.await.map_err(|_| CoreError::WorkerClosed)?
    }

    pub async fn transcribe_segment(
        &self,
        request: &SegmentTranscribeRequest,
        samples: &[f32],
    ) -> Result<SegmentTranscriptionResult, CoreError> {
        request.validate_samples(samples)?;
        let (reply, response) = oneshot::channel();
        self.sender
            .send(DriverCommand::Transcribe {
                request: request.clone(),
                samples: samples.to_vec(),
                reply,
            })
            .await
            .map_err(|_| CoreError::WorkerClosed)?;
        response.await.map_err(|_| CoreError::WorkerClosed)?
    }

    pub async fn unload_model(&self) -> Result<ModelUnloadResult, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(DriverCommand::UnloadModel(reply))
            .await
            .map_err(|_| CoreError::WorkerClosed)?;
        response.await.map_err(|_| CoreError::WorkerClosed)?
    }

    pub async fn shutdown(mut self) -> Result<ShutdownResult, CoreError> {
        // Signal in flight work before queuing shutdown; the driver cannot receive
        // commands while inside a native encode/decode call.
        self.closed.store(true, Ordering::Release);
        let (reply, response) = oneshot::channel();
        let result = match self.sender.send(DriverCommand::Shutdown(reply)).await {
            Ok(()) => response
                .await
                .map_err(|_| CoreError::WorkerClosed)
                .and_then(|result| result),
            Err(_) => Err(CoreError::WorkerClosed),
        };
        if let Some(task) = self.task.take() {
            tokio::task::spawn_blocking(move || task.join())
                .await
                .map_err(|error| CoreError::BlockingTask(error.to_string()))?
                .map_err(|_| CoreError::WorkerExited("native ASR thread panicked".into()))?;
        }
        result
    }
}

impl Drop for AsrEngine {
    fn drop(&mut self) {
        // Drop cannot await the thread. It observes this flag at the next safe
        // boundary and frees all native state on that same thread.
        self.closed.store(true, Ordering::Release);
    }
}

fn run_engine(mut receiver: mpsc::Receiver<DriverCommand>, closed: Arc<AtomicBool>) {
    let mut loaded: Option<(String, String, String, LoadedModel)> = None;
    while let Some(command) = receiver.blocking_recv() {
        if closed.load(Ordering::Acquire) {
            drop(loaded.take());
            match command {
                DriverCommand::Shutdown(reply) => {
                    let _ = reply.send(Ok(ShutdownResult {}));
                    break;
                }
                DriverCommand::ListModels(reply) => {
                    let _ = reply.send(Err(CoreError::WorkerClosed));
                }
                DriverCommand::LoadModel { reply, .. } => {
                    let _ = reply.send(Err(CoreError::WorkerClosed));
                }
                DriverCommand::Transcribe { reply, .. } => {
                    let _ = reply.send(Err(CoreError::WorkerClosed));
                }
                DriverCommand::UnloadModel(reply) => {
                    let _ = reply.send(Err(CoreError::WorkerClosed));
                }
            }
            continue;
        }
        match command {
            DriverCommand::ListModels(reply) => {
                let result = ModelCatalog::scan().map(|catalog| ModelsListResult {
                    models: catalog.models(),
                });
                let _ = reply.send(result);
            }
            DriverCommand::LoadModel {
                repo_id,
                revision,
                file_name,
                reply,
            } => {
                let reused = loaded.as_ref().is_some_and(|(repo, hash, file, _)| {
                    repo == &repo_id && hash == &revision && file == &file_name
                });
                let result = if reused {
                    Ok(ModelLoadResult {
                        repo_id,
                        revision,
                        load_ms: 0,
                        reused: true,
                    })
                } else {
                    drop(loaded.take());
                    load_model(&repo_id, &revision, &file_name, closed.clone()).map(
                        |(model, load_ms)| {
                            loaded =
                                Some((repo_id.clone(), revision.clone(), file_name.clone(), model));
                            ModelLoadResult {
                                repo_id,
                                revision,
                                load_ms,
                                reused: false,
                            }
                        },
                    )
                };
                let _ = reply.send(result);
            }
            DriverCommand::Transcribe {
                request,
                samples,
                reply,
            } => {
                let result = loaded
                    .as_mut()
                    .ok_or_else(|| CoreError::WorkerUnavailable("no ASR model is loaded".into()))
                    .and_then(|(_, _, _, model)| {
                        transcribe(&request, &samples, |chunk, max_tokens| {
                            model.generate(
                                chunk,
                                request.language.as_deref(),
                                &request.options,
                                max_tokens,
                            )
                        })
                    });
                let _ = reply.send(result);
            }
            DriverCommand::UnloadModel(reply) => {
                let unloaded = loaded.is_some();
                drop(loaded.take());
                let _ = reply.send(Ok(ModelUnloadResult { unloaded }));
            }
            DriverCommand::Shutdown(reply) => {
                drop(loaded.take());
                let _ = reply.send(Ok(ShutdownResult {}));
                break;
            }
        }
    }
    drop(loaded);
}

enum LoadedModel {
    Native(Box<NativeModel>),
    #[cfg(any(test, feature = "test-support"))]
    Test(super::test_runtime::TestModel),
}

impl LoadedModel {
    fn generate(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        options: &super::WorkerTranscriptionConfig,
        max_tokens: u32,
    ) -> Result<TranscriptionOutput, CoreError> {
        match self {
            Self::Native(model) => model.generate(samples, language, options, max_tokens),
            #[cfg(any(test, feature = "test-support"))]
            Self::Test(model) => model.generate(samples, language, options, max_tokens),
        }
    }
}

fn load_model(
    repo_id: &str,
    revision: &str,
    file_name: &str,
    closed: Arc<AtomicBool>,
) -> Result<(LoadedModel, u64), CoreError> {
    ensure_open(&closed)?;
    let catalog = ModelCatalog::scan()?;
    let path = catalog
        .resolve(repo_id, revision, file_name)
        .ok_or_else(|| {
            CoreError::WorkerUnavailable(format!(
                "Qwen3-ASR GGUF {repo_id}@{revision}/{file_name} is not cached"
            ))
        })?;
    let started = Instant::now();
    #[cfg(any(test, feature = "test-support"))]
    if let Some(config) = super::test_runtime::config() {
        let model = super::test_runtime::TestModel::load(config, closed)?;
        return Ok((LoadedModel::Test(model), elapsed_ms(started)));
    }
    let model = LoadedModel::Native(Box::new(NativeModel::load(path, closed)?));
    Ok((model, elapsed_ms(started)))
}

fn transcribe(
    request: &SegmentTranscribeRequest,
    samples: &[f32],
    mut generate: impl FnMut(&[f32], u32) -> Result<TranscriptionOutput, CoreError>,
) -> Result<SegmentTranscriptionResult, CoreError> {
    let started = Instant::now();
    let mut max_tokens = 0;
    let mut generation_tokens = 0;
    let mut prompt_tokens = 0;
    let mut retry_count = 0;
    let mut token_limit_reached = false;
    let mut warning = None;
    let mut raw_text = String::new();
    let mut languages = Vec::<String>::new();
    for chunk in samples.chunks(ASR_CHUNK_SAMPLES) {
        let padded = if chunk.len() < 1_600 && chunk.len() != samples.len() {
            let mut padded = chunk.to_vec();
            padded.resize(1_600, 0.0);
            Some(padded)
        } else {
            None
        };
        let chunk = padded.as_deref().unwrap_or(chunk);
        let (output, budget, retries, chunk_warning) =
            transcribe_chunk(request, chunk, &mut generate)?;
        max_tokens += budget;
        generation_tokens += output.generation_tokens;
        prompt_tokens += output.prompt_tokens;
        retry_count += retries;
        token_limit_reached |= output.token_limit_reached;
        warning = warning.or(chunk_warning);
        if output.language == "Unknown" {
            warning.get_or_insert_with(|| "language_not_detected".into());
        }
        if !languages
            .iter()
            .any(|language| language == &output.language)
        {
            languages.push(output.language);
        }
        raw_text.push_str(&output.text);
    }
    if languages.is_empty() {
        return Err(CoreError::WorkerResponse {
            code: "transcriptionFailure".into(),
            message: "audio segment is too short to transcribe".into(),
            recoverable: true,
        });
    }
    if warning.is_none() && token_limit_reached {
        warning = Some("token_limit_reached".into());
    }
    let text = raw_text.trim().to_owned();
    if text.is_empty() {
        warning = Some("empty_text".into());
    }
    Ok(SegmentTranscriptionResult {
        session_id: request.session_id.clone(),
        run_id: request.run_id.clone(),
        job_id: request.job_id.clone(),
        segment_index: request.segment_index,
        text,
        raw_text,
        language: languages.join(", "),
        diagnostics: TranscriptionDiagnostics {
            max_tokens,
            generation_tokens: Some(generation_tokens),
            prompt_tokens: Some(prompt_tokens),
            total_tokens: Some(generation_tokens + prompt_tokens),
            model_total_time_ms: Some(elapsed_ms(started)),
            retry_count,
            token_limit_reached,
            warning,
        },
    })
}

fn transcribe_chunk(
    request: &SegmentTranscribeRequest,
    samples: &[f32],
    generate: &mut impl FnMut(&[f32], u32) -> Result<TranscriptionOutput, CoreError>,
) -> Result<(TranscriptionOutput, u32, u32, Option<String>), CoreError> {
    let seconds = samples.len() as f32 / request.sample_rate as f32;
    let estimated = (seconds * request.options.generation_tokens_per_second) as u32;
    let mut max_tokens = estimated.clamp(
        request.options.min_generation_tokens,
        request.options.max_generation_tokens,
    );
    let mut retry_count = 0;
    let mut warning = None;
    let mut output = generate(samples, max_tokens)?;
    if output.token_limit_reached && max_tokens < request.options.max_generation_tokens {
        let retry_max_tokens = max_tokens
            .saturating_mul(2)
            .min(request.options.max_generation_tokens);
        retry_count = 1;
        match generate(samples, retry_max_tokens) {
            Ok(retry) if !retry.text.trim().is_empty() => {
                output = retry;
                max_tokens = retry_max_tokens;
            }
            Ok(_) => warning = Some("token_limit_retry_empty".into()),
            Err(CoreError::WorkerResponse {
                recoverable: true, ..
            }) => {
                warning = Some("token_limit_retry_failed".into());
            }
            Err(error) => return Err(error),
        }
    }
    Ok((output, max_tokens, retry_count, warning))
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().try_into().unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application_core::domain::{SplitReason, VadDiagnostics};

    fn request() -> SegmentTranscribeRequest {
        SegmentTranscribeRequest {
            session_id: "session".into(),
            run_id: "run".into(),
            job_id: "job".into(),
            segment_index: 0,
            start_sample: 0,
            end_sample: 1600,
            sample_rate: 16_000,
            split_reason: SplitReason::EndOfInput,
            language: None,
            vad: VadDiagnostics {
                mean_probability: 0.5,
                peak_probability: 0.5,
                speech_ratio: 0.5,
            },
            options: super::super::WorkerTranscriptionConfig {
                generation_tokens_per_second: 20.0,
                max_generation_tokens: 128,
                min_generation_tokens: 64,
                temperature: 0.0,
                repetition_penalty: None,
            },
        }
    }

    #[tokio::test]
    async fn shutdown_rejects_pending_commands_and_joins_the_driver() {
        let engine = AsrEngine::launch().await.unwrap();
        engine.closed.store(true, Ordering::Release);
        // Exercise every reply type so cancellation cannot strand a caller.
        assert!(matches!(
            engine.list_models().await,
            Err(CoreError::WorkerClosed)
        ));
        assert!(matches!(
            engine.load_model("repo", "revision", "model.gguf").await,
            Err(CoreError::WorkerClosed)
        ));
        assert!(matches!(
            engine.unload_model().await,
            Err(CoreError::WorkerClosed)
        ));
        assert!(matches!(
            engine.transcribe_segment(&request(), &[0.0; 1600]).await,
            Err(CoreError::WorkerClosed)
        ));
        engine.shutdown().await.unwrap();
    }

    #[test]
    fn token_limit_retry_and_unknown_language_reach_segment_diagnostics() {
        for scenario in ["limit", "untagged"] {
            let request = request();
            // Pure chunk/retry aggregation, independent of native model execution.
            let mut calls = 0;
            let result = transcribe(&request, &[0.0; 1600], |_, budget| {
                calls += 1;
                assert_eq!(budget, if calls == 1 { 64 } else { 128 });
                Ok(TranscriptionOutput {
                    text: "これはテストです。".into(),
                    language: if scenario == "untagged" {
                        "Unknown"
                    } else {
                        "Japanese"
                    }
                    .into(),
                    generation_tokens: 8,
                    prompt_tokens: 100,
                    token_limit_reached: scenario == "limit" && calls == 1,
                })
            })
            .unwrap();
            assert_eq!(result.text, "これはテストです。");
            if scenario == "limit" {
                assert_eq!(result.diagnostics.retry_count, 1);
                assert_eq!(result.diagnostics.max_tokens, 128);
                assert!(!result.diagnostics.token_limit_reached);
            } else {
                assert_eq!(result.language, "Unknown");
                assert_eq!(
                    result.diagnostics.warning.as_deref(),
                    Some("language_not_detected")
                );
            }
        }
    }
}
