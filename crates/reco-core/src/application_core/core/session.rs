use super::*;

impl CoreActor {
    pub(super) async fn start_live(
        &mut self,
        input: api::StartLiveSession,
        source: CaptureSource,
        token: crate::audio_capture::CaptureStartToken,
        reply: Reply<api::SessionDetail>,
    ) {
        let Some(model) = self.model.selected.clone() else {
            respond(
                reply,
                Err(CoreError::WorkerUnavailable("no model is selected".into())),
            );
            return;
        };
        if self.model_state().status != api::ModelStatus::Ready {
            respond(
                reply,
                Err(CoreError::WorkerUnavailable(
                    "the selected model revision has not been verified as available".into(),
                )),
            );
            return;
        }
        if self.active.is_some() || self.resume_preparation.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "idle".into(),
                    actual: "active or resume preparation in progress".into(),
                }),
            );
            return;
        }
        if self.queue.auto_advance || self.queue.preparation.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "queue",
                    expected: "paused before starting live capture".into(),
                    actual: "auto advance is active".into(),
                }),
            );
            return;
        }
        let pipeline_config = match pipeline_config_for_model(model.file_name.clone()) {
            Ok(config) => config,
            Err(error) => {
                respond(reply, Err(error));
                return;
            }
        };
        let source_kind = match source {
            CaptureSource::Microphone { .. } => SourceKind::Microphone,
            CaptureSource::SystemAudio => SourceKind::SystemAudio,
        };
        let device_id = match &source {
            CaptureSource::Microphone { device_id } => device_id.clone(),
            CaptureSource::SystemAudio => None,
        };
        let session_id = Uuid::new_v4().to_string();
        let title = input.title.unwrap_or_else(|| match source_kind {
            SourceKind::Microphone => "Microphone recording".into(),
            SourceKind::SystemAudio => "Desktop audio recording".into(),
            SourceKind::File => unreachable!(),
        });
        let receipt = self
            .store
            .create_session(NewSession {
                session_id: session_id.clone(),
                source_kind,
                source_display_name: match source_kind {
                    SourceKind::Microphone => device_id
                        .clone()
                        .unwrap_or_else(|| "Default microphone".into()),
                    SourceKind::SystemAudio => "Desktop audio".into(),
                    SourceKind::File => unreachable!(),
                },
                source_fingerprint: None,
                source_path: None,
                source_device_id: device_id,
                model: model.repo_id.clone(),
                model_revision: Some(model.revision.clone()),
                language: input.language.clone(),
                title,
                config: pipeline_config.persisted,
            })
            .await;
        let receipt = match receipt {
            Ok(receipt) => receipt,
            Err(error) => {
                respond(reply, Err(error));
                return;
            }
        };
        let run_id = Uuid::new_v4().to_string();
        let pipeline = self.spawn(PipelineSpec {
            session_id: session_id.clone(),
            run_id: run_id.clone(),
            model_repo_id: model.repo_id,
            model_revision: model.revision,
            model_file_name: pipeline_config
                .model_file_name
                .expect("GGUF selection was validated"),
            language: input.language,
            next_segment_index: 0,
            resume_sample: 0,
            source: PipelineSource::Live { source, token },
            loaded_worker: None,
            vad_asset: self.vad_asset.clone(),
            vad_config: pipeline_config.vad,
            transcription_config: pipeline_config.transcription,
        });
        self.active = Some(ActiveSession {
            session_id,
            run_id,
            row_version: receipt.row_version,
            pipeline,
            resume_sample: 0,
            preparing: true,
            pending_end: None,
            start_reply: Some(reply),
            finish_reply: None,
        });
    }

    pub(super) async fn finish_session(
        &mut self,
        input: api::SessionMutation,
        end: PipelineEnd,
        reply: Reply<api::SessionDetail>,
    ) {
        let expected = match contract::parse_decimal(&input.expected_row_version, "rowVersion") {
            Ok(expected) => expected,
            Err(error) => {
                respond(reply, Err(error));
                return;
            }
        };
        if self.active.is_none() && end == PipelineEnd::UserStop {
            let result = async {
                self.store.stop_paused(&input.session_id, expected).await?;
                let detail = contract::detail(
                    self.store
                        .session_snapshot(&input.session_id, 0, SEGMENT_PAGE_LIMIT)
                        .await?,
                );
                self.emit(|sequence| api::AppEvent::SessionUpserted {
                    sequence,
                    session: detail.summary.clone(),
                });
                Ok(detail)
            }
            .await;
            respond(reply, result);
            return;
        }
        let Some(active) = self.active.as_mut() else {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "active".into(),
                    actual: "idle".into(),
                }),
            );
            return;
        };
        if active.session_id != input.session_id || active.row_version != expected {
            respond(
                reply,
                Err(CoreError::StaleVersion {
                    entity: "session",
                    expected,
                    actual: active.row_version,
                }),
            );
            return;
        }
        if active.pending_end.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "running without a pending transition".into(),
                    actual: "transition already pending".into(),
                }),
            );
            return;
        }
        let transition = match (end, active.preparing) {
            (PipelineEnd::UserStop | PipelineEnd::Lifecycle(_), true) => {
                self.store
                    .begin_stop_preparing(&active.session_id, active.row_version)
                    .await
            }
            (PipelineEnd::Pause, _) => {
                self.store
                    .begin_pause(&active.session_id, active.row_version)
                    .await
            }
            (PipelineEnd::UserStop | PipelineEnd::Lifecycle(_), false) => {
                self.store
                    .begin_stop(&active.session_id, active.row_version)
                    .await
            }
            (PipelineEnd::Natural, _) => Err(CoreError::InvalidArgument(
                "natural completion cannot be requested".into(),
            )),
        };
        match transition {
            Ok(receipt) => {
                active.row_version = receipt.row_version;
                active.pipeline.finish(end);
                active.pending_end = Some(end);
                if let Some(start_reply) = active.start_reply.take() {
                    respond(
                        start_reply,
                        Err(CoreError::InvalidState {
                            entity: "session",
                            expected: "started".into(),
                            actual: "interrupted during preparation".into(),
                        }),
                    );
                }
                active.finish_reply = Some(reply);
                self.emit_active_upsert().await;
            }
            Err(error) => respond(reply, Err(error)),
        }
    }

    pub(super) fn start_resume(
        &mut self,
        input: api::SessionMutation,
        reply: Reply<api::SessionDetail>,
    ) {
        if self.active.is_some() || self.resume_preparation.is_some() {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "one idle active slot".into(),
                    actual: "active or resume preparation in progress".into(),
                }),
            );
            return;
        }
        if self.queue.auto_advance
            || self.queue.preparation.is_some()
            || self.model.reusable_worker.is_some()
        {
            respond(
                reply,
                Err(CoreError::InvalidState {
                    entity: "queue",
                    expected: "paused before resuming a session".into(),
                    actual: "auto advance is active".into(),
                }),
            );
            return;
        }
        let expected = match contract::parse_decimal(&input.expected_row_version, "rowVersion") {
            Ok(value) => value,
            Err(error) => {
                respond(reply, Err(error));
                return;
            }
        };
        let job_id = Uuid::new_v4().to_string();
        self.resume_preparation = Some(ResumePreparation {
            job_id: job_id.clone(),
            session_id: input.session_id.clone(),
            reply,
        });
        let store = self.store.clone();
        let audio = self.audio.clone();
        let sender = self.sender.clone();
        tokio::spawn(async move {
            let result = prepare_resume(store, audio, input.session_id, expected).await;
            let _ = sender
                .send(CoreCommand::ResumePrepared { job_id, result })
                .await;
        });
    }

    pub(super) async fn finish_resume_preparation(
        &mut self,
        job_id: String,
        result: Result<PreparedResume, CoreError>,
    ) {
        let Some(pending) = self.resume_preparation.take() else {
            cancel_prepared_resume(result, &self.audio);
            return;
        };
        if pending.job_id != job_id {
            self.resume_preparation = Some(pending);
            cancel_prepared_resume(result, &self.audio);
            return;
        }
        if self.shutdown.is_some() {
            cancel_prepared_resume(result, &self.audio);
            respond(
                pending.reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "resume preparation to finish before lifecycle shutdown".into(),
                    actual: "shutdown requested".into(),
                }),
            );
            self.complete_shutdown_if_idle();
            return;
        }
        let prepared = match result {
            Ok(prepared) => prepared,
            Err(error) => {
                respond(pending.reply, Err(error));
                return;
            }
        };
        if self.active.is_some() || pending.session_id != prepared.context.session_id {
            cancel_pipeline_source(&prepared.source, &self.audio);
            respond(
                pending.reply,
                Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "reserved resume slot".into(),
                    actual: "active slot changed during preparation".into(),
                }),
            );
            return;
        }
        let context = prepared.context;
        let receipt = if context.state == SessionState::Paused {
            self.store
                .resume_paused(&context.session_id, context.row_version)
                .await
        } else {
            self.store
                .retry_failed_file(&context.session_id, context.row_version)
                .await
        };
        let receipt = match receipt {
            Ok(receipt) => receipt,
            Err(error) => {
                cancel_pipeline_source(&prepared.source, &self.audio);
                respond(pending.reply, Err(error));
                return;
            }
        };
        let language = (context.language != "Auto").then_some(context.language.clone());
        let run_id = Uuid::new_v4().to_string();
        let pipeline = self.spawn(PipelineSpec {
            session_id: context.session_id.clone(),
            run_id: run_id.clone(),
            model_repo_id: context.model,
            model_revision: prepared.model_revision,
            model_file_name: prepared
                .config
                .model_file_name
                .clone()
                .expect("GGUF session was validated"),
            language,
            next_segment_index: context.next_segment_index,
            resume_sample: context.resume_sample,
            source: prepared.source,
            loaded_worker: None,
            vad_asset: self.vad_asset.clone(),
            vad_config: prepared.config.vad,
            transcription_config: prepared.config.transcription,
        });
        self.active = Some(ActiveSession {
            session_id: context.session_id,
            run_id,
            row_version: receipt.row_version,
            pipeline,
            resume_sample: context.resume_sample,
            preparing: true,
            pending_end: None,
            start_reply: Some(pending.reply),
            finish_reply: None,
        });
    }

    pub(super) async fn start_file(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        language: Option<String>,
    ) -> Result<String, CoreError> {
        if self.active.is_some()
            || self.resume_preparation.is_some()
            || self.queue.auto_advance
            || self.queue.preparation.is_some()
        {
            return Err(CoreError::InvalidState {
                entity: "session",
                expected: "idle".into(),
                actual: "session or queue is active".into(),
            });
        }
        let model = self
            .model
            .selected
            .clone()
            .ok_or_else(|| CoreError::WorkerUnavailable("no model is selected".into()))?;
        if self.model_state().status != api::ModelStatus::Ready {
            return Err(CoreError::WorkerUnavailable(
                "the selected model revision has not been verified as available".into(),
            ));
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| CoreError::InvalidArgument("audio file name is not UTF-8".into()))?
            .to_owned();
        self.begin_file(path, name, fingerprint, model, language, None)
            .await
    }

    pub(super) async fn begin_file(
        &mut self,
        path: PathBuf,
        display_name: String,
        fingerprint: FileFingerprint,
        model: SelectedModel,
        language: Option<String>,
        queue_item_id: Option<String>,
    ) -> Result<String, CoreError> {
        let session_id = Uuid::new_v4().to_string();
        let pipeline_config = pipeline_config_for_model(model.file_name.clone())?;
        let session = NewSession {
            session_id: session_id.clone(),
            source_kind: SourceKind::File,
            source_display_name: display_name.clone(),
            source_fingerprint: Some(fingerprint.value),
            source_path: Some(path.to_string_lossy().into_owned()),
            source_device_id: None,
            model: model.repo_id.clone(),
            model_revision: Some(model.revision.clone()),
            language: language.clone(),
            title: display_name,
            config: pipeline_config.persisted,
        };
        let receipt = match queue_item_id {
            Some(id) => self.store.claim_queue_item(&id, session).await?,
            None => self.store.create_session(session).await?,
        };
        let run_id = Uuid::new_v4().to_string();
        let loaded_worker = self.model.reusable_worker.take();
        let pipeline = self.spawn(PipelineSpec {
            session_id: session_id.clone(),
            run_id: run_id.clone(),
            model_repo_id: model.repo_id,
            model_revision: model.revision,
            model_file_name: pipeline_config
                .model_file_name
                .expect("GGUF selection was validated"),
            language,
            next_segment_index: 0,
            resume_sample: 0,
            source: PipelineSource::File {
                path,
                identity: fingerprint.identity,
            },
            loaded_worker,
            vad_asset: self.vad_asset.clone(),
            vad_config: pipeline_config.vad,
            transcription_config: pipeline_config.transcription,
        });
        self.active = Some(ActiveSession {
            session_id: session_id.clone(),
            run_id,
            row_version: receipt.row_version,
            pipeline,
            resume_sample: 0,
            preparing: true,
            pending_end: None,
            start_reply: None,
            finish_reply: None,
        });
        Ok(session_id)
    }

    pub(super) async fn active_detail(&self) -> Result<api::SessionDetail, CoreError> {
        let active = self
            .active
            .as_ref()
            .ok_or_else(|| CoreError::InvalidState {
                entity: "session",
                expected: "active".into(),
                actual: "idle".into(),
            })?;
        Ok(contract::detail(
            self.store
                .session_snapshot(&active.session_id, 0, SEGMENT_PAGE_LIMIT)
                .await?,
        ))
    }
}

pub(super) async fn prepare_resume(
    store: Store,
    audio: Arc<AudioCaptureManager>,
    session_id: String,
    expected_row_version: u64,
) -> Result<PreparedResume, CoreError> {
    let context = store.resume_context(&session_id).await?;
    if context.row_version != expected_row_version {
        return Err(CoreError::StaleVersion {
            entity: "session",
            expected: expected_row_version,
            actual: context.row_version,
        });
    }
    let model_revision = context.model_revision.clone().ok_or_else(|| {
        CoreError::WorkerUnavailable("saved session has no exact model revision".into())
    })?;
    let config = parse_pipeline_config(&context.config)?;
    if config.model_file_name.is_none() {
        return Err(CoreError::WorkerUnavailable("this session used MLX and cannot be resumed with GGUF; its transcript remains available".into()));
    }
    let source = match context.source_kind {
        SourceKind::File => {
            let path = PathBuf::from(context.source_path.as_ref().ok_or_else(|| {
                CoreError::InvalidArgument("saved file session has no path".into())
            })?);
            let fingerprint = fingerprint_file_async(path.clone()).await?;
            if Some(fingerprint.value.as_str()) != context.source_fingerprint.as_deref() {
                return Err(CoreError::FileChanged);
            }
            PipelineSource::File {
                path,
                identity: fingerprint.identity,
            }
        }
        SourceKind::Microphone => {
            let device_id = context.source_device_id.clone().ok_or_else(|| {
                CoreError::InvalidArgument(
                    "saved microphone session has no exact platform device UID".into(),
                )
            })?;
            prepare_resume_live(
                audio,
                CaptureSource::Microphone {
                    device_id: Some(device_id),
                },
            )
            .await?
        }
        SourceKind::SystemAudio => prepare_resume_live(audio, CaptureSource::SystemAudio).await?,
    };
    Ok(PreparedResume {
        context,
        model_revision,
        source,
        config,
    })
}

pub(super) async fn prepare_resume_live(
    audio: Arc<AudioCaptureManager>,
    source: CaptureSource,
) -> Result<PipelineSource, CoreError> {
    let resolver = audio.clone();
    let checked = source.clone();
    let source = tokio::task::spawn_blocking(move || resolver.resolve_source(&checked))
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
        .map_err(|error| CoreError::AudioNormalize(error.to_string()))?;
    let token = audio
        .reserve_start()
        .map_err(|error| CoreError::AudioNormalize(error.to_string()))?;
    Ok(PipelineSource::Live { source, token })
}

pub(super) fn cancel_prepared_resume(
    result: Result<PreparedResume, CoreError>,
    audio: &AudioCaptureManager,
) {
    if let Ok(prepared) = result {
        cancel_pipeline_source(&prepared.source, audio);
    }
}

pub(super) fn cancel_pipeline_source(source: &PipelineSource, audio: &AudioCaptureManager) {
    if let PipelineSource::Live { token, .. } = source {
        audio.cancel_reserved(token);
    }
}

pub(super) async fn fingerprint_file_async(path: PathBuf) -> Result<FileFingerprint, CoreError> {
    tokio::task::spawn_blocking(move || fingerprint_file(&path))
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
}
