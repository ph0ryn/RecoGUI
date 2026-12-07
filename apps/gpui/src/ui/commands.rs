use super::*;
use crate::file_dialogs;
use reco_core::application_core::app_error;

#[derive(Clone)]
pub(super) enum QueueAction {
    Toggle,
    Clear,
    Remove(String),
    Move(usize, usize),
}
pub(super) enum Mutation {
    Pause,
    Resume,
    Stop,
}
impl Desktop {
    pub(super) fn record(&mut self, system: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_model() {
            self.dialog(DialogKind::New, w, cx);
            return;
        }
        if self.running() {
            return;
        }
        let input = StartLiveSession {
            title: None,
            language: self.preferences.transcription_language.clone(),
            source: if system {
                LiveSource::SystemAudio
            } else {
                LiveSource::Microphone {
                    device_id: self.preferences.default_input_device_id.clone(),
                }
            },
        };
        self.starting = true;
        self.toast = Some("録音を準備しています…".into());
        let c = self.core.clone();
        self.task(
            async move { c.start_live(input).await },
            cx,
            |s, r, _, _| {
                s.starting = false;
                match r {
                    Ok(d) => {
                        s.selected = vec![d.summary.id.clone()];
                        s.persist_selection();
                        if let Err(e) = s.sessions.merge_detail(d) {
                            s.fatal = Some(e.to_string())
                        }
                        s.toast = Some("録音を開始しました".into())
                    }
                    Err(e) => s.toast = Some(e.to_string()),
                }
            },
        );
        cx.notify();
    }
    pub(super) fn import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_model() {
            self.dialog(DialogKind::New, w, cx);
            return;
        }
        let c = self.core.clone();
        let language = self.preferences.transcription_language.clone();
        self.task(
            async move {
                let paths = file_dialogs::pick_audio_files().await;
                if paths.is_empty() {
                    Ok(None)
                } else {
                    c.enqueue_files(paths, language).await.map(Some)
                }
            },
            cx,
            |s, r, w, cx| match r {
                Ok(Some(q)) => {
                    s.queue_result(Ok(q), cx);
                    w.close_dialog(cx);
                    s.toast = Some("処理キューに追加しました".into())
                }
                Ok(None) => {}
                Err(e) => s.queue_result(Err(e), cx),
            },
        );
    }
    fn queue_result(&mut self, r: Result<QueueSnapshot, CoreError>, cx: &mut Context<Self>) {
        match r {
            Ok(q) => {
                if let Err(e) = self.queue.apply(q) {
                    self.fatal = Some(e.to_string())
                }
            }
            Err(e) => {
                self.toast = Some(e.to_string());
                let c = self.core.clone();
                self.task(
                    async move { c.queue_snapshot().await },
                    cx,
                    |s, r, _, _| match r {
                        Ok(q) => {
                            if let Err(e) = s.queue.apply(q) {
                                s.fatal = Some(e.to_string())
                            }
                        }
                        Err(e) => s.toast = Some(e.to_string()),
                    },
                )
            }
        }
    }
    pub(super) fn queue_action(&mut self, action: QueueAction, cx: &mut Context<Self>) {
        let c = self.core.clone();
        let expected_revision = self.queue.revision().to_owned();
        let auto = self.queue.auto_advance_enabled();
        let language = self.preferences.transcription_language.clone();
        let mut item_ids = self
            .queue
            .items()
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>();
        self.task(
            async move {
                match action {
                    QueueAction::Clear => c.clear_queue(QueueRevision { expected_revision }).await,
                    QueueAction::Toggle if auto => c.pause_queue().await,
                    QueueAction::Toggle => {
                        c.start_queue(QueueStart {
                            expected_revision,
                            language,
                        })
                        .await
                    }
                    QueueAction::Remove(item_id) => {
                        c.remove_queue_item(QueueRemove {
                            item_id,
                            expected_revision,
                        })
                        .await
                    }
                    QueueAction::Move(from, to) => {
                        item_ids.swap(from, to);
                        c.reorder_queue(QueueReorder {
                            item_ids,
                            expected_revision,
                        })
                        .await
                    }
                }
            },
            cx,
            |s, r, _, cx| s.queue_result(r, cx),
        );
    }
    pub(super) fn mutate(&self, op: Mutation, cx: &mut Context<Self>) {
        let Some(e) = self.single() else { return };
        let file = matches!(e.summary.input_kind, InputKind::File);
        let m = SessionMutation {
            session_id: e.summary.id.clone(),
            expected_row_version: e.summary.row_version.clone(),
        };
        let c = self.core.clone();
        self.task(
            async move {
                match op {
                    Mutation::Pause => {
                        if file {
                            c.pause_queue().await?;
                        }
                        c.pause_session(m).await
                    }
                    Mutation::Resume => c.resume_session(m).await,
                    Mutation::Stop => c.stop_session(m).await,
                }
            },
            cx,
            |s, r, _, _| {
                if let Err(e) = r {
                    s.toast = Some(e.to_string())
                }
            },
        );
    }
    pub(super) fn settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reload(cx);
        self.dialog(DialogKind::Settings, w, cx)
    }
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        let c = self.core.clone();
        self.task(
            async move { c.model_list().await },
            cx,
            |s, r, _, _| match r {
                Ok(list) => {
                    s.models = list.models;
                    s.model = Some(list.state);
                    s.check_language()
                }
                Err(e) => s.toast = Some(e.to_string()),
            },
        );
        let h = self.runtime.handle().clone();
        self.task(
            async move { crate::core_bridge::list_input_devices(&h).await },
            cx,
            |s, r, _, _| match r {
                Ok(devices) => s.devices = devices,
                Err(e) => s.toast = Some(e.message),
            },
        );
    }
    pub(super) fn languages(&self) -> Option<&[String]> {
        let selected = self.model.as_ref()?.selected.as_ref()?;
        self.models
            .iter()
            .find(|m| {
                m.reference.repo_id == selected.repo_id
                    && m.reference.revision == selected.revision
                    && m.reference.file_name == selected.file_name
            })
            .map(|m| m.supported_languages.as_slice())
    }
    pub(super) fn check_language(&mut self) {
        if self
            .preferences
            .transcription_language
            .as_ref()
            .is_some_and(|lang| self.languages().is_some_and(|langs| !langs.contains(lang)))
        {
            self.preferences.transcription_language = None;
            self.save()
        }
    }
    pub(super) fn export_save(
        &mut self,
        session_ids: Vec<String>,
        format: ExportFormat,
        cx: &mut Context<Self>,
    ) {
        if self.export_busy() {
            return;
        }
        self.exports.start(session_ids.clone(), format);
        let c = self.core.clone();
        self.task(
            async move {
                let Some(path) =
                    file_dialogs::pick_export_destination(format, session_ids.len()).await
                else {
                    return Ok(ExportStartResult {
                        canceled: true,
                        operation_id: None,
                    });
                };
                c.export_start(
                    ExportStart {
                        session_ids,
                        format,
                    },
                    path,
                )
                .await
            },
            cx,
            |s, r, _, _| match r {
                Ok(res) => s.exports.apply_start_result(res),
                Err(e) => {
                    s.exports.dismiss();
                    s.toast = Some(e.to_string())
                }
            },
        );
    }
    pub(super) fn export_busy(&self) -> bool {
        self.exports
            .operation()
            .is_some_and(|op| matches!(op.state, ExportState::Running | ExportState::Canceling))
    }
    pub(super) fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast = Some("クリップボードにコピーしました".into());
        cx.notify()
    }
    pub(super) fn request_close(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        let c = self.core.clone();
        self.task(
            async move { c.request_close().await },
            cx,
            |s, r, _, cx| match r {
                Ok(true) => s.shutdown(cx),
                // The core already emitted CloseConfirmationRequired. A response arriving
                // after the user cancels must not reopen the confirmation.
                Ok(false) => {}
                Err(e) => s.report_failure(e, cx),
            },
        );
    }
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        let c = self.core.clone();
        self.task(
            async move { c.shutdown().await },
            cx,
            |s, r, w, cx| match r {
                Ok(()) => {
                    w.remove_window();
                    cx.quit()
                }
                Err(e) => s.report_failure(e, cx),
            },
        );
    }
    fn report_failure(&self, e: CoreError, cx: &mut Context<Self>) {
        let c = self.core.clone();
        self.task(
            async move { c.report_close_failure(app_error(&e)).await },
            cx,
            |s, r, w, cx| {
                if let Err(e) = r {
                    s.close_dialog(Some(e.to_string()), w, cx)
                }
            },
        );
    }
}
use super::dialogs::DialogKind;
