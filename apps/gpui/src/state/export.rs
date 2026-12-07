//! Export progress and completion state.
//!
//! The core reports progress while rendering and publishing an export, then a single completion
//! record. The tracker keeps the last operation so the interface can show progress, cancellation,
//! partial failures, and allow a retry of the failed sessions.

use reco_core::api_types::{ExportCompletion, ExportFormat, ExportProgress, ExportStartResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportState {
    Running,
    Canceling,
    Completed,
    Canceled,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportOperation {
    pub operation_id: Option<String>,
    pub session_ids: Vec<String>,
    pub format: ExportFormat,
    pub progress: f32,
    pub state: ExportState,
    pub failed_session_ids: Vec<String>,
}

#[derive(Debug, Default)]
pub struct ExportTracker {
    operation: Option<ExportOperation>,
}

impl ExportTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn operation(&self) -> Option<&ExportOperation> {
        self.operation.as_ref()
    }

    /// Records a requested export before the destination dialog resolves.
    pub fn start(&mut self, session_ids: Vec<String>, format: ExportFormat) {
        self.operation = Some(ExportOperation {
            operation_id: None,
            session_ids,
            format,
            progress: 0.0,
            state: ExportState::Running,
            failed_session_ids: Vec::new(),
        });
    }

    /// Applies the response to the start request. A cancelled dialog discards the operation.
    pub fn apply_start_result(&mut self, result: ExportStartResult) {
        if result.canceled {
            self.operation = None;
            return;
        }
        if let Some(operation) = &mut self.operation
            && let Some(operation_id) = result.operation_id
        {
            operation.operation_id = Some(operation_id);
        }
    }

    pub fn on_progress(&mut self, progress: ExportProgress) {
        let Some(operation) = &mut self.operation else {
            return;
        };
        operation.operation_id = Some(progress.operation_id);
        operation.progress = if progress.total_items == 0 {
            0.0
        } else {
            progress.completed_items as f32 / progress.total_items as f32
        };
        operation.state = ExportState::Running;
    }

    pub fn on_finished(&mut self, completion: ExportCompletion) {
        let Some(operation) = &mut self.operation else {
            return;
        };
        operation.operation_id = Some(completion.operation_id);
        operation.progress = 1.0;
        operation.failed_session_ids = completion
            .failures
            .iter()
            .map(|failure| failure.session_id.clone())
            .collect();
        operation.state = if completion.canceled {
            ExportState::Canceled
        } else if operation.failed_session_ids.is_empty() {
            ExportState::Completed
        } else {
            ExportState::Failed
        };
    }

    pub fn request_cancel(&mut self) {
        if let Some(operation) = &mut self.operation
            && matches!(operation.state, ExportState::Running)
        {
            operation.state = ExportState::Canceling;
        }
    }

    /// The cancel request failed, so the operation is running again.
    pub fn cancel_failed(&mut self) {
        if let Some(operation) = &mut self.operation
            && matches!(operation.state, ExportState::Canceling)
        {
            operation.state = ExportState::Running;
        }
    }

    pub fn dismiss(&mut self) {
        self.operation = None;
    }
}

#[cfg(test)]
mod tests {
    use reco_core::api_types::{AppError, AppErrorCode, ExportFailure};

    use super::*;

    fn error() -> AppError {
        AppError {
            code: AppErrorCode::Internal,
            message: "failed".into(),
            recoverable: false,
        }
    }

    fn progress(operation_id: &str, completed: u32, total: u32) -> ExportProgress {
        ExportProgress {
            operation_id: operation_id.into(),
            phase: reco_core::api_types::ExportPhase::Writing,
            completed_items: completed,
            total_items: total,
            current_session_id: None,
        }
    }

    fn completion(
        operation_id: &str,
        canceled: bool,
        failed_session_ids: &[&str],
    ) -> ExportCompletion {
        ExportCompletion {
            operation_id: operation_id.into(),
            canceled,
            exported_session_ids: Vec::new(),
            failures: failed_session_ids
                .iter()
                .map(|session_id| ExportFailure {
                    session_id: (*session_id).into(),
                    error: error(),
                })
                .collect(),
        }
    }

    #[test]
    fn progress_and_completion_track_the_operation() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into(), "b".into()], ExportFormat::Srt);
        assert_eq!(tracker.operation().unwrap().progress, 0.0);

        tracker.on_progress(progress("op-1", 1, 4));
        let operation = tracker.operation().unwrap();
        assert_eq!(operation.operation_id.as_deref(), Some("op-1"));
        assert!((operation.progress - 0.25).abs() < f32::EPSILON);
        assert_eq!(operation.state, ExportState::Running);

        tracker.on_finished(completion("op-1", false, &[]));
        let operation = tracker.operation().unwrap();
        assert_eq!(operation.state, ExportState::Completed);
        assert_eq!(operation.progress, 1.0);
        assert!(operation.failed_session_ids.is_empty());
    }

    #[test]
    fn a_completion_with_failures_is_partial_success() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into(), "b".into()], ExportFormat::Json);

        tracker.on_finished(completion("op-2", false, &["b"]));

        let operation = tracker.operation().unwrap();
        assert_eq!(operation.state, ExportState::Failed);
        assert_eq!(operation.failed_session_ids, ["b".to_owned()]);
    }

    #[test]
    fn a_canceled_completion_is_distinct_from_failure() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into()], ExportFormat::Txt);

        tracker.on_finished(completion("op-3", true, &[]));

        assert_eq!(tracker.operation().unwrap().state, ExportState::Canceled);
    }

    #[test]
    fn cancellation_round_trips_through_the_core() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into()], ExportFormat::Txt);
        tracker.apply_start_result(ExportStartResult {
            canceled: false,
            operation_id: Some("op-4".into()),
        });

        tracker.request_cancel();
        assert_eq!(tracker.operation().unwrap().state, ExportState::Canceling);

        tracker.cancel_failed();
        assert_eq!(tracker.operation().unwrap().state, ExportState::Running);

        tracker.request_cancel();
        tracker.on_finished(completion("op-4", true, &[]));
        assert_eq!(tracker.operation().unwrap().state, ExportState::Canceled);
    }

    #[test]
    fn a_canceled_destination_dialog_discards_the_operation() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into()], ExportFormat::Vtt);

        tracker.apply_start_result(ExportStartResult {
            canceled: true,
            operation_id: None,
        });

        assert!(tracker.operation().is_none());
    }

    #[test]
    fn dismissing_clears_the_operation() {
        let mut tracker = ExportTracker::new();
        tracker.start(vec!["a".into()], ExportFormat::Markdown);
        tracker.dismiss();

        assert!(tracker.operation().is_none());
    }

    #[test]
    fn events_without_an_operation_are_ignored() {
        let mut tracker = ExportTracker::new();
        tracker.on_progress(progress("op-5", 1, 2));
        tracker.on_finished(completion("op-5", false, &[]));

        assert!(tracker.operation().is_none());
    }
}
