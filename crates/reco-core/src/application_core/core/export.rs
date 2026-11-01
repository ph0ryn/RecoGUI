use super::*;

impl CoreActor {
    pub(super) async fn start_export(
        &mut self,
        input: api::ExportStart,
        destination: PathBuf,
    ) -> Result<api::ExportStartResult, CoreError> {
        if input.session_ids.is_empty() {
            return Err(CoreError::InvalidArgument(
                "export requires at least one session".into(),
            ));
        }
        let operation_id = Uuid::new_v4().to_string();
        let cancellation = CancellationToken::new();
        self.exports
            .insert(operation_id.clone(), cancellation.clone());
        self.emit(|sequence| api::AppEvent::ExportProgress {
            sequence,
            progress: api::ExportProgress {
                operation_id: operation_id.clone(),
                phase: api::ExportPhase::Rendering,
                completed_items: 0,
                total_items: u32::try_from(input.session_ids.len()).unwrap_or(u32::MAX),
                current_session_id: input.session_ids.first().cloned(),
            },
        });
        let store = self.store.clone();
        let sender = self.pipeline_sender();
        let result_operation_id = operation_id.clone();
        tokio::spawn(async move {
            let selected_session_ids = input.session_ids.clone();
            let total_items = u32::try_from(selected_session_ids.len()).unwrap_or(u32::MAX);
            let result = async {
                let mut sessions = Vec::with_capacity(input.session_ids.len());
                for (index, session_id) in input.session_ids.iter().enumerate() {
                    if cancellation.is_cancelled() {
                        return Err(ExportError::Cancelled);
                    }
                    sessions.push(
                        load_export_session(&store, session_id)
                            .await
                            .map_err(|error| ExportError::Io(std::io::Error::other(error)))?,
                    );
                    let _ = sender
                        .send(CoreCommand::ExportProgress {
                            operation_id: result_operation_id.clone(),
                            phase: api::ExportPhase::Rendering,
                            completed_items: u32::try_from(index + 1).unwrap_or(u32::MAX),
                            total_items,
                            current_session_id: input.session_ids.get(index + 1).cloned(),
                        })
                        .await;
                }
                let progress_sender = sender.clone();
                let progress_operation_id = result_operation_id.clone();
                let exported = tokio::task::spawn_blocking(move || {
                    export_sessions_with_progress(
                        &sessions,
                        input.format,
                        destination,
                        Some(&cancellation),
                        |stage| {
                            let phase = match stage {
                                ExportStage::Writing => api::ExportPhase::Writing,
                                ExportStage::Publishing => api::ExportPhase::Publishing,
                            };
                            let _ = progress_sender.blocking_send(CoreCommand::ExportProgress {
                                operation_id: progress_operation_id.clone(),
                                phase,
                                completed_items: total_items,
                                total_items,
                                current_session_id: None,
                            });
                        },
                    )
                })
                .await
                .map_err(|error| ExportError::Io(std::io::Error::other(error)))??;
                Ok(exported.exported_session_ids)
            }
            .await
            .map_err(|error| ExportTaskFailure {
                session_ids: selected_session_ids,
                error,
            });
            let _ = sender
                .send(CoreCommand::ExportFinished {
                    operation_id: result_operation_id,
                    result,
                })
                .await;
        });
        Ok(api::ExportStartResult {
            canceled: false,
            operation_id: Some(operation_id),
        })
    }

    pub(super) fn cancel_export(&mut self, operation_id: &str) -> Result<(), CoreError> {
        let cancellation = self
            .exports
            .get(operation_id)
            .ok_or_else(|| CoreError::NotFound {
                entity: "export",
                id: operation_id.into(),
            })?;
        cancellation.cancel();
        Ok(())
    }

    pub(super) fn report_export_progress(
        &mut self,
        operation_id: String,
        phase: api::ExportPhase,
        completed_items: u32,
        total_items: u32,
        current_session_id: Option<String>,
    ) {
        if !self.exports.contains_key(&operation_id) {
            return;
        }
        self.emit(|sequence| api::AppEvent::ExportProgress {
            sequence,
            progress: api::ExportProgress {
                operation_id,
                phase,
                completed_items,
                total_items,
                current_session_id,
            },
        });
    }

    pub(super) fn finish_export(
        &mut self,
        operation_id: String,
        result: Result<Vec<String>, ExportTaskFailure>,
    ) {
        self.exports.remove(&operation_id);
        let completion = match result {
            Ok(exported_session_ids) => api::ExportCompletion {
                operation_id: operation_id.clone(),
                canceled: false,
                exported_session_ids,
                failures: Vec::new(),
            },
            Err(ExportTaskFailure {
                error: ExportError::Cancelled,
                ..
            }) => api::ExportCompletion {
                operation_id: operation_id.clone(),
                canceled: true,
                exported_session_ids: Vec::new(),
                failures: Vec::new(),
            },
            Err(failure) => api::ExportCompletion {
                operation_id: operation_id.clone(),
                canceled: false,
                exported_session_ids: Vec::new(),
                failures: failure
                    .session_ids
                    .into_iter()
                    .map(|session_id| api::ExportFailure {
                        session_id,
                        error: api::AppError {
                            code: api::AppErrorCode::Internal,
                            message: failure.error.to_string(),
                            recoverable: true,
                        },
                    })
                    .collect(),
            },
        };
        self.emit(|sequence| api::AppEvent::ExportFinished {
            sequence,
            result: completion,
        });
        self.complete_shutdown_if_idle();
    }
}

pub(super) async fn render_history(
    store: Store,
    input: api::HistoryRender,
) -> Result<String, CoreError> {
    if input.session_ids.is_empty() {
        return Err(CoreError::InvalidArgument(
            "clipboard rendering requires at least one session".into(),
        ));
    }
    let mut sessions = Vec::with_capacity(input.session_ids.len());
    for session_id in &input.session_ids {
        sessions.push(load_export_session(&store, session_id).await?);
    }
    tokio::task::spawn_blocking(move || render_sessions_for_clipboard(&sessions, input.format))
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))
}

pub(super) async fn load_export_session(
    store: &Store,
    session_id: &str,
) -> Result<ExportSession, CoreError> {
    let mut offset = 0;
    let mut segments = Vec::new();
    let mut title = None;
    let mut sample_rate = None;
    let mut row_version = None;
    loop {
        let snapshot = store
            .session_snapshot(session_id, offset, SEGMENT_PAGE_LIMIT)
            .await?;
        if let Some(expected) = row_version {
            if snapshot.row_version != expected {
                return Err(CoreError::StaleVersion {
                    entity: "export snapshot",
                    expected,
                    actual: snapshot.row_version,
                });
            }
        } else {
            row_version = Some(snapshot.row_version);
        }
        title.get_or_insert(snapshot.title.clone());
        sample_rate.get_or_insert(snapshot.sample_rate);
        segments.extend(snapshot.segments.into_iter().map(|segment| ExportSegment {
            segment_index: segment.index,
            start_sample: segment.start_sample,
            end_sample: segment.end_sample,
            text: segment.text,
            language: Some(segment.language),
            split_reason: Some(segment.split_reason.as_str().into()),
            raw_text: segment.raw_text,
            diagnostics: Some(segment.diagnostics),
        }));
        let Some(next) = snapshot.next_segment_offset else {
            break;
        };
        offset = next;
    }
    Ok(ExportSession {
        session_id: session_id.into(),
        title: title.unwrap_or_else(|| session_id.into()),
        sample_rate: sample_rate.unwrap_or(16_000),
        segments,
    })
}
