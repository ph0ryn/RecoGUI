use super::*;

impl CoreActor {
    pub(super) fn request_close(&mut self) -> Result<bool, CoreError> {
        let requires_confirmation =
            self.active.is_some() || self.resume_preparation.is_some() || !self.exports.is_empty();
        if requires_confirmation {
            let active_session_id = self
                .active
                .as_ref()
                .map(|active| active.session_id.clone())
                .or_else(|| {
                    self.resume_preparation
                        .as_ref()
                        .map(|pending| pending.session_id.clone())
                });
            let active_export_ids = self.exports.keys().cloned().collect();
            self.emit(|sequence| api::AppEvent::CloseConfirmationRequired {
                sequence,
                active_session_id,
                active_export_ids,
            });
        }
        Ok(!requires_confirmation)
    }

    pub(super) fn report_close_failure(&mut self, error: api::AppError) {
        let active_session_id = self
            .active
            .as_ref()
            .map(|active| active.session_id.clone())
            .or_else(|| {
                self.resume_preparation
                    .as_ref()
                    .map(|pending| pending.session_id.clone())
            });
        self.emit(|sequence| api::AppEvent::CloseForceRequired {
            sequence,
            active_session_id,
            error,
        });
    }

    pub(super) async fn shutdown(&mut self, reason: LifecycleStopReason, reply: Reply<()>) {
        self.queue.auto_advance = false;
        self.queue.preparation = None;
        self.release_reusable_worker();
        for cancellation in self.exports.values() {
            cancellation.cancel();
        }
        if self.shutdown.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "application",
                    expected: "one shutdown request".into(),
                    actual: "shutdown already pending".into(),
                }),
            );
            return;
        }
        if let Some(active) = self.active.as_mut() {
            if active.pending_end.is_some() {
                active.pipeline.finish(PipelineEnd::Lifecycle(reason));
                self.shutdown = Some(ShutdownState { reason, reply });
                return;
            }
            let transition = if active.preparing {
                self.store
                    .begin_stop_preparing(&active.session_id, active.row_version)
                    .await
            } else {
                self.store
                    .begin_stop(&active.session_id, active.row_version)
                    .await
            };
            match transition {
                Ok(receipt) => {
                    active.row_version = receipt.row_version;
                    active.pending_end = Some(PipelineEnd::Lifecycle(reason));
                    active.pipeline.finish(PipelineEnd::Lifecycle(reason));
                    self.shutdown = Some(ShutdownState { reason, reply });
                    self.emit_active_upsert().await;
                }
                Err(error) => respond(reply, Err(error)),
            }
        } else if self.exports.is_empty()
            && self.model.cleanups == 0
            && self.model.list_reply.is_none()
            && self.resume_preparation.is_none()
        {
            if matches!(reason, LifecycleStopReason::AppQuit) {
                self.runtime_guard = None;
            }
            respond(reply, Ok(()));
        } else {
            self.shutdown = Some(ShutdownState { reason, reply });
        }
    }

    pub(super) fn complete_shutdown_if_idle(&mut self) {
        if self.active.is_none()
            && self.exports.is_empty()
            && self.model.reusable_worker.is_none()
            && self.model.cleanups == 0
            && self.model.list_reply.is_none()
            && self.resume_preparation.is_none()
            && let Some(shutdown) = self.shutdown.take()
        {
            if matches!(shutdown.reason, LifecycleStopReason::AppQuit) {
                self.runtime_guard = None;
            }
            respond(shutdown.reply, Ok(()));
        }
    }
}
