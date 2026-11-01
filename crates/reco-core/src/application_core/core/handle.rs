use super::*;

#[derive(Clone, Debug)]
pub struct ApplicationCoreConfig {
    pub database_path: PathBuf,
    pub vad_asset: PathBuf,
}

#[derive(Clone)]
pub struct ApplicationCore {
    pub(super) sender: mpsc::Sender<CoreCommand>,
    pub(super) audio: Arc<AudioCaptureManager>,
}

impl ApplicationCore {
    pub async fn start(
        config: ApplicationCoreConfig,
        events: Arc<dyn EventSink>,
    ) -> Result<Self, CoreError> {
        let (runtime_guard, recover) = RuntimeGuard::acquire(config.database_path.clone()).await?;
        let store = Store::open(&config.database_path)?;
        if recover {
            store.recover_startup().await?;
            runtime_guard.share()?;
        }
        let selected_model = store.selected_model().await?;
        let (sender, receiver) = mpsc::channel(CORE_CHANNEL_CAPACITY);
        let (pipeline_events, mut pipeline_receiver) = mpsc::channel(PIPELINE_EVENT_CAPACITY);
        let forward = sender.clone();
        tokio::spawn(async move {
            while let Some(event) = pipeline_receiver.recv().await {
                if forward
                    .send(CoreCommand::Pipeline(Box::new(event)))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let audio = Arc::new(AudioCaptureManager::default());
        let actor = CoreActor {
            store,
            runtime_guard: Some(runtime_guard),
            vad_asset: config.vad_asset,
            audio: audio.clone(),
            events,
            sender: sender.clone(),
            pipeline_events,
            sequence: 0,
            active: None,
            resume_preparation: None,
            auto_advance: false,
            queue_language: None,
            queue_preparation: None,
            selected_model,
            model_state: None,
            cached_models: Vec::new(),
            model_list_reply: None,
            exports: HashMap::new(),
            reusable_worker: None,
            worker_cleanups: 0,
            shutdown: None,
        };
        tokio::spawn(actor.run(receiver));
        Ok(Self { sender, audio })
    }

    pub async fn app_snapshot(&self) -> Result<api::AppSnapshot, CoreError> {
        self.request(|reply| CoreCommand::Snapshot { reply }).await
    }

    pub async fn model_list(&self) -> Result<api::ModelList, CoreError> {
        self.request(|reply| CoreCommand::ModelList { reply }).await
    }

    pub async fn model_select(
        &self,
        model: api::ModelReference,
    ) -> Result<api::ModelState, CoreError> {
        self.request(|reply| CoreCommand::ModelSelect { model, reply })
            .await
    }

    pub async fn start_live(
        &self,
        input: api::StartLiveSession,
    ) -> Result<api::SessionDetail, CoreError> {
        let source = match &input.source {
            api::LiveSource::Microphone { device_id } => CaptureSource::Microphone {
                device_id: device_id.clone(),
            },
            api::LiveSource::SystemAudio => CaptureSource::SystemAudio,
        };
        let preflight_audio = self.audio.clone();
        let preflight_source = source.clone();
        let source =
            tokio::task::spawn_blocking(move || preflight_audio.resolve_source(&preflight_source))
                .await
                .map_err(|error| CoreError::BlockingTask(error.to_string()))?
                .map_err(|error| CoreError::AudioNormalize(error.to_string()))?;
        let token = self
            .audio
            .reserve_start()
            .map_err(|error| CoreError::AudioNormalize(error.to_string()))?;
        let cancellation_token = token.clone();
        let result = self
            .request(|reply| CoreCommand::StartLive {
                input,
                source,
                token,
                reply,
            })
            .await;
        if result.is_err() {
            self.audio.cancel_reserved(&cancellation_token);
        }
        result
    }

    pub async fn pause_session(
        &self,
        input: api::SessionMutation,
    ) -> Result<api::SessionDetail, CoreError> {
        self.request(|reply| CoreCommand::FinishSession {
            input,
            end: PipelineEnd::Pause,
            reply,
        })
        .await
    }

    pub async fn stop_session(
        &self,
        input: api::SessionMutation,
    ) -> Result<api::SessionDetail, CoreError> {
        self.request(|reply| CoreCommand::FinishSession {
            input,
            end: PipelineEnd::UserStop,
            reply,
        })
        .await
    }

    pub async fn resume_session(
        &self,
        input: api::SessionMutation,
    ) -> Result<api::SessionDetail, CoreError> {
        self.request(|reply| CoreCommand::ResumeSession { input, reply })
            .await
    }

    pub async fn enqueue_files(
        &self,
        paths: Vec<PathBuf>,
        language: Option<String>,
    ) -> Result<api::QueueSnapshot, CoreError> {
        let items = tokio::task::spawn_blocking(move || prepare_queue_items(paths))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))??;
        self.request(|reply| CoreCommand::EnqueueFiles {
            items,
            language,
            reply,
        })
        .await
    }

    pub async fn start_file(
        &self,
        path: PathBuf,
        language: Option<String>,
    ) -> Result<String, CoreError> {
        let path = tokio::task::spawn_blocking(move || std::fs::canonicalize(path))
            .await
            .map_err(|error| CoreError::BlockingTask(error.to_string()))??;
        let fingerprint = fingerprint_file_async(path.clone()).await?;
        self.request(|reply| CoreCommand::StartFile {
            path,
            fingerprint,
            language,
            reply,
        })
        .await
    }

    pub async fn queue_snapshot(&self) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::QueueSnapshot { reply })
            .await
    }

    pub async fn reorder_queue(
        &self,
        input: api::QueueReorder,
    ) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::ReorderQueue { input, reply })
            .await
    }

    pub async fn remove_queue_item(
        &self,
        input: api::QueueRemove,
    ) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::RemoveQueueItem { input, reply })
            .await
    }

    pub async fn clear_queue(
        &self,
        input: api::QueueRevision,
    ) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::ClearQueue { input, reply })
            .await
    }

    pub async fn start_queue(
        &self,
        input: api::QueueStart,
    ) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::StartQueue { input, reply })
            .await
    }

    pub async fn pause_queue(&self) -> Result<api::QueueSnapshot, CoreError> {
        self.request(|reply| CoreCommand::PauseQueue { reply })
            .await
    }

    pub async fn history(&self, input: api::HistoryQuery) -> Result<api::HistoryPage, CoreError> {
        self.request(|reply| CoreCommand::History { input, reply })
            .await
    }

    pub async fn history_get(
        &self,
        input: api::HistoryDetailQuery,
    ) -> Result<api::SessionDetail, CoreError> {
        self.request(|reply| CoreCommand::HistoryGet { input, reply })
            .await
    }

    pub async fn history_rename(
        &self,
        input: api::HistoryRename,
    ) -> Result<api::SessionSummary, CoreError> {
        self.request(|reply| CoreCommand::HistoryRename { input, reply })
            .await
    }

    pub async fn history_delete(&self, input: api::HistoryDelete) -> Result<(), CoreError> {
        self.request(|reply| CoreCommand::HistoryDelete { input, reply })
            .await
    }

    pub async fn history_render(&self, input: api::HistoryRender) -> Result<String, CoreError> {
        self.request(|reply| CoreCommand::HistoryRender { input, reply })
            .await
    }

    pub async fn export_start(
        &self,
        input: api::ExportStart,
        destination: PathBuf,
    ) -> Result<api::ExportStartResult, CoreError> {
        self.request(|reply| CoreCommand::ExportStart {
            input,
            destination,
            reply,
        })
        .await
    }

    pub async fn export_cancel(&self, operation_id: String) -> Result<(), CoreError> {
        self.request(|reply| CoreCommand::ExportCancel {
            operation_id,
            reply,
        })
        .await
    }

    pub async fn request_close(&self) -> Result<bool, CoreError> {
        self.request(|reply| CoreCommand::RequestClose { reply })
            .await
    }

    /// Drain current work for system sleep without ending this runtime's ownership.
    pub async fn suspend(&self) -> Result<(), CoreError> {
        self.request(|reply| CoreCommand::Shutdown {
            reason: LifecycleStopReason::SystemSleep,
            reply,
        })
        .await
    }

    /// Drain current work and release process-level recovery protection before exit.
    pub async fn shutdown(&self) -> Result<(), CoreError> {
        self.request(|reply| CoreCommand::Shutdown {
            reason: LifecycleStopReason::AppQuit,
            reply,
        })
        .await
    }

    pub async fn report_close_failure(&self, error: api::AppError) -> Result<(), CoreError> {
        self.request(|reply| CoreCommand::ReportCloseFailure { error, reply })
            .await
    }

    async fn request<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<T, CoreError>>) -> CoreCommand,
    ) -> Result<T, CoreError> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(build(reply))
            .await
            .map_err(|_| CoreError::StoreClosed)?;
        response.await.map_err(|_| CoreError::StoreClosed)?
    }
}
