use super::*;
#[derive(Clone)]
pub(super) enum DialogKind {
    New,
    Settings,
    Export(Vec<String>),
    Delete(Vec<SessionVersion>),
    Rename(SessionVersion),
    Close(Option<String>),
    Filters,
}
impl DialogKind {
    fn title(&self) -> SharedString {
        match self {
            Self::New => "新規文字起こし".into(),
            Self::Settings => "設定".into(),
            Self::Export(ids) if ids.len() > 1 => format!("{}件をまとめてExport", ids.len()).into(),
            Self::Export(_) => "文字起こしをExport".into(),
            Self::Delete(_) => "文字起こしを完全に削除しますか？".into(),
            Self::Rename(_) => "タイトルを変更".into(),
            Self::Close(None) => "処理を停止して終了しますか？".into(),
            Self::Close(Some(_)) => "正常に停止できませんでした".into(),
            Self::Filters => "履歴の表示条件".into(),
        }
    }
}
struct DialogBody {
    desktop: Entity<Desktop>,
    kind: DialogKind,
    _observer: Subscription,
}
impl Render for DialogBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.desktop
            .update(cx, |s, cx| s.dialog_body(&self.kind, cx))
    }
}
impl Desktop {
    pub(super) fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        Button::new(id)
            .label(label)
            .disabled(!enabled)
            .on_click(cx.listener(move |s, _, w, cx| {
                act(s, w, cx);
                cx.notify()
            }))
    }
    pub(super) fn dialog(&self, kind: DialogKind, w: &mut Window, cx: &mut Context<Self>) {
        w.close_all_dialogs(cx);
        let title = kind.title();
        let guard = matches!(kind, DialogKind::Close(_));
        let desktop = cx.entity();
        let body = cx.new(|cx| {
            let observer = cx.observe(&desktop, |_, _, cx| cx.notify());
            DialogBody {
                desktop,
                kind,
                _observer: observer,
            }
        });
        w.open_dialog(cx, move |d, _, _| {
            d.title(title.clone())
                .width(px(520.))
                .keyboard(!guard)
                .close_button(!guard)
                .overlay_closable(!guard)
                .child(body.clone())
        });
    }
    pub(super) fn close_dialog(
        &mut self,
        error: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closing = true;
        self.dialog(DialogKind::Close(error), w, cx)
    }
    pub(super) fn delete_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        let v = self
            .selected
            .iter()
            .filter_map(|id| self.sessions.get(id))
            .filter(|e| can_delete(e.summary.status))
            .map(|e| SessionVersion {
                session_id: e.summary.id.clone(),
                expected_row_version: e.summary.row_version.clone(),
            })
            .collect::<Vec<_>>();
        if !v.is_empty() && v.len() == self.selected.len() {
            self.dialog(DialogKind::Delete(v), w, cx)
        }
    }
    pub(super) fn export_dialog(&self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.dialog(DialogKind::Export(self.selected.clone()), w, cx)
        }
    }
    fn dialog_body(&self, kind: &DialogKind, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut body = div()
            .id("dialog-body")
            .v_flex()
            .gap_2()
            .max_h(px(430.))
            .overflow_y_scroll();
        match kind {
            DialogKind::New => {
                if !self.ready_model() {
                    body = body
                        .child("文字起こしを始めるには、設定で利用可能な音声認識モデルを選んでください。")
                        .child(self.button("open-settings", "設定を開く", true, cx, Self::settings));
                } else {
                    body = body
                        .child(self.button(
                            "microphone",
                            "マイクで録音",
                            !self.running(),
                            cx,
                            |s, w, cx| {
                                w.close_dialog(cx);
                                s.record(false, w, cx)
                            },
                        ))
                        .child(self.button(
                            "system-audio",
                            "デスクトップ音声を録音",
                            !self.running(),
                            cx,
                            |s, w, cx| {
                                w.close_dialog(cx);
                                s.record(true, w, cx)
                            },
                        ))
                        .child(self.button(
                            "audio-files",
                            "音声ファイルを選択（複数可）",
                            true,
                            cx,
                            Self::import,
                        ))
                        .child(
                            "ライブ入力の元音声は保存しません。文字起こしはこのMacに保存します。",
                        );
                }
            }
            DialogKind::Close(error) => {
                let explanation = match error {
                    Some(e) => format!("{e}\n強制終了すると、未処理の音声や保存中のExportは失われます。"),
                    None => "進行中の録音・文字起こし・Exportを停止します。保存済みの文字起こしは履歴に残ります。".into(),
                };
                body = body.child(explanation).child(self.button(
                    "close-cancel",
                    "アプリに戻る",
                    true,
                    cx,
                    |s, w, cx| {
                        s.closing = false;
                        w.close_dialog(cx);
                    },
                ));
                if error.is_some() {
                    body = body.child(self.button(
                        "force-quit",
                        "強制終了",
                        true,
                        cx,
                        |_, w, cx| {
                            w.remove_window();
                            cx.quit()
                        },
                    ))
                } else {
                    body = body.child(self.button(
                        "shutdown",
                        "停止して終了",
                        true,
                        cx,
                        |s, w, cx| {
                            w.close_dialog(cx);
                            s.shutdown(cx)
                        },
                    ))
                }
            }
            DialogKind::Delete(versions) => {
                let versions = versions.clone();
                body = body
                    .child(format!(
                        "{}件の履歴と文字起こしを削除します。復元できません。",
                        versions.len()
                    ))
                    .child(
                        self.button("cancel-delete", "キャンセル", true, cx, |_, w, cx| {
                            w.close_dialog(cx)
                        }),
                    )
                    .child(self.button(
                        "confirm-delete",
                        "完全に削除",
                        true,
                        cx,
                        move |s, w, cx| {
                            let c = s.core.clone();
                            let sessions = versions.clone();
                            w.close_dialog(cx);
                            s.task(
                                async move { c.history_delete(HistoryDelete { sessions }).await },
                                cx,
                                |s, r, _, _| {
                                    s.toast = Some(
                                        r.map(|_| "履歴を削除しました".into())
                                            .unwrap_or_else(|e| e.to_string()),
                                    )
                                },
                            )
                        },
                    ))
            }
            DialogKind::Rename(v) => {
                let v = v.clone();
                body = body
                    .child(Input::new(&self.rename).id("title-input"))
                    .child(self.button(
                        "rename-save",
                        "タイトルを保存",
                        true,
                        cx,
                        move |s, w, cx| {
                            let title = s.rename.read(cx).value().trim().to_string();
                            if title.is_empty() {
                                return;
                            }
                            let q = HistoryRename {
                                title,
                                session_id: v.session_id.clone(),
                                expected_row_version: v.expected_row_version.clone(),
                            };
                            let c = s.core.clone();
                            s.task(
                                async move { c.history_rename(q).await },
                                cx,
                                |s, r, _, _| {
                                    if let Err(e) = r {
                                        s.toast = Some(e.to_string())
                                    }
                                },
                            );
                            w.close_dialog(cx)
                        },
                    ))
            }
            DialogKind::Export(ids) => {
                let save = ids.clone();
                let copy = ids.clone();
                for (i, (fmt, label)) in [
                    (
                        ExportFormat::TimestampedTxt,
                        "テキスト（タイムスタンプ付き）",
                    ),
                    (ExportFormat::Txt, "テキスト"),
                    (ExportFormat::Markdown, "Markdown"),
                    (ExportFormat::Json, "JSON"),
                    (ExportFormat::Srt, "SRT字幕"),
                    (ExportFormat::Vtt, "WebVTT字幕"),
                ]
                .into_iter()
                .enumerate()
                {
                    body = body.child(self.button(
                        ("format", i),
                        choice(label, self.format == fmt),
                        true,
                        cx,
                        move |s, _, _| s.format = fmt,
                    ))
                }
                if ids.len() > 1 {
                    body = body.child(format!(
                        "{}件のファイルとmanifestをZIPにまとめます。",
                        ids.len()
                    ))
                }
                body = body
                    .child(
                        self.button("export-copy", "コピー", true, cx, move |s, w, cx| {
                            let c = s.core.clone();
                            let q = HistoryRender {
                                session_ids: copy.clone(),
                                format: s.format,
                            };
                            s.task(
                                async move { c.history_render(q).await },
                                cx,
                                |s, r, _, cx| match r {
                                    Ok(text) => s.copy(text, cx),
                                    Err(e) => s.toast = Some(e.to_string()),
                                },
                            );
                            w.close_dialog(cx)
                        }),
                    )
                    .child(self.button(
                        "export-save",
                        "保存先を選択…",
                        !self.export_busy(),
                        cx,
                        move |s, w, cx| {
                            w.close_dialog(cx);
                            s.export_save(save.clone(), s.format, cx)
                        },
                    ));
            }
            DialogKind::Settings => {
                let enabled = !self.running();
                body = body.child("マイク入力").child(self.button(
                    "default-device",
                    choice(
                        "システムの既定",
                        self.preferences.default_input_device_id.is_none(),
                    ),
                    enabled,
                    cx,
                    |s, _, _| {
                        s.preferences.default_input_device_id = None;
                        s.save()
                    },
                ));
                for (i, d) in self.devices.iter().enumerate() {
                    let id = d.id.clone();
                    body = body.child(self.button(
                        ("device", i),
                        choice(
                            &d.name,
                            self.preferences.default_input_device_id.as_ref() == Some(&id),
                        ),
                        enabled,
                        cx,
                        move |s, _, _| {
                            s.preferences.default_input_device_id = Some(id.clone());
                            s.save()
                        },
                    ))
                }
                body = body.child(self.model_label()).child(self.button(
                    "reload",
                    "再読み込み",
                    true,
                    cx,
                    |s, _, cx| s.reload(cx),
                ));
                if let Some(error) = self.model.as_ref().and_then(|m| m.error.as_ref()) {
                    body = body.child(error.message.clone())
                }
                if let Some(selected) = self.model.as_ref().and_then(|m| m.selected.as_ref()) {
                    let listed = self.models.iter().any(|m| {
                        m.reference.repo_id == selected.repo_id
                            && m.reference.revision == selected.revision
                            && m.reference.file_name == selected.file_name
                    });
                    if !listed {
                        let missing = format!(
                            "利用不可 · {} · {} · {}",
                            selected.repo_id,
                            selected.file_name.as_deref().unwrap_or(""),
                            selected.revision.chars().take(8).collect::<String>()
                        );
                        body = body.child(self.button(
                            "model-unavailable",
                            choice(&missing, true),
                            false,
                            cx,
                            |_, _, _| {},
                        ));
                    }
                }
                for (i, m) in self.models.iter().enumerate() {
                    let r = m.reference.clone();
                    let selected = self
                        .model
                        .as_ref()
                        .and_then(|m| m.selected.as_ref())
                        .is_some_and(|v| {
                            v.repo_id == r.repo_id
                                && v.revision == r.revision
                                && v.file_name == r.file_name
                        });
                    let name = format!(
                        "{} · {} · {}",
                        r.repo_id,
                        r.file_name.as_deref().unwrap_or(""),
                        r.revision.chars().take(8).collect::<String>()
                    );
                    body =
                        body.child(self.button(
                            ("model", i),
                            choice(&name, selected),
                            enabled,
                            cx,
                            move |s, _, cx| {
                                let c = s.core.clone();
                                let r = r.clone();
                                s.task(async move { c.model_select(r).await }, cx, |s, v, _, _| {
                                    match v {
                                        Ok(m) => {
                                            s.model = Some(m);
                                            s.check_language()
                                        }
                                        Err(e) => s.toast = Some(e.to_string()),
                                    }
                                })
                            },
                        ))
                }
                let langs = self.languages();
                body = body.child("認識言語").child(self.button(
                    "auto-language",
                    choice("自動", self.preferences.transcription_language.is_none()),
                    enabled && langs.is_some(),
                    cx,
                    |s, _, _| {
                        s.preferences.transcription_language = None;
                        s.save()
                    },
                ));
                for (i, lang) in langs.unwrap_or_default().iter().enumerate() {
                    let lang = lang.clone();
                    body = body.child(self.button(
                        ("lang", i),
                        choice(
                            &lang,
                            self.preferences.transcription_language.as_ref() == Some(&lang),
                        ),
                        enabled,
                        cx,
                        move |s, _, _| {
                            s.preferences.transcription_language = Some(lang.clone());
                            s.save()
                        },
                    ))
                }
                if !enabled {
                    body = body.child("処理中は設定を変更できません。")
                }
                body = body.child(concat!("RecoGUI バージョン ", env!("CARGO_PKG_VERSION")));
            }
            DialogKind::Filters => {
                body = body.child("状態");
                for (i, opt) in [
                    None,
                    Some(SessionStatus::Preparing),
                    Some(SessionStatus::Running),
                    Some(SessionStatus::Pausing),
                    Some(SessionStatus::Paused),
                    Some(SessionStatus::Stopping),
                    Some(SessionStatus::Completed),
                    Some(SessionStatus::Stopped),
                    Some(SessionStatus::Failed),
                    Some(SessionStatus::Abandoned),
                ]
                .into_iter()
                .enumerate()
                {
                    let label = opt.map(status_label).unwrap_or("すべての状態");
                    body = body.child(self.button(
                        ("status", i),
                        choice(
                            label,
                            opt.map(status_label)
                                == self.query.statuses.first().copied().map(status_label),
                        ),
                        true,
                        cx,
                        move |s, _, cx| {
                            s.query.statuses = opt.into_iter().collect();
                            s.history(false, cx)
                        },
                    ))
                }
                body = body.child("入力");
                for (i, opt) in [
                    None,
                    Some(InputKind::Microphone),
                    Some(InputKind::SystemAudio),
                    Some(InputKind::File),
                ]
                .into_iter()
                .enumerate()
                {
                    let label = opt.map(input_kind_label).unwrap_or("すべての入力");
                    body = body.child(
                        self.button(
                            ("kind", i),
                            choice(
                                label,
                                opt.map(input_kind_label)
                                    == self
                                        .query
                                        .input_kinds
                                        .first()
                                        .copied()
                                        .map(input_kind_label),
                            ),
                            true,
                            cx,
                            move |s, _, cx| {
                                s.query.input_kinds = opt.into_iter().collect();
                                s.history(false, cx)
                            },
                        ),
                    )
                }
                body = body.child("並び順");
                for (i, (sort, label)) in [
                    (HistorySort::Newest, "新しい順"),
                    (HistorySort::Oldest, "古い順"),
                    (HistorySort::Longest, "長い順"),
                ]
                .into_iter()
                .enumerate()
                {
                    body = body.child(self.button(
                        ("sort", i),
                        choice(
                            label,
                            std::mem::discriminant(&sort)
                                == std::mem::discriminant(&self.query.sort),
                        ),
                        true,
                        cx,
                        move |s, _, cx| {
                            s.query.sort = sort;
                            s.history(false, cx)
                        },
                    ))
                }
            }
        }
        body
    }
}
fn choice(label: &str, selected: bool) -> String {
    if selected {
        format!("✓ {label}")
    } else {
        label.into()
    }
}
