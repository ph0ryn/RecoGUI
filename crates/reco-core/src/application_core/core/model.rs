use super::*;

#[derive(Default)]
pub(super) struct ModelRuntime {
    pub(super) selected: Option<SelectedModel>,
    pub(super) state: Option<api::ModelState>,
    pub(super) cached: Vec<CachedModel>,
    pub(super) list_reply: Option<Reply<api::ModelList>>,
    pub(super) reusable_worker: Option<AsrEngine>,
    pub(super) cleanups: usize,
}

impl CoreActor {
    pub(super) fn model_state(&self) -> api::ModelState {
        self.model.state.clone().unwrap_or_else(|| api::ModelState {
            status: if self.model.selected.is_some() {
                api::ModelStatus::Checking
            } else {
                api::ModelStatus::Unselected
            },
            selected: self
                .model
                .selected
                .as_ref()
                .map(|model| api::ModelReference {
                    repo_id: model.repo_id.clone(),
                    revision: model.revision.clone(),
                    file_name: model.file_name.clone(),
                }),
            error: None,
        })
    }

    pub(super) fn start_model_list(&mut self, reply: Reply<api::ModelList>) {
        if self.active.is_some() && !self.model.cached.is_empty() {
            respond(
                reply,
                Ok(api::ModelList {
                    models: self
                        .model
                        .cached
                        .clone()
                        .into_iter()
                        .map(contract::cached_model)
                        .collect(),
                    state: self.model_state(),
                }),
            );
            return;
        }
        if self.model.list_reply.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "model catalog",
                    expected: "one in-flight refresh".into(),
                    actual: "refresh already in progress".into(),
                }),
            );
            return;
        }
        self.model.state = Some(api::ModelState {
            status: api::ModelStatus::Checking,
            selected: self
                .model
                .selected
                .as_ref()
                .map(|model| api::ModelReference {
                    repo_id: model.repo_id.clone(),
                    revision: model.revision.clone(),
                    file_name: model.file_name.clone(),
                }),
            error: None,
        });
        self.emit_model();
        self.model.list_reply = Some(reply);
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let result = query_cached_models().await;
            let _ = sender.send(CoreCommand::ModelListFinished { result }).await;
        });
    }

    pub(super) fn finish_model_list(&mut self, result: Result<Vec<CachedModel>, CoreError>) {
        let reply = self.model.list_reply.take();
        let models = match result {
            Ok(models) => models,
            Err(error) => {
                self.model.state = Some(api::ModelState {
                    status: api::ModelStatus::Error,
                    selected: self.model_state().selected,
                    error: Some(contract::app_error(&error)),
                });
                self.emit_model();
                if let Some(reply) = reply {
                    respond(reply, Err(error));
                }
                self.complete_shutdown_if_idle();
                return;
            }
        };
        self.model.cached = models;
        let selected = self
            .model
            .selected
            .as_ref()
            .map(|model| api::ModelReference {
                repo_id: model.repo_id.clone(),
                revision: model.revision.clone(),
                file_name: model.file_name.clone(),
            });
        let selected_available = selected.as_ref().is_some_and(|selected| {
            self.model.cached.iter().any(|candidate| {
                candidate.repo_id == selected.repo_id
                    && candidate.revision == selected.revision
                    && Some(&candidate.file_name) == selected.file_name.as_ref()
            })
        });
        self.model.state = Some(api::ModelState {
            status: match (&selected, selected_available) {
                (None, _) => api::ModelStatus::Unselected,
                (Some(_), true) => api::ModelStatus::Ready,
                (Some(_), false) => api::ModelStatus::Unavailable,
            },
            selected,
            error: None,
        });
        self.emit_model();
        if let Some(reply) = reply {
            respond(
                reply,
                Ok(api::ModelList {
                    models: self
                        .model
                        .cached
                        .clone()
                        .into_iter()
                        .map(contract::cached_model)
                        .collect(),
                    state: self.model_state(),
                }),
            );
        }
        self.complete_shutdown_if_idle();
    }

    pub(super) async fn select_model(
        &mut self,
        model: api::ModelReference,
    ) -> Result<api::ModelState, CoreError> {
        if self.active.is_some() || self.resume_preparation.is_some() {
            return Err(CoreError::InvalidState {
                entity: "session",
                expected: "idle before changing model".into(),
                actual: "active or resume preparation in progress".into(),
            });
        }
        if self.queue.auto_advance
            || self.queue.preparation.is_some()
            || self.model.reusable_worker.is_some()
        {
            return Err(CoreError::InvalidState {
                entity: "queue",
                expected: "paused before changing model".into(),
                actual: "auto advance is active".into(),
            });
        }
        if self.model.cached.is_empty() {
            return Err(CoreError::InvalidState {
                entity: "model catalog",
                expected: "models.list before model.select".into(),
                actual: "catalog has not been loaded".into(),
            });
        }
        if !self.model.cached.iter().any(|candidate| {
            candidate.repo_id == model.repo_id
                && candidate.revision == model.revision
                && Some(&candidate.file_name) == model.file_name.as_ref()
        }) {
            return Err(CoreError::WorkerUnavailable(format!(
                "selected model revision is not cached: {}@{}",
                model.repo_id, model.revision
            )));
        }
        let selected = SelectedModel {
            repo_id: model.repo_id.clone(),
            revision: model.revision.clone(),
            file_name: model.file_name.clone(),
        };
        self.store.set_selected_model(selected.clone()).await?;
        self.model.selected = Some(selected);
        self.model.state = Some(api::ModelState {
            status: api::ModelStatus::Ready,
            selected: Some(model),
            error: None,
        });
        self.emit_model();
        Ok(self.model_state())
    }

    pub(super) fn emit_model(&mut self) {
        let model = self.model_state();
        self.emit(|sequence| api::AppEvent::ModelChanged { sequence, model });
    }

    pub(super) fn release_reusable_worker(&mut self) {
        if let Some(worker) = self.model.reusable_worker.take() {
            self.release_worker(worker);
        }
    }

    pub(super) fn release_worker(&mut self, worker: AsrEngine) {
        self.model.cleanups = self.model.cleanups.saturating_add(1);
        let sender = self.sender.clone();
        tokio::spawn(async move {
            shutdown_worker(worker).await;
            let _ = sender.send(CoreCommand::WorkerReleased).await;
        });
    }
}

pub(super) async fn query_cached_models() -> Result<Vec<CachedModel>, CoreError> {
    let worker = AsrEngine::launch().await?;
    let listed = worker.list_models().await;
    let shutdown = worker.shutdown().await;
    match listed {
        Ok(result) => {
            shutdown?;
            Ok(result.models)
        }
        Err(error) => {
            let _ = shutdown;
            Err(error)
        }
    }
}
