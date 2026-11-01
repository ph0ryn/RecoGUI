mod export;
mod handle;
mod history;
mod lifecycle;
mod model;
mod pipeline_events;
mod queue;
mod session;

pub use handle::{ApplicationCore, ApplicationCoreConfig};

use export::render_history;
use history::{get_history_detail, query_history};
use model::query_cached_models;
use queue::prepare_queue_items;
use session::fingerprint_file_async;

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{
    api_types as api,
    app_events::EventSink,
    application_core::{
        config::{RuntimePipelineConfig, parse_pipeline_config, pipeline_config_for_model},
        contract,
        domain::{
            DeleteSession, HistoryQuery as StoreHistoryQuery, LifecycleStopReason, NewQueueItem,
            NewSegment, NewSession, PendingQueueSource, SelectedModel, SessionState, SourceKind,
        },
        error::CoreError,
        media::{FileFingerprint, fingerprint_file},
        pipeline::{
            PipelineEnd, PipelineEvent, PipelineHandle, PipelineSource, PipelineSpec,
            shutdown_worker, spawn_pipeline,
        },
        runtime_guard::RuntimeGuard,
        store::Store,
        worker::{AsrEngine, CachedModel},
    },
    audio_capture::{AudioCaptureManager, CaptureSource},
    native_export::{
        CancellationToken, ExportError, ExportSegment, ExportSession, ExportStage,
        export_sessions_with_progress, render_sessions_for_clipboard,
    },
};

const CORE_CHANNEL_CAPACITY: usize = 64;
const PIPELINE_EVENT_CAPACITY: usize = 8;
const SNAPSHOT_HISTORY_LIMIT: u32 = 100;
const SEGMENT_PAGE_LIMIT: u32 = 500;

enum CoreCommand {
    Snapshot {
        reply: Reply<api::AppSnapshot>,
    },
    ModelList {
        reply: Reply<api::ModelList>,
    },
    ModelListFinished {
        result: Result<Vec<CachedModel>, CoreError>,
    },
    ModelSelect {
        model: api::ModelReference,
        reply: Reply<api::ModelState>,
    },
    StartLive {
        input: api::StartLiveSession,
        source: CaptureSource,
        token: crate::audio_capture::CaptureStartToken,
        reply: Reply<api::SessionDetail>,
    },
    FinishSession {
        input: api::SessionMutation,
        end: PipelineEnd,
        reply: Reply<api::SessionDetail>,
    },
    ResumeSession {
        input: api::SessionMutation,
        reply: Reply<api::SessionDetail>,
    },
    ResumePrepared {
        job_id: String,
        result: Result<PreparedResume, CoreError>,
    },
    EnqueueFiles {
        items: Vec<NewQueueItem>,
        language: Option<String>,
        reply: Reply<api::QueueSnapshot>,
    },
    StartFile {
        path: PathBuf,
        fingerprint: FileFingerprint,
        language: Option<String>,
        reply: Reply<String>,
    },
    QueueSnapshot {
        reply: Reply<api::QueueSnapshot>,
    },
    ReorderQueue {
        input: api::QueueReorder,
        reply: Reply<api::QueueSnapshot>,
    },
    RemoveQueueItem {
        input: api::QueueRemove,
        reply: Reply<api::QueueSnapshot>,
    },
    ClearQueue {
        input: api::QueueRevision,
        reply: Reply<api::QueueSnapshot>,
    },
    StartQueue {
        input: api::QueueStart,
        reply: Reply<api::QueueSnapshot>,
    },
    PauseQueue {
        reply: Reply<api::QueueSnapshot>,
    },
    History {
        input: api::HistoryQuery,
        reply: Reply<api::HistoryPage>,
    },
    HistoryGet {
        input: api::HistoryDetailQuery,
        reply: Reply<api::SessionDetail>,
    },
    HistoryRename {
        input: api::HistoryRename,
        reply: Reply<api::SessionSummary>,
    },
    HistoryDelete {
        input: api::HistoryDelete,
        reply: Reply<()>,
    },
    HistoryRender {
        input: api::HistoryRender,
        reply: Reply<String>,
    },
    ExportStart {
        input: api::ExportStart,
        destination: PathBuf,
        reply: Reply<api::ExportStartResult>,
    },
    ExportCancel {
        operation_id: String,
        reply: Reply<()>,
    },
    ExportProgress {
        operation_id: String,
        phase: api::ExportPhase,
        completed_items: u32,
        total_items: u32,
        current_session_id: Option<String>,
    },
    ExportFinished {
        operation_id: String,
        result: Result<Vec<String>, ExportTaskFailure>,
    },
    Pipeline(Box<PipelineEvent>),
    RequestClose {
        reply: Reply<bool>,
    },
    Shutdown {
        reason: LifecycleStopReason,
        reply: Reply<()>,
    },
    ReportCloseFailure {
        error: api::AppError,
        reply: Reply<()>,
    },
    WorkerReleased,
    QueuePrepared {
        job_id: String,
        candidate: PendingQueueSource,
        model: SelectedModel,
        result: Result<FileFingerprint, CoreError>,
    },
}

type Reply<T> = oneshot::Sender<Result<T, CoreError>>;

struct ActiveSession {
    session_id: String,
    run_id: String,
    row_version: u64,
    pipeline: PipelineHandle,
    resume_sample: u64,
    preparing: bool,
    pending_end: Option<PipelineEnd>,
    start_reply: Option<Reply<api::SessionDetail>>,
    finish_reply: Option<Reply<api::SessionDetail>>,
}

struct ResumePreparation {
    job_id: String,
    session_id: String,
    reply: Reply<api::SessionDetail>,
}

struct PreparedResume {
    context: crate::application_core::domain::ResumeContext,
    model_revision: String,
    source: PipelineSource,
    config: RuntimePipelineConfig,
}

struct ShutdownState {
    reason: LifecycleStopReason,
    reply: Reply<()>,
}

struct ExportTaskFailure {
    session_ids: Vec<String>,
    error: ExportError,
}

struct CoreActor {
    store: Store,
    runtime_guard: Option<RuntimeGuard>,
    vad_asset: PathBuf,
    audio: Arc<AudioCaptureManager>,
    events: Arc<dyn EventSink>,
    sender: mpsc::Sender<CoreCommand>,
    pipeline_events: mpsc::Sender<PipelineEvent>,
    sequence: u64,
    active: Option<ActiveSession>,
    resume_preparation: Option<ResumePreparation>,
    auto_advance: bool,
    queue_language: Option<String>,
    queue_preparation: Option<(String, String)>,
    selected_model: Option<SelectedModel>,
    model_state: Option<api::ModelState>,
    cached_models: Vec<CachedModel>,
    model_list_reply: Option<Reply<api::ModelList>>,
    exports: HashMap<String, CancellationToken>,
    reusable_worker: Option<AsrEngine>,
    worker_cleanups: usize,
    shutdown: Option<ShutdownState>,
}

impl CoreActor {
    async fn run(mut self, mut receiver: mpsc::Receiver<CoreCommand>) {
        if self.selected_model.is_some() {
            self.finish_model_list(query_cached_models().await);
        }
        while let Some(command) = receiver.recv().await {
            self.handle(command).await;
        }
        if let Some(active) = &self.active {
            active
                .pipeline
                .finish(PipelineEnd::Lifecycle(LifecycleStopReason::AppQuit));
        }
        for cancellation in self.exports.values() {
            cancellation.cancel();
        }
    }

    async fn handle(&mut self, command: CoreCommand) {
        match command {
            CoreCommand::Snapshot { reply } => respond(reply, self.snapshot().await),
            CoreCommand::ModelList { reply } => self.start_model_list(reply),
            CoreCommand::ModelListFinished { result } => self.finish_model_list(result),
            CoreCommand::ModelSelect { model, reply } => {
                respond(reply, self.select_model(model).await)
            }
            CoreCommand::StartLive {
                input,
                source,
                token,
                reply,
            } => self.start_live(input, source, token, reply).await,
            CoreCommand::FinishSession { input, end, reply } => {
                self.finish_session(input, end, reply).await
            }
            CoreCommand::ResumeSession { input, reply } => self.start_resume(input, reply),
            CoreCommand::ResumePrepared { job_id, result } => {
                self.finish_resume_preparation(job_id, result).await;
            }
            CoreCommand::EnqueueFiles {
                items,
                language,
                reply,
            } => respond(reply, self.enqueue(items, language).await),
            CoreCommand::StartFile {
                path,
                fingerprint,
                language,
                reply,
            } => respond(reply, self.start_file(path, fingerprint, language).await),
            CoreCommand::QueueSnapshot { reply } => respond(reply, self.queue_snapshot().await),
            CoreCommand::ReorderQueue { input, reply } => {
                respond(reply, self.reorder_queue(input).await)
            }
            CoreCommand::RemoveQueueItem { input, reply } => {
                respond(reply, self.remove_queue_item(input).await)
            }
            CoreCommand::ClearQueue { input, reply } => {
                respond(reply, self.clear_queue(input).await)
            }
            CoreCommand::StartQueue { input, reply } => {
                respond(reply, self.start_queue(input).await)
            }
            CoreCommand::PauseQueue { reply } => respond(reply, self.pause_queue().await),
            CoreCommand::History { input, reply } => {
                let store = self.store.clone();
                tokio::spawn(async move {
                    respond(reply, query_history(store, input).await);
                });
            }
            CoreCommand::HistoryGet { input, reply } => {
                let store = self.store.clone();
                tokio::spawn(async move {
                    respond(reply, get_history_detail(store, input).await);
                });
            }
            CoreCommand::HistoryRename { input, reply } => {
                respond(reply, self.history_rename(input).await)
            }
            CoreCommand::HistoryDelete { input, reply } => {
                respond(reply, self.history_delete(input).await)
            }
            CoreCommand::HistoryRender { input, reply } => {
                let store = self.store.clone();
                tokio::spawn(async move {
                    respond(reply, render_history(store, input).await);
                });
            }
            CoreCommand::ExportStart {
                input,
                destination,
                reply,
            } => respond(reply, self.start_export(input, destination).await),
            CoreCommand::ExportCancel {
                operation_id,
                reply,
            } => respond(reply, self.cancel_export(&operation_id)),
            CoreCommand::ExportProgress {
                operation_id,
                phase,
                completed_items,
                total_items,
                current_session_id,
            } => self.report_export_progress(
                operation_id,
                phase,
                completed_items,
                total_items,
                current_session_id,
            ),
            CoreCommand::ExportFinished {
                operation_id,
                result,
            } => self.finish_export(operation_id, result),
            CoreCommand::Pipeline(event) => self.handle_pipeline(*event).await,
            CoreCommand::RequestClose { reply } => respond(reply, self.request_close()),
            CoreCommand::Shutdown { reason, reply } => self.shutdown(reason, reply).await,
            CoreCommand::ReportCloseFailure { error, reply } => {
                self.report_close_failure(error);
                respond(reply, Ok(()));
            }
            CoreCommand::WorkerReleased => {
                self.worker_cleanups = self.worker_cleanups.saturating_sub(1);
                self.complete_shutdown_if_idle();
            }
            CoreCommand::QueuePrepared {
                job_id,
                candidate,
                model,
                result,
            } => {
                self.finish_queue_preparation(job_id, candidate, model, result)
                    .await;
            }
        }
    }

    async fn snapshot(&self) -> Result<api::AppSnapshot, CoreError> {
        let active_session = if let Some(active) = &self.active {
            Some(contract::detail(
                self.store
                    .session_snapshot(&active.session_id, 0, SEGMENT_PAGE_LIMIT)
                    .await?,
            ))
        } else {
            None
        };
        let history = contract::history_page(
            self.store
                .history(StoreHistoryQuery {
                    limit: SNAPSHOT_HISTORY_LIMIT,
                    ..StoreHistoryQuery::default()
                })
                .await?,
        )?;
        Ok(api::AppSnapshot {
            sequence: self.sequence.to_string(),
            active_session,
            history,
            queue: self.queue_snapshot().await?,
            model: self.model_state(),
        })
    }

    fn emit_error(&mut self, error: &CoreError) {
        let error = contract::app_error(error);
        self.emit(|sequence| api::AppEvent::NotificationError { sequence, error });
    }

    fn emit(&mut self, build: impl FnOnce(String) -> api::AppEvent) {
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("application event sequence exhausted");
        self.events.emit(build(self.sequence.to_string()));
    }
}

fn respond<T>(reply: Reply<T>, result: Result<T, CoreError>) {
    let _ = reply.send(result);
}

fn is_fatal_core_error(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Database(_)
            | CoreError::InvalidDatabase(_)
            | CoreError::StoreClosed
            | CoreError::WorkerProtocol(_)
            | CoreError::WorkerClosed
            | CoreError::WorkerUnavailable(_)
            | CoreError::WorkerExited(_)
            | CoreError::WorkerResponse {
                recoverable: false,
                ..
            }
    )
}

#[cfg(test)]
mod tests;
