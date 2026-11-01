use super::*;

impl CoreActor {
    pub(super) async fn handle_pipeline(&mut self, event: PipelineEvent) {
        match event {
            PipelineEvent::CaptureStarted {
                session_id,
                run_id,
                acknowledgement,
            } => {
                if !self.is_active_run(&session_id, &run_id) {
                    let _ = acknowledgement.send(false);
                    return;
                }
                if self
                    .active
                    .as_ref()
                    .and_then(|active| active.pending_end)
                    .is_some()
                {
                    let _ = acknowledgement.send(true);
                    return;
                }
                self.acknowledge_pipeline_start(acknowledgement).await;
            }
            PipelineEvent::Ready {
                session_id,
                run_id,
                acknowledgement,
            } => {
                let valid = self.is_active_run(&session_id, &run_id);
                if !valid {
                    let _ = acknowledgement.send(false);
                    return;
                }
                if self
                    .active
                    .as_ref()
                    .and_then(|active| active.pending_end)
                    .is_some()
                {
                    let _ = acknowledgement.send(true);
                    return;
                }
                let (id, version) = {
                    let active = self.active.as_ref().expect("active run was checked");
                    (active.session_id.clone(), active.row_version)
                };
                match self.store.start_running(&id, version).await {
                    Ok(receipt) => {
                        if let Some(active) = self.active.as_mut() {
                            active.row_version = receipt.row_version;
                            active.preparing = false;
                        }
                        self.acknowledge_pipeline_start(acknowledgement).await;
                    }
                    Err(error) => {
                        let _ = acknowledgement.send(false);
                        self.fail_active(error).await;
                    }
                }
            }
            PipelineEvent::Segment {
                session_id,
                run_id,
                index,
                speech,
                transcription,
                acknowledgement,
            } => {
                if !self.is_active_run(&session_id, &run_id) {
                    let _ = acknowledgement.send(false);
                    return;
                }
                let version = self
                    .active
                    .as_ref()
                    .expect("active run was checked")
                    .row_version;
                let segment = NewSegment {
                    index,
                    start_sample: speech.start_sample,
                    end_sample: speech.end_sample(),
                    split_reason: speech.split_reason,
                    text: transcription.text,
                    raw_text: Some(transcription.raw_text),
                    language: transcription.language,
                    vad: speech.vad,
                    transcription: transcription.diagnostics,
                    decode_ms: 0,
                    queue_wait_ms: 0,
                };
                let committed_sample = segment.end_sample;
                match self
                    .store
                    .append_segment(&session_id, version, segment)
                    .await
                {
                    Ok(receipt) => {
                        if let Some(active) = self.active.as_mut() {
                            active.row_version = receipt.row_version;
                            active.resume_sample = active.resume_sample.max(committed_sample);
                        }
                        let segment = contract::segment(receipt.segment);
                        self.emit(|sequence| api::AppEvent::SegmentCommitted {
                            sequence,
                            session_id: receipt.session_id,
                            row_version: receipt.row_version.to_string(),
                            segment_count: receipt.total_segments,
                            recognized_segment_count: receipt.recognized_segments,
                            character_count: u32::try_from(receipt.characters).unwrap_or(u32::MAX),
                            duration_ms: receipt.media_duration_ms as f64,
                            segment,
                        });
                        let _ = acknowledgement.send(true);
                    }
                    Err(error) => {
                        let _ = acknowledgement.send(false);
                        self.fail_active(error).await;
                    }
                }
            }
            PipelineEvent::Progress {
                session_id,
                run_id,
                processed_sample,
                queued_segments,
            } => {
                if self.is_active_run(&session_id, &run_id) {
                    if let Some(active) = self.active.as_mut() {
                        active.resume_sample = active.resume_sample.max(processed_sample);
                    }
                    self.emit(|sequence| api::AppEvent::SessionProgress {
                        sequence,
                        session_id,
                        run_id,
                        processed_audio_ms: processed_sample as f64 / 16.0,
                        total_audio_ms: None,
                        queued_segments,
                    });
                }
            }
            PipelineEvent::Finished {
                session_id,
                run_id,
                end,
                resume_sample,
                worker,
            } => {
                if self.is_active_run(&session_id, &run_id) {
                    self.model.reusable_worker = worker;
                    self.finish_active(end, resume_sample).await;
                    if self.active.is_none() && self.queue.preparation.is_none() {
                        self.release_reusable_worker();
                    }
                } else if let Some(worker) = worker {
                    self.release_worker(worker);
                }
            }
            PipelineEvent::Failed {
                session_id,
                run_id,
                error,
            } => {
                if self.is_active_run(&session_id, &run_id) {
                    if let Some(reason) = self.shutdown.as_ref().map(|shutdown| shutdown.reason) {
                        let resume_sample = self
                            .active
                            .as_ref()
                            .map_or(0, |active| active.resume_sample);
                        self.emit_error(&error);
                        self.finish_active(PipelineEnd::Lifecycle(reason), resume_sample)
                            .await;
                    } else {
                        self.fail_active(error).await;
                    }
                }
            }
        }
    }

    pub(super) async fn finish_active(&mut self, end: PipelineEnd, resume_sample: u64) {
        let Some(active) = self.active.as_ref() else {
            return;
        };
        let id = active.session_id.clone();
        let version = active.row_version;
        let pending_end = active.pending_end.unwrap_or(end);
        let shutdown_reason = self.shutdown.as_ref().map(|shutdown| shutdown.reason);
        let result = match (pending_end, shutdown_reason) {
            (PipelineEnd::Pause, Some(reason)) => {
                match self.store.commit_paused(&id, version, resume_sample).await {
                    Ok(paused) => {
                        self.store
                            .complete_lifecycle_stop(&id, paused.row_version, reason)
                            .await
                    }
                    Err(error) => Err(error),
                }
            }
            (PipelineEnd::UserStop | PipelineEnd::Lifecycle(_), Some(reason)) => {
                self.store
                    .complete_lifecycle_stop(&id, version, reason)
                    .await
            }
            (PipelineEnd::Natural, _) => self.store.complete_running(&id, version).await,
            (PipelineEnd::Pause, None) => {
                self.store.commit_paused(&id, version, resume_sample).await
            }
            (PipelineEnd::UserStop, None) => self.store.complete_stopping(&id, version).await,
            (PipelineEnd::Lifecycle(reason), None) => {
                self.store
                    .complete_lifecycle_stop(&id, version, reason)
                    .await
            }
        };
        match result {
            Ok(_) => {
                let detail = self
                    .store
                    .session_snapshot(&id, 0, SEGMENT_PAGE_LIMIT)
                    .await
                    .map(contract::detail);
                if let Ok(detail) = &detail {
                    let summary = detail.summary.clone();
                    self.emit(|sequence| api::AppEvent::SessionUpserted {
                        sequence,
                        session: summary,
                    });
                }
                let mut active = self.active.take().expect("active session still exists");
                if let Some(reply) = active.finish_reply.take() {
                    respond(reply, detail);
                }
                if let Some(reply) = active.start_reply.take() {
                    respond(
                        reply,
                        Err(CoreError::InvalidState {
                            entity: "session",
                            expected: "running".into(),
                            actual: "finished during preparation".into(),
                        }),
                    );
                }
                if self.queue.auto_advance
                    && pending_end != PipelineEnd::Pause
                    && let Err(error) = self.start_next_queue_item().await
                {
                    self.queue.auto_advance = false;
                    self.emit_error(&error);
                }
                self.complete_shutdown_if_idle();
            }
            Err(error) => self.fail_active(error).await,
        }
    }

    pub(super) async fn fail_active(&mut self, error: CoreError) {
        let Some(active) = self.active.take() else {
            return;
        };
        debug_assert!(active.start_reply.is_none() || active.finish_reply.is_none());
        let pending_reply = active.start_reply.or(active.finish_reply);
        active.pipeline.finish(PipelineEnd::UserStop);
        let fatal = is_fatal_core_error(&error);
        if fatal {
            self.queue.auto_advance = false;
        }
        let failed = self
            .store
            .fail_session(
                &active.session_id,
                active.row_version,
                error.code(),
                error.to_string(),
            )
            .await;
        if let Ok(receipt) = failed
            && let Ok(snapshot) = self.store.session_snapshot(&receipt.session_id, 0, 1).await
        {
            let summary = contract::snapshot_summary(&snapshot);
            self.emit(|sequence| api::AppEvent::SessionUpserted {
                sequence,
                session: summary,
            });
        }
        self.emit_error(&error);
        if self.queue.auto_advance
            && !fatal
            && let Err(next_error) = self.start_next_queue_item().await
        {
            self.queue.auto_advance = false;
            self.emit_error(&next_error);
        }
        self.complete_shutdown_if_idle();
        if let Some(reply) = pending_reply {
            respond(reply, Err(error));
        }
    }

    pub(super) async fn acknowledge_pipeline_start(
        &mut self,
        acknowledgement: oneshot::Sender<bool>,
    ) {
        match self.active_detail().await {
            Ok(detail) => {
                self.emit(|sequence| api::AppEvent::SessionUpserted {
                    sequence,
                    session: detail.summary.clone(),
                });
                if let Some(reply) = self
                    .active
                    .as_mut()
                    .and_then(|active| active.start_reply.take())
                {
                    respond(reply, Ok(detail));
                }
                let _ = acknowledgement.send(true);
            }
            Err(error) => {
                let _ = acknowledgement.send(false);
                self.fail_active(error).await;
            }
        }
    }

    pub(super) async fn emit_active_upsert(&mut self) {
        let summary = match self.active_detail().await {
            Ok(detail) => detail.summary,
            Err(error) => {
                self.emit_error(&error);
                return;
            }
        };
        self.emit(|sequence| api::AppEvent::SessionUpserted {
            sequence,
            session: summary,
        });
    }

    pub(super) fn is_active_run(&self, session_id: &str, run_id: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.session_id == session_id && active.run_id == run_id)
    }

    pub(super) fn spawn(&self, spec: PipelineSpec) -> PipelineHandle {
        spawn_pipeline(spec, self.audio.clone(), self.pipeline_events.clone())
    }

    pub(super) fn pipeline_sender(&self) -> mpsc::Sender<CoreCommand> {
        self.sender.clone()
    }
}
