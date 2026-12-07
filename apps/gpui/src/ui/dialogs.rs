use super::{theme, *};
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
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
/// The visual weight of a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    /// Paper surface and a hairline: the default control.
    Neutral,
    /// Transparent field with a hairline: a secondary outline control.
    Subtle,
    /// Text-only control for dense rows.
    Ghost,
    /// Ink-filled primary action.
    Primary,
    /// Destructive action, outlined in the danger color.
    Danger,
    /// Selected filter or option, outlined in ink.
    Strong,
    /// A full-width option row in a picker.
    Option,
    /// The chosen option row in a picker.
    OptionSelected,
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
    /// A compact button in the palette's hierarchy.
    ///
    /// The returned element accepts further style overrides (`h`, `text_xs`,
    /// `w_full`) so a header control and a dialog control can share one shape.
    pub(super) fn tone_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        enabled: bool,
        tone: Tone,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        let (foreground, background, border, hover) = if !enabled {
            (
                theme::faint(),
                theme::panel_alt(),
                theme::line(),
                theme::panel_alt(),
            )
        } else {
            match tone {
                Tone::Neutral => (theme::ink(), theme::panel(), theme::line(), theme::hover()),
                Tone::Subtle => (
                    theme::ink(),
                    theme::transparent(),
                    theme::line(),
                    theme::hover(),
                ),
                Tone::Ghost => (
                    theme::muted(),
                    theme::transparent(),
                    theme::transparent(),
                    theme::hover(),
                ),
                Tone::Primary => (
                    theme::white(),
                    theme::ink(),
                    theme::ink(),
                    theme::ink().alpha(0.82),
                ),
                Tone::Danger => (
                    theme::danger(),
                    theme::transparent(),
                    theme::danger().alpha(0.55),
                    theme::danger().alpha(0.08),
                ),
                Tone::Strong => (
                    theme::ink(),
                    theme::transparent(),
                    theme::ink(),
                    theme::select(),
                ),
                Tone::Option => (
                    theme::ink(),
                    theme::transparent(),
                    theme::transparent(),
                    theme::hover(),
                ),
                Tone::OptionSelected => (
                    theme::ink(),
                    theme::select(),
                    theme::transparent(),
                    theme::select(),
                ),
            }
        };
        let option = matches!(tone, Tone::Option | Tone::OptionSelected);
        let label = label.into();
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .h(if option { px(30.) } else { px(28.) })
            .when(option, |button| button.px_2().w_full().justify_start())
            .when(!option, |button| button.px_3().justify_center())
            .h_flex()
            .items_center()
            .flex_shrink_0()
            .gap_1()
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(12.))
            .font_medium()
            .text_color(foreground)
            .whitespace_nowrap()
            .when(matches!(tone, Tone::OptionSelected), |button| {
                button.font_semibold()
            })
            .child(div().max_w(px(440.)).min_w_0().truncate().child(label));
        if enabled {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |s, _, w, cx| {
                    act(s, w, cx);
                    cx.notify()
                }))
                .test_support()
        } else {
            button.opacity(0.7).test_support()
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tone_icon_button(
        &self,
        id: impl Into<ElementId>,
        icon: gpui_kit::assets::IconName,
        label: Option<&'static str>,
        aria_label: &'static str,
        enabled: bool,
        tone: Tone,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        let (foreground, background, border, hover) = if !enabled {
            (
                theme::faint(),
                theme::panel_alt(),
                theme::line(),
                theme::panel_alt(),
            )
        } else {
            match tone {
                Tone::Neutral => (theme::ink(), theme::panel(), theme::line(), theme::hover()),
                Tone::Subtle => (
                    theme::ink(),
                    theme::transparent(),
                    theme::line(),
                    theme::hover(),
                ),
                Tone::Ghost => (
                    theme::muted(),
                    theme::transparent(),
                    theme::transparent(),
                    theme::hover(),
                ),
                Tone::Primary => (
                    theme::white(),
                    theme::ink(),
                    theme::ink(),
                    theme::ink().alpha(0.82),
                ),
                Tone::Danger => (
                    theme::danger(),
                    theme::transparent(),
                    theme::danger().alpha(0.55),
                    theme::danger().alpha(0.08),
                ),
                Tone::Strong => (
                    theme::ink(),
                    theme::transparent(),
                    theme::ink(),
                    theme::select(),
                ),
                Tone::Option => (
                    theme::ink(),
                    theme::transparent(),
                    theme::transparent(),
                    theme::hover(),
                ),
                Tone::OptionSelected => (
                    theme::ink(),
                    theme::select(),
                    theme::transparent(),
                    theme::select(),
                ),
            }
        };
        let icon_only = label.is_none();
        let mut button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(aria_label)
            .h(px(30.))
            .when(icon_only, |b| b.w(px(30.)))
            .when(!icon_only, |b| b.px_2p5())
            .h_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .gap_1p5()
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(12.))
            .font_medium()
            .text_color(foreground)
            .whitespace_nowrap()
            .child(
                gpui_kit::component::Icon::new(icon)
                    .size(px(14.))
                    .text_color(foreground),
            );
        if let Some(text) = label {
            button = button.child(text);
        }
        if enabled {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |s, _, w, cx| {
                    act(s, w, cx);
                    cx.notify()
                }))
                .test_support()
        } else {
            button.opacity(0.7).test_support()
        }
    }
    pub(super) fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        self.tone_button(id, label, enabled, Tone::Neutral, cx, act)
    }
    fn section(&self, label: &'static str) -> Div {
        div()
            .mt_2()
            .text_xs()
            .font_semibold()
            .text_color(theme::muted())
            .child(label)
    }
    fn body_text(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_sm()
            .text_color(theme::muted())
            .child(text.into())
    }
    fn hint(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_xs()
            .text_color(theme::faint())
            .child(text.into())
    }
    fn selector(
        &self,
        key: &'static str,
        current: impl Into<SharedString>,
        enabled: bool,
        options: impl FnOnce(&Self, &Context<Self>) -> Vec<ObservedElement<Stateful<Div>>>,
        cx: &Context<Self>,
    ) -> Div {
        let open = enabled && self.open_picker == Some(key);
        let current = current.into();
        let chevron = if open {
            gpui_kit::assets::IconName::ChevronUp
        } else {
            gpui_kit::assets::IconName::ChevronDown
        };
        let trigger = div()
            .id(key)
            .role(Role::Button)
            .aria_label(current.clone())
            .h(px(34.))
            .w_full()
            .px_3()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if open { theme::ink() } else { theme::line() })
            .bg(if enabled {
                theme::panel()
            } else {
                theme::panel_alt()
            })
            .text_sm()
            .text_color(if enabled {
                theme::ink()
            } else {
                theme::faint()
            })
            .child(div().flex_1().min_w_0().truncate().child(current))
            .child(
                gpui_kit::component::Icon::new(chevron)
                    .size(px(14.))
                    .flex_shrink_0()
                    .text_color(if enabled {
                        theme::muted()
                    } else {
                        theme::faint()
                    }),
            );
        let trigger = if enabled {
            trigger
                .cursor_pointer()
                .hover(|style| style.bg(theme::hover()))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.open_picker = if s.open_picker == Some(key) {
                        None
                    } else {
                        Some(key)
                    };
                    cx.notify();
                }))
                .test_support()
        } else {
            trigger.opacity(0.7).test_support()
        };
        let mut container = div().relative().w_full().child(trigger);
        if open {
            container = container.child(
                deferred(
                    div()
                        .absolute()
                        .top_full()
                        .left_0()
                        .right_0()
                        .mt_1()
                        .occlude()
                        .child(
                            div()
                                .id(SharedString::from(format!("{key}-menu")))
                                .v_flex()
                                .w_full()
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .p_1()
                                .gap_0p5()
                                .rounded(theme::RADIUS_MD)
                                .border_1()
                                .border_color(theme::line_dark())
                                .bg(theme::panel())
                                .shadow_lg()
                                .children(options(self, cx)),
                        ),
                )
                .with_priority(gpui_kit::base::POPUP_PRIORITY),
            );
        }
        container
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
            d.title(
                div()
                    .text_size(px(17.))
                    .font_semibold()
                    .text_color(theme::ink())
                    .child(title.clone()),
            )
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
        let mut body = div().id("dialog-body").v_flex().gap_3().py_2();
        if !matches!(kind, DialogKind::Settings | DialogKind::Filters) {
            body = body.max_h(px(430.)).overflow_y_scroll();
        }
        match kind {
            DialogKind::New => {
                if !self.ready_model() {
                    body = body
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(theme::ink())
                                .child("モデルが未設定です"),
                        )
                        .child(self.body_text(
                            "文字起こしを始めるには、設定で利用可能な音声認識モデルを選んでください。",
                        ))
                        .child(
                            self.tone_button(
                                "open-settings",
                                "設定を開く",
                                true,
                                Tone::Primary,
                                cx,
                                Self::settings,
                            )
                            .h(px(32.))
                            .w_full(),
                        );
                } else {
                    body = body
                        .child(self.section("このMacで録音する"))
                        .child(
                            self.tone_button(
                                "microphone",
                                "マイクで録音",
                                !self.running(),
                                Tone::Primary,
                                cx,
                                |s, w, cx| {
                                    w.close_dialog(cx);
                                    s.record(false, w, cx)
                                },
                            )
                            .h(px(32.))
                            .w_full(),
                        )
                        .child(
                            self.button(
                                "system-audio",
                                "デスクトップ音声を録音",
                                !self.running(),
                                cx,
                                |s, w, cx| {
                                    w.close_dialog(cx);
                                    s.record(true, w, cx)
                                },
                            )
                            .h(px(32.))
                            .w_full(),
                        )
                        .child(self.section("音声ファイルから"))
                        .child(
                            self.button(
                                "audio-files",
                                "音声ファイルを選択（複数可）",
                                true,
                                cx,
                                Self::import,
                            )
                            .h(px(32.))
                            .w_full(),
                        )
                        .child(self.hint(
                            "ライブ入力の元音声は保存しません。文字起こしはこのMacに保存します。",
                        ));
                }
            }
            DialogKind::Close(error) => {
                let explanation = match error {
                    Some(e) => {
                        format!("{e}\n強制終了すると、未処理の音声や保存中のExportは失われます。")
                    }
                    None => "進行中の録音・文字起こし・Exportを停止します。保存済みの文字起こしは履歴に残ります。".into(),
                };
                body = body.child(self.body_text(explanation));
                let mut actions = div().h_flex().items_center().gap_2().mt_2();
                if error.is_some() {
                    actions = actions
                        .child(
                            self.tone_button(
                                "close-cancel",
                                "アプリに戻る",
                                true,
                                Tone::Subtle,
                                cx,
                                |s, w, cx| {
                                    s.closing = false;
                                    w.close_dialog(cx);
                                },
                            )
                            .h(px(32.)),
                        )
                        .child(
                            self.tone_button(
                                "force-quit",
                                "強制終了",
                                true,
                                Tone::Danger,
                                cx,
                                |_, w, cx| {
                                    w.remove_window();
                                    cx.quit()
                                },
                            )
                            .h(px(32.)),
                        );
                } else {
                    actions = actions
                        .child(
                            self.tone_button(
                                "close-cancel",
                                "アプリに戻る",
                                true,
                                Tone::Subtle,
                                cx,
                                |s, w, cx| {
                                    s.closing = false;
                                    w.close_dialog(cx);
                                },
                            )
                            .h(px(32.)),
                        )
                        .child(
                            self.tone_button(
                                "shutdown",
                                "停止して終了",
                                true,
                                Tone::Primary,
                                cx,
                                |s, w, cx| {
                                    w.close_dialog(cx);
                                    s.shutdown(cx)
                                },
                            )
                            .h(px(32.)),
                        );
                }
                body = body.child(actions);
            }
            DialogKind::Delete(versions) => {
                let versions = versions.clone();
                body = body
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(theme::ink())
                            .child(format!(
                                "{}件の履歴と文字起こしを削除します",
                                versions.len()
                            )),
                    )
                    .child(self.body_text("この操作は復元できません。"))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .mt_2()
                            .child(
                                self.tone_button(
                                    "cancel-delete",
                                    "キャンセル",
                                    true,
                                    Tone::Subtle,
                                    cx,
                                    |_, w, cx| w.close_dialog(cx),
                                )
                                .h(px(32.)),
                            )
                            .child(
                                self.tone_button(
                                    "confirm-delete",
                                    "完全に削除",
                                    true,
                                    Tone::Danger,
                                    cx,
                                    move |s, w, cx| {
                                        let c = s.core.clone();
                                        let sessions = versions.clone();
                                        w.close_dialog(cx);
                                        s.task(
                                            async move {
                                                c.history_delete(HistoryDelete { sessions }).await
                                            },
                                            cx,
                                            |s, r, _, _| {
                                                s.toast = Some(
                                                    r.map(|_| "履歴を削除しました".into())
                                                        .unwrap_or_else(|e| e.to_string()),
                                                )
                                            },
                                        )
                                    },
                                )
                                .h(px(32.)),
                            ),
                    );
            }
            DialogKind::Rename(v) => {
                let v = v.clone();
                body = body
                    .child(self.section("新しいタイトル"))
                    .child(
                        Input::new(&self.rename)
                            .id("title-input")
                            .bg(theme::panel())
                            .border_1()
                            .border_color(theme::line())
                            .rounded(theme::RADIUS_MD)
                            .text_sm(),
                    )
                    .child(
                        self.tone_button(
                            "rename-save",
                            "タイトルを保存",
                            true,
                            Tone::Primary,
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
                        )
                        .h(px(32.))
                        .mt_2(),
                    );
            }
            DialogKind::Export(ids) => {
                let save = ids.clone();
                let copy = ids.clone();
                body = body.child(self.section("形式"));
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
                    body = body.child(
                        self.tone_button(
                            ("format", i),
                            label,
                            true,
                            if self.format == fmt {
                                Tone::OptionSelected
                            } else {
                                Tone::Option
                            },
                            cx,
                            move |s, _, _| s.format = fmt,
                        )
                        .w_full(),
                    )
                }
                if ids.len() > 1 {
                    body = body.child(self.hint(format!(
                        "{}件のファイルとmanifestをZIPにまとめます。",
                        ids.len()
                    )));
                }
                body = body.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .mt_2()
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
                            })
                            .h(px(32.)),
                        )
                        .child(
                            self.tone_button(
                                "export-save",
                                "保存先を選択…",
                                !self.export_busy(),
                                Tone::Primary,
                                cx,
                                move |s, w, cx| {
                                    w.close_dialog(cx);
                                    s.export_save(save.clone(), s.format, cx)
                                },
                            )
                            .h(px(32.)),
                        ),
                );
            }
            DialogKind::Settings => {
                let enabled = !self.running();
                let current_mic = match &self.preferences.default_input_device_id {
                    None => "システムの既定".to_string(),
                    Some(id) => self
                        .devices
                        .iter()
                        .find(|d| &d.id == id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| "選択中のデバイス".into()),
                };
                body = body.child(self.section("マイク入力")).child(self.selector(
                    "settings-mic",
                    current_mic,
                    enabled,
                    |s, cx| {
                        let mut options = vec![
                            s.tone_button(
                                "default-device",
                                "システムの既定",
                                enabled,
                                if s.preferences.default_input_device_id.is_none() {
                                    Tone::OptionSelected
                                } else {
                                    Tone::Option
                                },
                                cx,
                                |s, _, _| {
                                    s.preferences.default_input_device_id = None;
                                    s.open_picker = None;
                                    s.save()
                                },
                            )
                            .w_full(),
                        ];
                        for (i, d) in s.devices.iter().enumerate() {
                            let id = d.id.clone();
                            let selected =
                                s.preferences.default_input_device_id.as_ref() == Some(&id);
                            options.push(
                                s.tone_button(
                                    ("device", i),
                                    &d.name,
                                    enabled,
                                    if selected {
                                        Tone::OptionSelected
                                    } else {
                                        Tone::Option
                                    },
                                    cx,
                                    move |s, _, _| {
                                        s.preferences.default_input_device_id = Some(id.clone());
                                        s.open_picker = None;
                                        s.save()
                                    },
                                )
                                .w_full(),
                            );
                        }
                        options
                    },
                    cx,
                ));

                let current_model = self
                    .model
                    .as_ref()
                    .and_then(|m| m.selected.as_ref())
                    .map(|selected| {
                        let listed = self.models.iter().any(|m| {
                            m.reference.repo_id == selected.repo_id
                                && m.reference.revision == selected.revision
                                && m.reference.file_name == selected.file_name
                        });
                        let prefix = if listed { "" } else { "利用不可 · " };
                        format!(
                            "{prefix}{} · {} · {}",
                            selected.repo_id,
                            selected.file_name.as_deref().unwrap_or(""),
                            selected.revision.chars().take(8).collect::<String>()
                        )
                    })
                    .unwrap_or_else(|| "モデルを選択…".into());
                body = body
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .child(self.section("モデル"))
                            .child(
                                self.tone_icon_button(
                                    "reload",
                                    gpui_kit::assets::IconName::RefreshCw,
                                    Some("再読み込み"),
                                    "モデルを再読み込み",
                                    true,
                                    Tone::Ghost,
                                    cx,
                                    |s, _, cx| s.reload(cx),
                                )
                                .h(px(24.)),
                            ),
                    )
                    .child(self.selector(
                        "settings-model",
                        current_model,
                        enabled,
                        |s, cx| {
                            let mut options = Vec::new();
                            if let Some(selected) =
                                s.model.as_ref().and_then(|m| m.selected.as_ref())
                            {
                                let listed = s.models.iter().any(|m| {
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
                                    options.push(
                                        s.button(
                                            "model-unavailable",
                                            missing,
                                            false,
                                            cx,
                                            |_, _, _| {},
                                        )
                                        .w_full(),
                                    );
                                }
                            }
                            for (i, m) in s.models.iter().enumerate() {
                                let r = m.reference.clone();
                                let selected = s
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
                                options.push(
                                    s.tone_button(
                                        ("model", i),
                                        name,
                                        enabled,
                                        if selected {
                                            Tone::OptionSelected
                                        } else {
                                            Tone::Option
                                        },
                                        cx,
                                        move |s, _, cx| {
                                            let c = s.core.clone();
                                            let r = r.clone();
                                            s.open_picker = None;
                                            s.task(
                                                async move { c.model_select(r).await },
                                                cx,
                                                |s, v, _, _| match v {
                                                    Ok(m) => {
                                                        s.model = Some(m);
                                                        s.check_language()
                                                    }
                                                    Err(e) => s.toast = Some(e.to_string()),
                                                },
                                            )
                                        },
                                    )
                                    .w_full(),
                                );
                            }
                            if options.is_empty() {
                                options.push(
                                    s.button(
                                        "model-empty",
                                        "キャッシュ済みのモデルがありません",
                                        false,
                                        cx,
                                        |_, _, _| {},
                                    )
                                    .w_full(),
                                );
                            }
                            options
                        },
                        cx,
                    ))
                    .child(self.hint(self.model_label()));
                if let Some(error) = self.model.as_ref().and_then(|m| m.error.as_ref()) {
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(theme::danger())
                            .child(error.message.clone()),
                    )
                }

                let langs = self.languages();
                let has_langs = langs.is_some();
                let current_lang = self
                    .preferences
                    .transcription_language
                    .clone()
                    .unwrap_or_else(|| "自動".into());
                body = body.child(self.section("認識言語")).child(self.selector(
                    "settings-lang",
                    current_lang,
                    enabled && has_langs,
                    |s, cx| {
                        let mut options = vec![
                            s.tone_button(
                                "auto-language",
                                "自動",
                                enabled && has_langs,
                                if s.preferences.transcription_language.is_none() {
                                    Tone::OptionSelected
                                } else {
                                    Tone::Option
                                },
                                cx,
                                |s, _, _| {
                                    s.preferences.transcription_language = None;
                                    s.open_picker = None;
                                    s.save()
                                },
                            )
                            .w_full(),
                        ];
                        for (i, lang) in langs.unwrap_or_default().iter().enumerate() {
                            let lang = lang.clone();
                            let selected =
                                s.preferences.transcription_language.as_ref() == Some(&lang);
                            options.push(
                                s.tone_button(
                                    ("lang", i),
                                    lang.clone(),
                                    enabled,
                                    if selected {
                                        Tone::OptionSelected
                                    } else {
                                        Tone::Option
                                    },
                                    cx,
                                    move |s, _, _| {
                                        s.preferences.transcription_language = Some(lang.clone());
                                        s.open_picker = None;
                                        s.save()
                                    },
                                )
                                .w_full(),
                            );
                        }
                        options
                    },
                    cx,
                ));
                if !enabled {
                    body = body.child(self.hint("処理中は設定を変更できません。"))
                }
                body = body
                    .child(self.hint(concat!("RecoGUI バージョン ", env!("CARGO_PKG_VERSION"))));
            }
            DialogKind::Filters => {
                let current_status = self
                    .query
                    .statuses
                    .first()
                    .copied()
                    .map(status_label)
                    .unwrap_or("すべての状態");
                let current_kind = self
                    .query
                    .input_kinds
                    .first()
                    .copied()
                    .map(input_kind_label)
                    .unwrap_or("すべての入力");
                let current_sort = match self.query.sort {
                    HistorySort::Newest => "新しい順",
                    HistorySort::Oldest => "古い順",
                    HistorySort::Longest => "長い順",
                };
                body = body
                    .child(self.section("状態"))
                    .child(self.selector(
                        "filter-status",
                        current_status,
                        true,
                        |s, cx| {
                            [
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
                            .map(|(i, opt)| {
                                let label = opt.map(status_label).unwrap_or("すべての状態");
                                let selected = opt.map(status_label)
                                    == s.query.statuses.first().copied().map(status_label);
                                s.tone_button(
                                    ("status", i),
                                    label,
                                    true,
                                    if selected {
                                        Tone::OptionSelected
                                    } else {
                                        Tone::Option
                                    },
                                    cx,
                                    move |s, _, cx| {
                                        s.query.statuses = opt.into_iter().collect();
                                        s.open_picker = None;
                                        s.history(false, cx)
                                    },
                                )
                                .w_full()
                            })
                            .collect()
                        },
                        cx,
                    ))
                    .child(self.section("入力"))
                    .child(self.selector(
                        "filter-input",
                        current_kind,
                        true,
                        |s, cx| {
                            [
                                None,
                                Some(InputKind::Microphone),
                                Some(InputKind::SystemAudio),
                                Some(InputKind::File),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, opt)| {
                                let label = opt.map(input_kind_label).unwrap_or("すべての入力");
                                let selected = opt.map(input_kind_label)
                                    == s.query.input_kinds.first().copied().map(input_kind_label);
                                s.tone_button(
                                    ("kind", i),
                                    label,
                                    true,
                                    if selected {
                                        Tone::OptionSelected
                                    } else {
                                        Tone::Option
                                    },
                                    cx,
                                    move |s, _, cx| {
                                        s.query.input_kinds = opt.into_iter().collect();
                                        s.open_picker = None;
                                        s.history(false, cx)
                                    },
                                )
                                .w_full()
                            })
                            .collect()
                        },
                        cx,
                    ))
                    .child(self.section("並び順"))
                    .child(self.selector(
                        "filter-sort",
                        current_sort,
                        true,
                        |s, cx| {
                            [
                                (HistorySort::Newest, "新しい順"),
                                (HistorySort::Oldest, "古い順"),
                                (HistorySort::Longest, "長い順"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (sort, label))| {
                                let selected = std::mem::discriminant(&sort)
                                    == std::mem::discriminant(&s.query.sort);
                                s.tone_button(
                                    ("sort", i),
                                    label,
                                    true,
                                    if selected {
                                        Tone::OptionSelected
                                    } else {
                                        Tone::Option
                                    },
                                    cx,
                                    move |s, _, cx| {
                                        s.query.sort = sort;
                                        s.open_picker = None;
                                        s.history(false, cx)
                                    },
                                )
                                .w_full()
                            })
                            .collect()
                        },
                        cx,
                    ));
            }
        }
        body
    }
}
