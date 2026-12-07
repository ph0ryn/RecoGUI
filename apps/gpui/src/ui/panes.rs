use super::{
    commands::{Mutation, QueueAction},
    dialogs::DialogKind,
    *,
};
use std::collections::BTreeMap;

fn local_time(t: time::OffsetDateTime) -> time::OffsetDateTime {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSDate, NSTimeZone};
        let date = NSDate::dateWithTimeIntervalSince1970(t.unix_timestamp() as f64);
        let seconds = NSTimeZone::localTimeZone().secondsFromGMTForDate(&date);
        let offset = time::UtcOffset::from_whole_seconds(seconds as i32)
            .expect("valid system time zone offset");
        t.to_offset(offset)
    }
    #[cfg(not(target_os = "macos"))]
    {
        t
    }
}

impl Desktop {
    pub(super) fn single(&self) -> Option<&SessionEntity> {
        let [id] = self.selected.as_slice() else {
            return None;
        };
        self.sessions.get(id)
    }
    fn ordered_ids(&self) -> Vec<String> {
        let mut ids = self.visible.clone();
        if self.default_query()
            && let Some(id) = self.sessions.active_session_id()
        {
            ids.retain(|x| x != id);
            ids.insert(0, id.into());
        }
        ids
    }
    fn select(&mut self, id: String, mods: Modifiers, w: &mut Window, cx: &mut Context<Self>) {
        if mods.shift
            && let Some(a) = &self.anchor
        {
            let order = self.ordered_ids();
            if let (Some(i), Some(j)) = (
                order.iter().position(|x| x == a),
                order.iter().position(|x| x == &id),
            ) {
                self.selected = order[i.min(j)..=i.max(j)].to_vec()
            }
        } else if mods.platform {
            if self.selected.contains(&id) {
                self.selected.retain(|x| x != &id)
            } else {
                self.selected.push(id.clone())
            }
            self.anchor = Some(id)
        } else {
            self.selected = vec![id.clone()];
            self.anchor = Some(id)
        }
        self.transcript.update(cx, |i, cx| i.set_value("", w, cx));
        self.scroll = ScrollHandle::new();
        if self.sessions.active_session_id() == self.selected.first().map(String::as_str) {
            self.scroll.scroll_to_bottom()
        }
        self.persist_selection();
        self.load_detail(cx);
        cx.notify();
    }
    fn queue_button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        enabled: bool,
        action: QueueAction,
        cx: &Context<Self>,
    ) -> Button {
        let revision = self.queue.revision().to_owned();
        self.button(id, label, enabled, cx, move |s, _, cx| {
            if s.queue.revision() == revision {
                s.queue_action(action.clone(), cx);
            } else {
                // An event invalidated the row positions between paint and click.
                s.toast =
                    Some("処理キューが更新されました。内容を確認して再度操作してください。".into());
            }
        })
    }
    fn queue_panel(&self, cx: &Context<Self>) -> Div {
        let mut d = div().v_flex().gap_1();
        if self.queue.items().is_empty() {
            return d;
        }
        let auto = self.queue.auto_advance_enabled();
        d = d
            .child(format!("処理キュー · {}件", self.queue.items().len()))
            .child(
                div()
                    .h_flex()
                    .child(
                        self.queue_button(
                            "queue-toggle",
                            if auto {
                                "自動進行を停止"
                            } else {
                                "キューを開始"
                            },
                            auto || (!self.running()
                                && self
                                    .queue
                                    .items()
                                    .iter()
                                    .any(|i| matches!(i.status, QueueItemStatus::Pending))),
                            QueueAction::Toggle,
                            cx,
                        ),
                    )
                    .child(self.queue_button(
                        "queue-clear",
                        "全クリア",
                        true,
                        QueueAction::Clear,
                        cx,
                    )),
            );
        let mut rows = div().id("queue-rows").max_h(px(180.)).overflow_y_scroll();
        for (i, item) in self.queue.items().iter().enumerate() {
            let id = item.id.clone();
            rows = rows.child(
                div()
                    .v_flex()
                    .child(item.display_name.clone())
                    .child(match item.status {
                        QueueItemStatus::Pending => "待機中".into(),
                        QueueItemStatus::Invalid => format!(
                            "無効: {}",
                            item.error
                                .as_ref()
                                .map(|e| e.message.as_str())
                                .unwrap_or("")
                        ),
                    })
                    .child(
                        div()
                            .h_flex()
                            .child(self.queue_button(
                                ("up", i),
                                "↑",
                                i > 0,
                                QueueAction::Move(i, i.saturating_sub(1)),
                                cx,
                            ))
                            .child(self.queue_button(
                                ("down", i),
                                "↓",
                                i + 1 < self.queue.items().len(),
                                QueueAction::Move(i, i + 1),
                                cx,
                            ))
                            .child(self.queue_button(
                                ("remove", i),
                                "削除",
                                true,
                                QueueAction::Remove(id),
                                cx,
                            )),
                    ),
            )
        }
        d.child(rows)
    }
    fn history_pane(&self, cx: &Context<Self>) -> Div {
        let ids = self.ordered_ids();
        let mut d = div()
            .v_flex()
            .size_full()
            .gap_2()
            .p_3()
            .child(self.queue_panel(cx))
            .child("履歴")
            .child(
                Input::new(&self.search)
                    .id("history-search")
                    .cleanable(true),
            )
            .child(self.button(
                "filters",
                "フィルタ・並び順",
                true,
                cx,
                |s, w, cx| s.dialog(DialogKind::Filters, w, cx),
            ));
        if ids.is_empty() {
            return d.child(if self.default_query() {
                "履歴はまだありません"
            } else {
                "条件に一致する履歴はありません"
            });
        }
        let today = local_time(time::OffsetDateTime::now_utc());
        let group = |s: &Self, id: &str| -> String {
            if s.default_query() && s.sessions.active_session_id() == Some(id) {
                return "処理中".into();
            }
            if matches!(s.query.sort, HistorySort::Longest) {
                return "長い順".into();
            }
            s.sessions
                .get(id)
                .and_then(|e| parse_timestamp(&e.summary.started_at).ok())
                .map(|t| day_group(local_time(t), today))
                .unwrap_or_else(|| "日時不明".into())
        };
        let mut last = String::new();
        let rows: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let heading = group(self, &id);
                let first = last != heading;
                last = heading.clone();
                (id, first.then_some(heading))
            })
            .collect();
        let list = uniform_list(
            "history-list",
            rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let (id, label) = &rows[i];
                        let e = s.sessions.get(id)?;
                        let v = &e.summary;
                        let id = id.clone();
                        let date = parse_timestamp(&v.started_at)
                            .map(|t| format_date(local_time(t)))
                            .unwrap_or_else(|_| v.started_at.clone());
                        let mut row = div()
                            .id(("history-row", i))
                            .v_flex()
                            .h(px(110.))
                            .p_1()
                            .overflow_hidden()
                            .cursor_pointer();
                        if s.selected.contains(&id) {
                            row = row.bg(cx.theme().secondary)
                        }
                        Some(
                            row.child(label.clone().unwrap_or_default())
                                .child(v.title.clone())
                                .child(format!(
                                    "{} · {} · {}",
                                    status_label(v.status),
                                    input_kind_label(v.input_kind),
                                    format_duration(v.duration_ms)
                                ))
                                .child(date)
                                .child(v.snippet.clone().unwrap_or_default())
                                .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                    s.select(id.clone(), event.modifiers(), w, cx)
                                })),
                        )
                    })
                    .collect()
            }),
        )
        .flex_1();
        d = d.child(list);
        if self.next.is_some() {
            d = d.child(self.button("more", "さらに読み込む", true, cx, |s, _, cx| {
                s.history(true, cx)
            }))
        }
        d
    }
    fn detail_pane(&self, cx: &Context<Self>) -> Div {
        let mut d = div().v_flex().size_full().gap_2().p_4();
        if let Some(e) = &self.fatal {
            return d.child("エンジンを利用できません").child(e.clone());
        }
        if !self.ready {
            return d.child("履歴とエンジン状態を読み込んでいます…");
        }
        if self.selected.is_empty() {
            return d
                .child("履歴を選ぶか、新しい文字起こしを始めてください。")
                .child(self.button(
                    "empty-new",
                    "新規文字起こしを開始",
                    true,
                    cx,
                    |s, w, cx| s.dialog(DialogKind::New, w, cx),
                ));
        }
        let delete = self.selected.iter().all(|id| {
            self.sessions
                .get(id)
                .is_some_and(|e| can_delete(e.summary.status))
        });
        let mut actions = div().h_flex().flex_wrap().gap_1();
        if self.selected.len() > 1 {
            let mut counts = BTreeMap::new();
            let mut total = 0.;
            for e in self.selected.iter().filter_map(|id| self.sessions.get(id)) {
                total += e.summary.duration_ms;
                *counts.entry(status_label(e.summary.status)).or_insert(0) += 1;
            }
            return d
                .child(format!(
                    "{}件を選択 · 合計 {}",
                    self.selected.len(),
                    format_duration(total)
                ))
                .children(counts.into_iter().map(|(k, v)| format!("{k}: {v}件")))
                .child(
                    self.button("bulk-export", "まとめてExport", true, cx, |s, w, cx| {
                        s.export_dialog(w, cx)
                    }),
                )
                .child(self.button(
                    "bulk-delete",
                    "一括完全削除…",
                    delete,
                    cx,
                    |s, w, cx| s.delete_dialog(w, cx),
                ))
                .child(self.button("deselect", "選択を解除", true, cx, |s, _, _| {
                    s.selected.clear();
                    s.anchor = None;
                    s.persist_selection()
                }));
        }
        let Some(entity) = self.single() else {
            return d.child("詳細を読み込んでいます…");
        };
        let v = &entity.summary;
        let active = self.sessions.active_session_id() == Some(&v.id);
        let live = is_live_input(v.input_kind);
        let pct = if live {
            String::new()
        } else {
            format!(
                " · 進捗 {}%",
                if matches!(v.status, SessionStatus::Completed) {
                    100
                } else {
                    (self.sessions.progress(&v.id).unwrap_or(0.) * 100.).min(99.) as u32
                }
            )
        };
        let lang = v
            .requested_language
            .clone()
            .unwrap_or_else(|| format!("自動 {}", v.detected_languages.join(", ")));
        d = d
            .child(div().text_xl().child(v.title.clone()))
            .child(format!(
                "{} · {} · {} · {}セグメント{pct}",
                status_label(v.status),
                lang,
                v.model.repo_id,
                v.segment_count
            ));
        if active
            && matches!(
                v.status,
                SessionStatus::Running | SessionStatus::Preparing | SessionStatus::Pausing
            )
        {
            actions = actions.child(self.button(
                "pause",
                "一時停止",
                !matches!(v.status, SessionStatus::Pausing),
                cx,
                |s, _, cx| s.mutate(Mutation::Pause, cx),
            ))
        }
        if can_resume(entity) {
            actions = actions.child(self.button(
                "resume",
                if matches!(v.status, SessionStatus::Failed) {
                    "再試行"
                } else {
                    "再開"
                },
                !self.running(),
                cx,
                |s, _, cx| s.mutate(Mutation::Resume, cx),
            ))
        }
        if live
            && matches!(
                v.status,
                SessionStatus::Preparing
                    | SessionStatus::Running
                    | SessionStatus::Pausing
                    | SessionStatus::Paused
                    | SessionStatus::Stopping
            )
        {
            actions = actions.child(self.button(
                "stop",
                "録音完了",
                !matches!(v.status, SessionStatus::Pausing | SessionStatus::Stopping),
                cx,
                |s, _, cx| s.mutate(Mutation::Stop, cx),
            ))
        }
        actions = actions
            .child(self.button(
                "rename",
                "タイトルを変更…",
                true,
                cx,
                |s, w, cx| {
                    if let Some(v) = s.single().map(|e| &e.summary) {
                        let kind = DialogKind::Rename(SessionVersion {
                            session_id: v.id.clone(),
                            expected_row_version: v.row_version.clone(),
                        });
                        let title = v.title.clone();
                        s.rename.update(cx, |i, cx| i.set_value(title, w, cx));
                        s.dialog(kind, w, cx)
                    }
                },
            ))
            .child(self.button(
                "copy-transcript",
                "全文コピー",
                entity.segments_loaded,
                cx,
                |s, _, cx| {
                    let q = s.transcript.read(cx).value();
                    if let Some(e) = s.single() {
                        let text = e
                            .segments
                            .iter()
                            .filter(|seg| seg.text.contains(q.as_str()))
                            .map(|seg| seg.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        s.copy(text, cx)
                    }
                },
            ))
            .child(self.button("export", "Export…", true, cx, |s, w, cx| {
                s.export_dialog(w, cx)
            }))
            .child(self.button("delete", "完全削除…", delete, cx, |s, w, cx| {
                s.delete_dialog(w, cx)
            }));
        d = d.child(actions).child(
            Input::new(&self.transcript)
                .id("transcript-search")
                .cleanable(true),
        );
        if let Some(e) = &v.error {
            d = d.child(format!(
                "{} · {}",
                e.message,
                if can_resume(entity) {
                    "保存した位置から再試行できます。"
                } else {
                    "この録音は再試行できません。"
                }
            ))
        }
        if matches!(v.status, SessionStatus::Preparing) {
            d = d.child("音声入力を準備しています…")
        }
        let q = self.transcript.read(cx).value();
        let mut rows = div()
            .id("segments")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let mut count = 0;
        for seg in entity
            .segments
            .iter()
            .filter(|seg| seg.text.contains(q.as_str()))
        {
            count += 1;
            let text = seg.text.clone();
            let mut content = StyledText::new(text.clone());
            if !q.is_empty() {
                content = content.with_highlights(text.match_indices(q.as_str()).map(
                    |(start, matched)| {
                        (
                            start..start + matched.len(),
                            HighlightStyle {
                                font_weight: Some(FontWeight::BOLD),
                                background_color: Some(cx.theme().secondary),
                                ..Default::default()
                            },
                        )
                    },
                ));
            }
            let line = div().flex_1().child(content);
            rows = rows.child(
                div()
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .p_1()
                    .child(format_timestamp(seg.start_ms))
                    .child(line)
                    .child(self.button(
                        ("copy-line", seg.index as usize),
                        "コピー",
                        true,
                        cx,
                        move |s, _, cx| s.copy(text.clone(), cx),
                    )),
            )
        }
        if !q.is_empty() {
            d = d.child(format!("{count}件の一致"))
        }
        if count == 0 {
            rows = rows.child(if !q.is_empty() {
                "一致する発言はありません"
            } else if !entity.segments_loaded {
                "詳細を読み込んでいます…"
            } else if active {
                "最初の発言を待っています…"
            } else {
                "保存された発言はありません"
            })
        }
        d = d.child(rows);
        if active {
            d = d.child(self.button("latest", "↓ 最新位置へ", true, cx, |s, _, _| {
                s.scroll.scroll_to_bottom()
            }))
        }
        d
    }
    fn export_panel(&self, cx: &Context<Self>) -> Div {
        let mut panel = div().h_flex().items_center().gap_2();
        let Some(op) = self.exports.operation() else {
            return panel;
        };
        panel = panel
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border);
        let label = match op.state {
            ExportState::Running => "実行中",
            ExportState::Canceling => "中断中",
            ExportState::Canceled => "中断",
            ExportState::Completed => "完了",
            ExportState::Failed => "一部失敗",
        };
        panel = panel.child(format!(
            "Export {label} · {}件 · {:.0}%",
            op.session_ids.len(),
            op.progress * 100.
        ));
        if self.export_busy() {
            if let Some(id) = op.operation_id.clone() {
                panel = panel.child(self.button(
                    "cancel-export",
                    "中断",
                    op.state == ExportState::Running,
                    cx,
                    move |s, _, cx| {
                        s.exports.request_cancel();
                        let c = s.core.clone();
                        let id = id.clone();
                        s.task(
                            async move { c.export_cancel(id).await },
                            cx,
                            |s, r, _, _| {
                                if let Err(e) = r {
                                    s.exports.cancel_failed();
                                    s.toast = Some(e.to_string())
                                }
                            },
                        )
                    },
                ))
            }
        } else {
            if !op.failed_session_ids.is_empty() {
                let ids = op.failed_session_ids.clone();
                let format = op.format;
                panel = panel.child(self.button(
                    "retry-export",
                    "失敗分を再試行",
                    true,
                    cx,
                    move |s, _, cx| s.export_save(ids.clone(), format, cx),
                ))
            }
            panel = panel.child(
                self.button("dismiss-export", "閉じる", true, cx, |s, _, _| {
                    s.exports.dismiss()
                }),
            )
        }
        panel
    }
}
impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let engine = if self.fatal.is_some() {
            "エラー"
        } else if self.ready {
            "準備完了"
        } else {
            "起動中"
        };
        let mut d = div()
            .track_focus(&self.focus)
            .key_context("RecoGUI")
            .size_full()
            .v_flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|s, _: &Record, w, cx| s.record(false, w, cx)))
            .on_action(cx.listener(|s, _: &Import, w, cx| s.import(w, cx)))
            .on_action(cx.listener(|s, _: &FindTranscript, w, cx| {
                if s.single().is_some() {
                    s.transcript.focus_handle(cx).focus(w, cx)
                }
            }))
            .on_action(
                cx.listener(|s, _: &FindHistory, w, cx| s.search.focus_handle(cx).focus(w, cx)),
            )
            .on_action(cx.listener(|s, _: &Settings, w, cx| s.settings(w, cx)))
            .on_action(cx.listener(|s, _: &DeleteSessions, w, cx| {
                if !s.search.focus_handle(cx).is_focused(w)
                    && !s.transcript.focus_handle(cx).is_focused(w)
                {
                    s.delete_dialog(w, cx)
                }
            }))
            .on_action(cx.listener(|s, _: &Export, w, cx| s.export_dialog(w, cx)))
            .on_action(cx.listener(|s, _: &Quit, w, cx| s.request_close(w, cx)))
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().text_xl().child("RecoGUI"))
                    .child(format!("エンジン: {engine}"))
                    .child(div().flex_1().child(self.model_label()))
                    .child(self.button("new", "新規録音", self.ready, cx, |s, w, cx| {
                        s.dialog(DialogKind::New, w, cx)
                    }))
                    .child(self.button("settings", "設定", true, cx, Self::settings)),
            )
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("main-panes")
                        .child(
                            resizable_panel()
                                .size(px(330.))
                                .child(self.history_pane(cx)),
                        )
                        .child(resizable_panel().child(self.detail_pane(cx))),
                ),
            )
            .child(self.export_panel(cx));
        if let Some(msg) = &self.toast {
            d = d.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(msg.clone())
                    .child(self.button("dismiss-toast", "閉じる", true, cx, |s, _, _| {
                        s.toast = None
                    })),
            )
        }
        d
    }
}
