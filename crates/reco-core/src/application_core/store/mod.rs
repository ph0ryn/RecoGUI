mod history;
mod model;
mod queue;
mod receipts;
mod schema;
mod session;

use history::*;
use model::*;
use queue::*;
use receipts::*;
use schema::*;
use session::*;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use time::{OffsetDateTime, macros::format_description};
use tokio::sync::{mpsc, oneshot};

use super::{
    domain::{
        DeleteSession, HistoryCursor, HistoryPage, HistoryQuery, HistorySort, LifecycleStopReason,
        NORMALIZED_SAMPLE_RATE, NewQueueItem, NewSegment, NewSession, PendingQueueSource,
        QueueItem, QueueItemState, QueueSnapshot, ResumeContext, SegmentMutationReceipt,
        SegmentRecord, SelectedModel, SessionMutationReceipt, SessionSnapshot, SessionState,
        SessionSummary, SourceKind, SplitReason,
    },
    error::CoreError,
};

pub const APPLICATION_SCHEMA_VERSION: u32 = 5;
const WRITER_CHANNEL_CAPACITY: usize = 64;
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
enum SessionOperation {
    StartRunning,
    BeginPause,
    CommitPaused { resume_sample: u64 },
    BeginStop,
    BeginStopPreparing,
    CompleteRunning,
    CompleteStopping,
    StopPaused,
    ResumePaused,
    RetryFailed,
    Fail { code: String, message: String },
    CompleteLifecycleStop { reason: LifecycleStopReason },
}

/// A cloneable handle to the single SQLite writer and independent read snapshots.
#[derive(Clone)]
pub struct Store {
    inner: Arc<StoreInner>,
    database_path: Arc<PathBuf>,
}

struct StoreInner {
    sender: Option<mpsc::Sender<WriterCommand>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for StoreInner {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum WriterCommand {
    CreateSession {
        session: NewSession,
        reply: oneshot::Sender<Result<SessionMutationReceipt, CoreError>>,
    },
    SessionOperation {
        session_id: String,
        expected_row_version: u64,
        operation: SessionOperation,
        reply: oneshot::Sender<Result<SessionMutationReceipt, CoreError>>,
    },
    AppendSegment {
        session_id: String,
        expected_row_version: u64,
        segment: NewSegment,
        reply: oneshot::Sender<Result<SegmentMutationReceipt, CoreError>>,
    },
    RecoverStartup {
        reply: oneshot::Sender<Result<usize, CoreError>>,
    },
    SetSelectedModel {
        model: SelectedModel,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    Enqueue {
        items: Vec<NewQueueItem>,
        reply: oneshot::Sender<Result<QueueSnapshot, CoreError>>,
    },
    ReorderQueue {
        item_ids: Vec<String>,
        expected_revision: u64,
        reply: oneshot::Sender<Result<QueueSnapshot, CoreError>>,
    },
    RemoveQueueItem {
        item_id: String,
        expected_revision: u64,
        reply: oneshot::Sender<Result<QueueSnapshot, CoreError>>,
    },
    ClearQueue {
        expected_revision: u64,
        reply: oneshot::Sender<Result<QueueSnapshot, CoreError>>,
    },
    InvalidateQueueItem {
        item_id: String,
        code: String,
        message: String,
        reply: oneshot::Sender<Result<QueueSnapshot, CoreError>>,
    },
    ClaimQueueItem {
        item_id: String,
        session: NewSession,
        reply: oneshot::Sender<Result<SessionMutationReceipt, CoreError>>,
    },
    RenameSession {
        session_id: String,
        expected_row_version: u64,
        title: String,
        reply: oneshot::Sender<Result<SessionMutationReceipt, CoreError>>,
    },
    DeleteSessions {
        sessions: Vec<DeleteSession>,
        reply: oneshot::Sender<Result<usize, CoreError>>,
    },
}

impl Store {
    pub fn open(database_path: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let database_path = database_path.into();
        if let Some(parent) = database_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let writer_path = database_path.clone();
        let (sender, mut receiver) = mpsc::channel(WRITER_CHANNEL_CAPACITY);
        let (ready_sender, ready_receiver) = std::sync::mpsc::sync_channel(1);
        let writer_thread = thread::Builder::new()
            .name("recogui-database-writer".into())
            .spawn(move || {
                let mut connection = match initialize_writer(&writer_path) {
                    Ok(connection) => {
                        let _ = ready_sender.send(Ok(()));
                        connection
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };

                while let Some(command) = receiver.blocking_recv() {
                    match command {
                        WriterCommand::CreateSession { session, reply } => {
                            let _ = reply.send(create_session(&mut connection, session));
                        }
                        WriterCommand::SessionOperation {
                            session_id,
                            expected_row_version,
                            operation,
                            reply,
                        } => {
                            let _ = reply.send(apply_session_operation(
                                &mut connection,
                                &session_id,
                                expected_row_version,
                                operation,
                            ));
                        }
                        WriterCommand::AppendSegment {
                            session_id,
                            expected_row_version,
                            segment,
                            reply,
                        } => {
                            let _ = reply.send(append_segment(
                                &mut connection,
                                &session_id,
                                expected_row_version,
                                &segment,
                            ));
                        }
                        WriterCommand::RecoverStartup { reply } => {
                            let _ = reply.send(recover_startup(&mut connection));
                        }
                        WriterCommand::SetSelectedModel { model, reply } => {
                            let _ = reply.send(set_selected_model(&mut connection, &model));
                        }
                        WriterCommand::Enqueue { items, reply } => {
                            let _ = reply.send(enqueue(&mut connection, &items));
                        }
                        WriterCommand::ReorderQueue {
                            item_ids,
                            expected_revision,
                            reply,
                        } => {
                            let _ = reply.send(reorder_queue(
                                &mut connection,
                                &item_ids,
                                expected_revision,
                            ));
                        }
                        WriterCommand::RemoveQueueItem {
                            item_id,
                            expected_revision,
                            reply,
                        } => {
                            let _ = reply.send(remove_queue_item(
                                &mut connection,
                                &item_id,
                                expected_revision,
                            ));
                        }
                        WriterCommand::ClearQueue {
                            expected_revision,
                            reply,
                        } => {
                            let _ = reply.send(clear_queue(&mut connection, expected_revision));
                        }
                        WriterCommand::InvalidateQueueItem {
                            item_id,
                            code,
                            message,
                            reply,
                        } => {
                            let _ = reply.send(invalidate_queue_item(
                                &mut connection,
                                &item_id,
                                &code,
                                &message,
                            ));
                        }
                        WriterCommand::ClaimQueueItem {
                            item_id,
                            session,
                            reply,
                        } => {
                            let _ =
                                reply.send(claim_queue_item(&mut connection, &item_id, session));
                        }
                        WriterCommand::RenameSession {
                            session_id,
                            expected_row_version,
                            title,
                            reply,
                        } => {
                            let _ = reply.send(rename_session(
                                &mut connection,
                                &session_id,
                                expected_row_version,
                                &title,
                            ));
                        }
                        WriterCommand::DeleteSessions { sessions, reply } => {
                            let _ = reply.send(delete_sessions(&mut connection, &sessions));
                        }
                    }
                }
            })?;

        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(Self {
                inner: Arc::new(StoreInner {
                    sender: Some(sender),
                    thread: Some(writer_thread),
                }),
                database_path: Arc::new(database_path),
            }),
            Ok(Err(error)) => {
                let _ = writer_thread.join();
                Err(error)
            }
            Err(error) => {
                let _ = writer_thread.join();
                Err(CoreError::BlockingTask(error.to_string()))
            }
        }
    }

    pub async fn create_session(
        &self,
        session: NewSession,
    ) -> Result<SessionMutationReceipt, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::CreateSession { session, reply })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    async fn session_operation(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        operation: SessionOperation,
    ) -> Result<SessionMutationReceipt, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::SessionOperation {
                session_id: session_id.into(),
                expected_row_version,
                operation,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn start_running(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::StartRunning,
        )
        .await
    }

    pub async fn begin_pause(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::BeginPause,
        )
        .await
    }

    pub async fn commit_paused(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        resume_sample: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::CommitPaused { resume_sample },
        )
        .await
    }

    pub async fn begin_stop(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::BeginStop,
        )
        .await
    }

    pub async fn begin_stop_preparing(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::BeginStopPreparing,
        )
        .await
    }

    pub async fn complete_running(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::CompleteRunning,
        )
        .await
    }

    pub async fn complete_stopping(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::CompleteStopping,
        )
        .await
    }

    pub async fn stop_paused(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::StopPaused,
        )
        .await
    }

    pub async fn complete_lifecycle_stop(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        reason: LifecycleStopReason,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::CompleteLifecycleStop { reason },
        )
        .await
    }

    pub async fn resume_paused(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::ResumePaused,
        )
        .await
    }

    pub async fn retry_failed_file(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::RetryFailed,
        )
        .await
    }

    pub async fn fail_session(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<SessionMutationReceipt, CoreError> {
        self.session_operation(
            session_id,
            expected_row_version,
            SessionOperation::Fail {
                code: code.into(),
                message: message.into(),
            },
        )
        .await
    }

    pub async fn append_segment(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        segment: NewSegment,
    ) -> Result<SegmentMutationReceipt, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::AppendSegment {
                session_id: session_id.into(),
                expected_row_version,
                segment,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn session_snapshot(
        &self,
        session_id: impl Into<String>,
        segment_offset: u32,
        segment_limit: u32,
    ) -> Result<SessionSnapshot, CoreError> {
        if !(1..=500).contains(&segment_limit) {
            return Err(CoreError::InvalidArgument(
                "segment page size must be between 1 and 500".into(),
            ));
        }
        let path = self.database_path.as_ref().clone();
        let session_id = session_id.into();
        tokio::task::spawn_blocking(move || {
            read_session_snapshot(&path, &session_id, segment_offset, segment_limit)
        })
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn recover_startup(&self) -> Result<usize, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::RecoverStartup { reply })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn set_selected_model(&self, model: SelectedModel) -> Result<(), CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::SetSelectedModel { model, reply })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn selected_model(&self) -> Result<Option<SelectedModel>, CoreError> {
        let path = self.database_path.as_ref().clone();
        tokio::task::spawn_blocking(move || read_selected_model(&path))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn enqueue(&self, items: Vec<NewQueueItem>) -> Result<QueueSnapshot, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::Enqueue { items, reply })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn reorder_queue(
        &self,
        item_ids: Vec<String>,
        expected_revision: u64,
    ) -> Result<QueueSnapshot, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::ReorderQueue {
                item_ids,
                expected_revision,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn remove_queue_item(
        &self,
        item_id: impl Into<String>,
        expected_revision: u64,
    ) -> Result<QueueSnapshot, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::RemoveQueueItem {
                item_id: item_id.into(),
                expected_revision,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn clear_queue(&self, expected_revision: u64) -> Result<QueueSnapshot, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::ClearQueue {
                expected_revision,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn invalidate_queue_item(
        &self,
        item_id: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<QueueSnapshot, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::InvalidateQueueItem {
                item_id: item_id.into(),
                code: code.into(),
                message: message.into(),
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn claim_queue_item(
        &self,
        item_id: impl Into<String>,
        session: NewSession,
    ) -> Result<SessionMutationReceipt, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::ClaimQueueItem {
                item_id: item_id.into(),
                session,
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn queue_snapshot(&self) -> Result<QueueSnapshot, CoreError> {
        let path = self.database_path.as_ref().clone();
        tokio::task::spawn_blocking(move || {
            let connection = open_reader(&path)?;
            queue_snapshot_from(&connection)
        })
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn next_pending_queue_source(&self) -> Result<Option<PendingQueueSource>, CoreError> {
        let path = self.database_path.as_ref().clone();
        tokio::task::spawn_blocking(move || read_next_pending_queue_source(&path))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn resume_context(
        &self,
        session_id: impl Into<String>,
    ) -> Result<ResumeContext, CoreError> {
        let path = self.database_path.as_ref().clone();
        let session_id = session_id.into();
        tokio::task::spawn_blocking(move || read_resume_context(&path, &session_id))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn history(&self, query: HistoryQuery) -> Result<HistoryPage, CoreError> {
        let path = self.database_path.as_ref().clone();
        tokio::task::spawn_blocking(move || read_history(&path, &query))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub async fn rename_session(
        &self,
        session_id: impl Into<String>,
        expected_row_version: u64,
        title: impl Into<String>,
    ) -> Result<SessionMutationReceipt, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::RenameSession {
                session_id: session_id.into(),
                expected_row_version,
                title: title.into(),
                reply,
            })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    pub async fn delete_sessions(&self, sessions: Vec<DeleteSession>) -> Result<usize, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender()
            .send(WriterCommand::DeleteSessions { sessions, reply })
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }

    fn sender(&self) -> &mpsc::Sender<WriterCommand> {
        self.inner
            .sender
            .as_ref()
            .expect("store sender exists while its shared inner value is alive")
    }
}

#[cfg(test)]
mod tests;
