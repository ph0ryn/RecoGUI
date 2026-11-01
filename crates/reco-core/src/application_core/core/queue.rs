use super::*;

#[derive(Default)]
pub(super) struct QueueRuntime {
    pub(super) auto_advance: bool,
    pub(super) language: Option<String>,
    pub(super) preparation: Option<QueuePreparation>,
}

pub(super) struct QueuePreparation {
    job_id: String,
    item_id: String,
}

impl CoreActor {
    pub(super) async fn enqueue(
        &mut self,
        items: Vec<NewQueueItem>,
        language: Option<String>,
    ) -> Result<api::QueueSnapshot, CoreError> {
        let before = self.store.queue_snapshot().await?;
        let was_empty_and_idle =
            before.items.is_empty() && self.active.is_none() && self.resume_preparation.is_none();
        let snapshot = self.store.enqueue(items).await?;
        self.queue.language = language;
        let start_result = if was_empty_and_idle && !snapshot.items.is_empty() {
            self.queue.auto_advance = true;
            self.start_next_queue_item().await
        } else {
            Ok(())
        };
        let snapshot = self.queue_snapshot().await?;
        self.emit_queue(snapshot.clone());
        start_result?;
        Ok(snapshot)
    }

    pub(super) async fn queue_snapshot(&self) -> Result<api::QueueSnapshot, CoreError> {
        Ok(contract::queue(
            self.store.queue_snapshot().await?,
            self.queue.auto_advance,
        ))
    }

    pub(super) async fn reorder_queue(
        &mut self,
        input: api::QueueReorder,
    ) -> Result<api::QueueSnapshot, CoreError> {
        let revision = contract::parse_decimal(&input.expected_revision, "queue revision")?;
        self.store.reorder_queue(input.item_ids, revision).await?;
        self.queue.preparation = None;
        if self.active.is_none() && self.queue.auto_advance {
            self.start_next_queue_item().await?;
        }
        let snapshot = self.queue_snapshot().await?;
        self.emit_queue(snapshot.clone());
        Ok(snapshot)
    }

    pub(super) async fn remove_queue_item(
        &mut self,
        input: api::QueueRemove,
    ) -> Result<api::QueueSnapshot, CoreError> {
        let revision = contract::parse_decimal(&input.expected_revision, "queue revision")?;
        self.store
            .remove_queue_item(input.item_id, revision)
            .await?;
        self.queue.preparation = None;
        if self.active.is_none() && self.queue.auto_advance {
            self.start_next_queue_item().await?;
        }
        let snapshot = self.queue_snapshot().await?;
        self.emit_queue(snapshot.clone());
        Ok(snapshot)
    }

    pub(super) async fn clear_queue(
        &mut self,
        input: api::QueueRevision,
    ) -> Result<api::QueueSnapshot, CoreError> {
        let revision = contract::parse_decimal(&input.expected_revision, "queue revision")?;
        let stored = self.store.clear_queue(revision).await?;
        self.queue.auto_advance = false;
        self.queue.preparation = None;
        self.release_reusable_worker();
        let snapshot = contract::queue(stored, false);
        self.emit_queue(snapshot.clone());
        Ok(snapshot)
    }

    pub(super) async fn start_queue(
        &mut self,
        input: api::QueueStart,
    ) -> Result<api::QueueSnapshot, CoreError> {
        if self.resume_preparation.is_some() {
            return Err(CoreError::InvalidState {
                entity: "session",
                expected: "resume preparation to finish before starting the queue".into(),
                actual: "resume preparation in progress".into(),
            });
        }
        let expected = contract::parse_decimal(&input.expected_revision, "queue revision")?;
        let current = self.store.queue_snapshot().await?;
        if current.revision != expected {
            return Err(CoreError::StaleVersion {
                entity: "queue",
                expected,
                actual: current.revision,
            });
        }
        self.queue.auto_advance = true;
        self.queue.language = input.language;
        if self.active.is_none() {
            self.start_next_queue_item().await?;
        }
        let snapshot = self.queue_snapshot().await?;
        self.emit_queue(snapshot.clone());
        Ok(snapshot)
    }

    pub(super) async fn pause_queue(&mut self) -> Result<api::QueueSnapshot, CoreError> {
        self.queue.auto_advance = false;
        self.queue.preparation = None;
        self.release_reusable_worker();
        let snapshot = self.queue_snapshot().await?;
        self.emit_queue(snapshot.clone());
        Ok(snapshot)
    }

    pub(super) async fn start_next_queue_item(&mut self) -> Result<(), CoreError> {
        if self.active.is_some()
            || self.resume_preparation.is_some()
            || !self.queue.auto_advance
            || self.queue.preparation.is_some()
        {
            return Ok(());
        }
        let Some(candidate) = self.store.next_pending_queue_source().await? else {
            self.queue.auto_advance = false;
            self.release_reusable_worker();
            return Ok(());
        };
        let Some(model) = self.model.selected.clone() else {
            self.queue.auto_advance = false;
            self.release_reusable_worker();
            return Err(CoreError::WorkerUnavailable("no model is selected".into()));
        };
        if self.model_state().status != api::ModelStatus::Ready {
            self.queue.auto_advance = false;
            self.release_reusable_worker();
            return Err(CoreError::WorkerUnavailable(
                "the selected model revision has not been verified as available".into(),
            ));
        }
        let job_id = Uuid::new_v4().to_string();
        self.queue.preparation = Some(QueuePreparation {
            job_id: job_id.clone(),
            item_id: candidate.item_id.clone(),
        });
        let path = PathBuf::from(&candidate.source_path);
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let result = fingerprint_file_async(path).await;
            let _ = sender
                .send(CoreCommand::QueuePrepared {
                    job_id,
                    candidate,
                    model,
                    result,
                })
                .await;
        });
        Ok(())
    }

    pub(super) async fn finish_queue_preparation(
        &mut self,
        job_id: String,
        candidate: PendingQueueSource,
        model: SelectedModel,
        result: Result<FileFingerprint, CoreError>,
    ) {
        let current = self.queue.preparation.take();
        let is_current = current.as_ref().is_some_and(|pending| {
            pending.job_id == job_id && pending.item_id == candidate.item_id
        });
        if !is_current {
            self.queue.preparation = current;
            return;
        }
        if self.active.is_some() || !self.queue.auto_advance {
            self.release_reusable_worker();
            self.complete_shutdown_if_idle();
            return;
        }
        let action = match result {
            Ok(fingerprint) if fingerprint.value == candidate.source_fingerprint => {
                self.claim_file(candidate, fingerprint, model).await
            }
            Ok(_) | Err(CoreError::FileChanged) => self
                .store
                .invalidate_queue_item(
                    candidate.item_id,
                    "sourceChanged",
                    "The queued audio file changed after it was added",
                )
                .await
                .map(|_| ()),
            Err(error) => self
                .store
                .invalidate_queue_item(candidate.item_id, "sourceUnavailable", error.to_string())
                .await
                .map(|_| ()),
        };
        if let Err(error) = action {
            self.queue.auto_advance = false;
            self.release_reusable_worker();
            self.emit_error(&error);
            self.complete_shutdown_if_idle();
            return;
        }
        if self.active.is_none() {
            if let Ok(queue) = self.queue_snapshot().await {
                self.emit_queue(queue);
            }
            if let Err(error) = self.start_next_queue_item().await {
                self.queue.auto_advance = false;
                self.release_reusable_worker();
                self.emit_error(&error);
            }
        }
        self.complete_shutdown_if_idle();
    }

    pub(super) async fn claim_file(
        &mut self,
        candidate: PendingQueueSource,
        fingerprint: FileFingerprint,
        model: SelectedModel,
    ) -> Result<(), CoreError> {
        self.begin_file(
            PathBuf::from(candidate.source_path),
            candidate.display_name,
            fingerprint,
            model,
            self.queue.language.clone(),
            Some(candidate.item_id),
        )
        .await?;
        let queue = self.queue_snapshot().await?;
        self.emit_queue(queue);
        Ok(())
    }

    pub(super) fn emit_queue(&mut self, queue: api::QueueSnapshot) {
        self.emit(|sequence| api::AppEvent::QueueChanged { sequence, queue });
    }
}

pub(super) fn prepare_queue_items(paths: Vec<PathBuf>) -> Result<Vec<NewQueueItem>, CoreError> {
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        let fingerprint = fingerprint_file(&path)?;
        let display_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| CoreError::InvalidArgument("audio file name is not UTF-8".into()))?
            .to_owned();
        items.push(NewQueueItem {
            item_id: Uuid::new_v4().to_string(),
            display_name,
            source_path: path.to_string_lossy().into_owned(),
            source_fingerprint: fingerprint.value,
        });
    }
    Ok(items)
}
