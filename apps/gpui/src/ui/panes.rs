use super::{
    commands::{Mutation, QueueAction},
    dialogs::{DialogKind, Tone},
    theme, *,
};
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use std::collections::BTreeMap;

/// The transcript is a virtualized list: only the segments inside the viewport
/// are built and shaped on each frame.
///
/// The list remembers which rows it currently mirrors, so a live segment can be
/// spliced onto the end without losing the reader's position.
pub(super) struct TranscriptList {
    state: ListState,
    /// The session and query the rendered rows belong to. When either changes
    /// the rows mean something else and the list has to be rebuilt.
    synced: Option<(String, String)>,
    /// Positions of the matching segments inside the session's `segments`.
    visible: Vec<usize>,
    /// The reader asked for the newest segment before its rows were known.
    pinned: bool,
}

impl TranscriptList {
    pub(super) fn new() -> Self {
        Self {
            state: ListState::new(0, ListAlignment::Top, px(400.)).measure_all(),
            synced: None,
            visible: Vec::new(),
            pinned: false,
        }
    }
    /// Rebuilds the row mapping for this frame.
    fn sync(&mut self, session: &str, query: &str, visible: Vec<usize>) {
        let count = visible.len();
        let prev_count = self.state.item_count();
        // The rows the reader asked for are known from here on.
        let pinned = std::mem::take(&mut self.pinned);
        let rebuilt = self
            .synced
            .as_ref()
            .is_none_or(|(s, q)| s != session || q != query)
            || (prev_count == 0 && count > 0);
        if rebuilt {
            self.synced = Some((session.to_owned(), query.to_owned()));
            if pinned {
                self.state.reset(count);
                self.state.set_follow_mode(FollowMode::Tail);
            } else if count == 0 {
                self.state.reset(0);
                self.state.set_follow_mode(FollowMode::Normal);
            } else {
                // Tail mode lets the reader resume following by scrolling back
                // to the newest segment. Arming it anchors the end, so the reset
                // that follows discards that anchor again and opens at the top.
                self.state.set_follow_mode(FollowMode::Tail);
                self.state.pause_following_tail();
                self.state.reset(count);
            }
        } else if count > prev_count {
            self.state
                .splice(prev_count..prev_count, count - prev_count);
        } else if count < prev_count {
            self.state.reset(count);
        }
        self.visible = visible;
    }
    /// Drops the rows of a session that is no longer shown.
    fn forget(&mut self) {
        self.synced = None;
        self.visible.clear();
        self.pinned = false;
        self.state.reset(0);
        self.state.set_follow_mode(FollowMode::Normal);
    }
    /// Whether new segments should scroll the reader along.
    pub(super) fn at_bottom(&self) -> bool {
        self.state.is_following_tail() || self.state.item_count() == 0
    }
    pub(super) fn scroll_to_bottom(&mut self) {
        self.pinned = true;
        self.state.set_follow_mode(FollowMode::Tail);
    }
    #[cfg(test)]
    pub(super) fn state(&self) -> ListState {
        self.state.clone()
    }
}

/// The system time zone, resolved once per frame instead of once per row.
struct LocalClock {
    #[cfg(target_os = "macos")]
    zone: objc2::rc::Retained<objc2_foundation::NSTimeZone>,
}

impl LocalClock {
    fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                zone: objc2_foundation::NSTimeZone::localTimeZone(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }
    /// Renders a UTC timestamp in the system's local time zone.
    fn local_time(&self, t: time::OffsetDateTime) -> time::OffsetDateTime {
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::NSDate;
            let date = NSDate::dateWithTimeIntervalSince1970(t.unix_timestamp() as f64);
            let seconds = self.zone.secondsFromGMTForDate(&date);
            let offset = time::UtcOffset::from_whole_seconds(seconds as i32)
                .expect("valid system time zone offset");
            t.to_offset(offset)
        }
        #[cfg(not(target_os = "macos"))]
        {
            t
        }
    }
}

/// A status marker and its color, matching the history row hierarchy.
fn status_marker(status: SessionStatus) -> (&'static str, Hsla) {
    match status {
        SessionStatus::Running => ("●", theme::signal()),
        SessionStatus::Completed => ("✓", theme::success()),
        SessionStatus::Failed | SessionStatus::Abandoned => ("!", theme::danger()),
        _ => ("·", theme::muted()),
    }
}

impl Desktop {
    pub(super) fn single(&self) -> Option<&SessionEntity> {
        let [id] = self.selected.as_slice() else {
            return None;
        };
        self.sessions.get(id)
    }
    fn ordered_ids(&self) -> Vec<&str> {
        let mut ids = self.visible.iter().map(String::as_str).collect::<Vec<_>>();
        if self.default_query()
            && let Some(id) = self.sessions.active_session_id()
        {
            ids.retain(|x| *x != id);
            ids.insert(0, id);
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
                self.selected = order[i.min(j)..=i.max(j)]
                    .iter()
                    .map(|id| (*id).to_owned())
                    .collect()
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
        self.transcript_list.forget();
        if self.sessions.active_session_id() == self.selected.first().map(String::as_str) {
            self.transcript_list.scroll_to_bottom()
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
        tone: Tone,
        action: QueueAction,
        cx: &Context<Self>,
    ) -> ObservedElement<Stateful<Div>> {
        let revision = self.queue.revision().to_owned();
        self.tone_button(id, label, enabled, tone, cx, move |s, _, cx| {
            if s.queue.revision() == revision {
                s.queue_action(action.clone(), cx);
            } else {
                // An event invalidated the row positions between paint and click.
                s.toast =
                    Some("処理キューが更新されました。内容を確認して再度操作してください。".into());
            }
        })
        .h(px(22.))
        .px_2()
        .text_size(px(11.))
    }
    fn queue_panel(&self, cx: &Context<Self>) -> Div {
        if self.queue.items().is_empty() {
            return div();
        }
        let mut d = div()
            .v_flex()
            .gap_2()
            .px_3()
            .py_2()
            .bg(theme::panel())
            .border_b_1()
            .border_color(theme::line());
        let auto = self.queue.auto_advance_enabled();
        let toggle_enabled = auto
            || (!self.running()
                && self
                    .queue
                    .items()
                    .iter()
                    .any(|i| matches!(i.status, QueueItemStatus::Pending)));
        d = d.child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(theme::muted())
                        .child(format!("処理キュー · {}件", self.queue.items().len())),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(self.queue_button(
                            "queue-toggle",
                            if auto {
                                "自動進行を停止"
                            } else {
                                "キューを開始"
                            },
                            toggle_enabled,
                            Tone::Subtle,
                            QueueAction::Toggle,
                            cx,
                        ))
                        .child(self.queue_button(
                            "queue-clear",
                            "全クリア",
                            true,
                            Tone::Ghost,
                            QueueAction::Clear,
                            cx,
                        )),
                ),
        );
        let mut rows = div()
            .id("queue-rows")
            .v_flex()
            .gap_1()
            .max_h(px(160.))
            .overflow_y_scroll();
        for (i, item) in self.queue.items().iter().enumerate() {
            let id = item.id.clone();
            let (status, color) = match item.status {
                QueueItemStatus::Pending => ("待機中".to_string(), theme::muted()),
                QueueItemStatus::Invalid => (
                    format!(
                        "無効: {}",
                        item.error
                            .as_ref()
                            .map(|e| e.message.as_str())
                            .unwrap_or("")
                    ),
                    theme::danger(),
                ),
            };
            rows = rows.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::ink())
                                    .truncate()
                                    .child(item.display_name.clone()),
                            )
                            .child(div().text_xs().text_color(color).truncate().child(status)),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(self.queue_button(
                                ("up", i),
                                "↑",
                                i > 0,
                                Tone::Ghost,
                                QueueAction::Move(i, i.saturating_sub(1)),
                                cx,
                            ))
                            .child(self.queue_button(
                                ("down", i),
                                "↓",
                                i + 1 < self.queue.items().len(),
                                Tone::Ghost,
                                QueueAction::Move(i, i + 1),
                                cx,
                            ))
                            .child(self.queue_button(
                                ("remove", i),
                                "削除",
                                true,
                                Tone::Ghost,
                                QueueAction::Remove(id),
                                cx,
                            )),
                    ),
            )
        }
        d.child(rows)
    }
    /// The integrated title bar for the left pane: the brand mark on the left,
    /// the engine state on the right, and room for the macOS traffic lights.
    fn top_bar(&self) -> Div {
        let (engine, dot) = if self.fatal.is_some() {
            ("ENGINE OFFLINE", theme::danger())
        } else if self.ready {
            ("ENGINE READY", theme::success())
        } else {
            ("ENGINE STARTING", theme::muted())
        };
        div()
            .h(px(48.))
            .w_full()
            .pl(px(84.))
            .pr_3()
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .bg(theme::panel_alt())
            .border_b_1()
            .border_color(theme::line_dark())
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(9.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(2.))
                            .h(px(18.))
                            .child(div().w(px(3.)).h(px(7.)).bg(theme::ink()))
                            .child(div().w(px(3.)).h(px(15.)).bg(theme::ink()))
                            .child(div().w(px(3.)).h(px(10.)).bg(theme::ink())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_bold()
                            .text_color(theme::ink())
                            .child("RECO"),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(dot))
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme::muted())
                            .child(engine),
                    ),
            )
    }
    fn date_heading(label: &str) -> Div {
        div()
            .h(px(28.))
            .w_full()
            .px_4()
            .h_flex()
            .items_center()
            .bg(theme::panel_alt())
            .border_b_1()
            .border_color(theme::line())
            .text_xs()
            .font_medium()
            .text_color(theme::muted())
            .child(label.to_string())
    }
    fn history_row(
        &self,
        index: usize,
        id: &str,
        local: Option<time::OffsetDateTime>,
        cx: &Context<Self>,
    ) -> ObservedElement<Stateful<Div>> {
        let Some(entity) = self.sessions.get(id) else {
            return div().id(("history-row", index)).test_support();
        };
        let selected = self.selected.iter().any(|selected| selected == id);
        let v = &entity.summary;
        let started = local
            .map(format_date)
            .unwrap_or_else(|| v.started_at.clone());
        let (marker, marker_color) = status_marker(v.status);
        let id = id.to_string();
        div()
            .id(("history-row", index))
            .h_flex()
            .items_stretch()
            .w_full()
            .cursor_pointer()
            .bg(if selected {
                theme::select()
            } else {
                theme::panel_alt()
            })
            .border_b_1()
            .border_color(theme::line())
            .when(!selected, |row| row.hover(|style| style.bg(theme::hover())))
            .child(div().w(px(3.)).flex_shrink_0().bg(if selected {
                theme::ink()
            } else {
                theme::transparent()
            }))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .px_4()
                    .py_3()
                    .gap_1()
                    .child(
                        div()
                            .h_flex()
                            .items_baseline()
                            .justify_between()
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme::ink())
                                    .child(v.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(started),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_3()
                            .mt_1()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .text_color(marker_color)
                                    .child(marker)
                                    .child(status_label(v.status)),
                            )
                            .child(input_kind_label(v.input_kind))
                            .child(format_duration(v.duration_ms)),
                    ),
            )
            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                s.select(id.clone(), event.modifiers(), w, cx)
            }))
            .test_support()
    }
    fn record_button(&self, cx: &Context<Self>) -> ObservedElement<Stateful<Div>> {
        let mut button = div()
            .id("new")
            .absolute()
            .bottom(px(46.))
            .right(px(20.))
            .w(px(52.))
            .h(px(52.))
            .rounded_full()
            .bg(theme::signal())
            .border_2()
            .border_color(theme::white())
            .shadow_lg()
            .h_flex()
            .items_center()
            .justify_center();
        if self.ready {
            button = button
                .cursor_pointer()
                .hover(|style| style.opacity(0.9))
                .on_click(cx.listener(|s, _, w, cx| s.dialog(DialogKind::New, w, cx)));
        } else {
            button = button.opacity(0.5);
        }
        button
            .child(
                div()
                    .w(px(14.))
                    .h(px(14.))
                    .rounded_full()
                    .bg(theme::white()),
            )
            .test_support()
    }
    fn footer(&self) -> Div {
        let mic = match &self.preferences.default_input_device_id {
            None => "システムの既定".to_string(),
            Some(id) => self
                .devices
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "選択中のデバイス".into()),
        };
        let model = match self.model.as_ref().map(|m| m.status) {
            Some(ModelStatus::Unselected) => "モデル未選択",
            Some(ModelStatus::Error) => "モデルエラー",
            Some(ModelStatus::Unavailable) => "モデル利用不可",
            _ => "",
        };
        let mut line = format!("マイク: {mic}");
        if !model.is_empty() {
            line.push_str(" · ");
            line.push_str(model);
        }
        div()
            .h(px(34.))
            .w_full()
            .flex_shrink_0()
            .px_4()
            .h_flex()
            .items_center()
            .gap_1p5()
            .border_t_1()
            .border_color(theme::line())
            .text_xs()
            .text_color(theme::muted())
            .child(
                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Mic)
                    .size(px(13.))
                    .flex_shrink_0()
                    .text_color(theme::muted()),
            )
            .child(div().min_w_0().truncate().child(line))
    }
    fn history_pane(&self, cx: &Context<Self>) -> Div {
        let ids = self.ordered_ids();
        let mut d = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .relative()
            .bg(theme::panel_alt())
            .border_r_1()
            .border_color(theme::line_dark())
            .child(self.top_bar())
            .child(
                div()
                    .h(px(48.))
                    .w_full()
                    .px_3()
                    .py_2()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme::line())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .px_2()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .bg(theme::panel())
                            .border_1()
                            .border_color(theme::line())
                            .rounded(theme::RADIUS_MD)
                            .child(
                                gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Search)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(theme::muted()),
                            )
                            .child(
                                Input::new(&self.search)
                                    .id("history-search")
                                    .cleanable(true)
                                    .appearance(false)
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm(),
                            ),
                    )
                    .child(
                        self.tone_icon_button(
                            "filters",
                            gpui_kit::assets::IconName::Funnel,
                            None,
                            "フィルタ・並び順",
                            true,
                            if self.default_query() {
                                Tone::Subtle
                            } else {
                                Tone::Strong
                            },
                            cx,
                            |s, w, cx| s.dialog(DialogKind::Filters, w, cx),
                        )
                        .h(px(32.))
                        .w(px(32.)),
                    )
                    .child(
                        self.tone_icon_button(
                            "settings",
                            gpui_kit::assets::IconName::Settings,
                            None,
                            "設定",
                            true,
                            Tone::Subtle,
                            cx,
                            Self::settings,
                        )
                        .h(px(32.))
                        .w(px(32.)),
                    ),
            );
        d = d.child(self.queue_panel(cx));
        if ids.is_empty() {
            let message = if !self.ready {
                "履歴を読み込んでいます…"
            } else if self.default_query() {
                "履歴はまだありません"
            } else {
                "条件に一致する履歴はありません"
            };
            d = d.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_sm()
                    .text_color(theme::muted())
                    .child(message),
            );
        } else {
            let clock = LocalClock::new();
            let today = clock.local_time(time::OffsetDateTime::now_utc());
            let mut rows = div()
                .id("history-list")
                .v_flex()
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            let mut last = String::new();
            for (index, id) in ids.into_iter().enumerate() {
                // Localize each row's cached UTC start time once; the heading and the row label share it.
                let local = self
                    .sessions
                    .get(id)
                    .and_then(|e| e.started_at_utc)
                    .map(|t| clock.local_time(t));
                let heading =
                    if self.default_query() && self.sessions.active_session_id() == Some(id) {
                        "処理中".into()
                    } else if matches!(self.query.sort, HistorySort::Longest) {
                        "長い順".into()
                    } else {
                        local
                            .map(|t| day_group(t, today))
                            .unwrap_or_else(|| "日時不明".into())
                    };
                if heading != last {
                    rows = rows.child(Self::date_heading(&heading));
                    last = heading;
                }
                rows = rows.child(self.history_row(index, id, local, cx));
            }
            d = d.child(rows);
            if self.next.is_some() {
                d = d.child(
                    // Leave room for the record button floating over this row.
                    div().p_3().pr(px(76.)).child(
                        self.button("more", "さらに読み込む", true, cx, |s, _, cx| {
                            s.history(true, cx)
                        })
                        .w_full(),
                    ),
                );
            }
        }
        d.child(self.footer()).child(self.record_button(cx))
    }
    /// A centered message card, used by empty, loading, and error states.
    fn centered_card(&self) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .h_flex()
            .items_center()
            .justify_center()
            .p_6()
    }
    fn empty_card(&self, title: &'static str, body: &'static str) -> Div {
        div()
            .v_flex()
            .w_full()
            .max_w(px(420.))
            .gap_3()
            .p_6()
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme::line())
            .bg(theme::panel_alt())
            .child(
                div()
                    .text_lg()
                    .font_semibold()
                    .text_color(theme::ink())
                    .child(title),
            )
            .child(div().text_sm().text_color(theme::muted()).child(body))
    }
    fn header_button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        enabled: bool,
        tone: Tone,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        self.tone_button(id, label, enabled, tone, cx, act)
            .h(px(26.))
            .px_2p5()
            .text_size(px(11.5))
    }
    fn detail_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let mut d = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .h_full()
            .bg(theme::panel());
        if let Some(e) = &self.fatal {
            return d.child(
                self.centered_card().child(
                    self.empty_card("エンジンを利用できません", "アプリを再起動してください。")
                        .child(div().text_xs().text_color(theme::danger()).child(e.clone())),
                ),
            );
        }
        if !self.ready {
            return d.child(
                self.centered_card()
                    .text_sm()
                    .text_color(theme::muted())
                    .child("履歴とエンジン状態を読み込んでいます…"),
            );
        }
        if self.selected.is_empty() {
            return d.child(
                self.centered_card().child(
                    self.empty_card(
                        "文字起こしを始めましょう",
                        "左の赤い録音ボタンから、マイク・デスクトップ音声・音声ファイルの文字起こしを開始できます。",
                    )
                    .child(
                        self.tone_button(
                            "empty-new",
                            "新規文字起こしを開始",
                            true,
                            Tone::Primary,
                            cx,
                            |s, w, cx| s.dialog(DialogKind::New, w, cx),
                        )
                        .h(px(32.))
                        .mt_1(),
                    ),
                ),
            );
        }
        let delete = self.selected.iter().all(|id| {
            self.sessions
                .get(id)
                .is_some_and(|e| can_delete(e.summary.status))
        });
        if self.selected.len() > 1 {
            let mut counts = BTreeMap::new();
            let mut total = 0.;
            for e in self.selected.iter().filter_map(|id| self.sessions.get(id)) {
                total += e.summary.duration_ms;
                *counts.entry(status_label(e.summary.status)).or_insert(0) += 1;
            }
            let summary = counts
                .into_iter()
                .map(|(label, count)| format!("{label} {count}"))
                .collect::<Vec<_>>()
                .join(" · ");
            return d.child(
                self.centered_card().child(
                    div()
                        .v_flex()
                        .w_full()
                        .max_w(px(460.))
                        .gap_3()
                        .p_6()
                        .rounded(theme::RADIUS_LG)
                        .border_1()
                        .border_color(theme::line())
                        .bg(theme::panel_alt())
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_semibold()
                                .text_color(theme::ink())
                                .child(format!("{}件を選択中", self.selected.len())),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::muted())
                                .child(format!("合計 {}", format_duration(total))),
                        )
                        .child(div().text_xs().text_color(theme::muted()).child(summary))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .mt_1()
                                .child(
                                    self.tone_button(
                                        "bulk-export",
                                        "まとめてExport",
                                        true,
                                        Tone::Primary,
                                        cx,
                                        |s, w, cx| s.export_dialog(w, cx),
                                    )
                                    .h(px(32.)),
                                )
                                .child(
                                    self.tone_button(
                                        "bulk-delete",
                                        "一括完全削除…",
                                        delete,
                                        Tone::Danger,
                                        cx,
                                        |s, w, cx| s.delete_dialog(w, cx),
                                    )
                                    .h(px(32.)),
                                )
                                .child(
                                    self.tone_button(
                                        "deselect",
                                        "選択を解除",
                                        true,
                                        Tone::Ghost,
                                        cx,
                                        |s, _, _| {
                                            s.selected.clear();
                                            s.anchor = None;
                                            s.persist_selection()
                                        },
                                    )
                                    .h(px(32.)),
                                ),
                        ),
                ),
            );
        }
        // Reuse the row buffer so filtering does not allocate a new vector each frame.
        let mut visible = std::mem::take(&mut self.transcript_list.visible);
        visible.clear();
        let Some(entity) = self.single() else {
            self.transcript_list.forget();
            return d.child(
                self.centered_card()
                    .text_sm()
                    .text_color(theme::muted())
                    .child("詳細を読み込んでいます…"),
            );
        };
        let v = &entity.summary;
        let session_id = v.id.clone();
        let q = self.transcript.read(cx).value();
        for (position, seg) in entity.segments.iter().enumerate() {
            if seg.text.contains(q.as_str()) {
                visible.push(position);
            }
        }
        let matching = visible.len();
        let segments_loaded = entity.segments_loaded;
        let active = self.sessions.active_session_id() == Some(&v.id);
        let live = is_live_input(v.input_kind);
        let progress = if live || matches!(v.status, SessionStatus::Completed) {
            String::new()
        } else {
            format!(
                " / 進捗 {}%",
                (self.sessions.progress(&v.id).unwrap_or(0.) * 100.).min(99.) as u32
            )
        };
        let lang = v
            .requested_language
            .clone()
            .unwrap_or_else(|| format!("自動 {}", v.detected_languages.join(", ")));
        let meta = format!(
            "{}  /  {}  /  {}セグメント{}",
            lang, v.model.repo_id, v.segment_count, progress
        );
        let mut header_actions = div().h_flex().items_center().gap_2().flex_shrink_0();
        if active
            && matches!(
                v.status,
                SessionStatus::Running | SessionStatus::Preparing | SessionStatus::Pausing
            )
        {
            header_actions = header_actions.child(self.header_button(
                "pause",
                "一時停止",
                !matches!(v.status, SessionStatus::Pausing),
                Tone::Subtle,
                cx,
                |s, _, cx| s.mutate(Mutation::Pause, cx),
            ));
        }
        if can_resume(entity) {
            header_actions = header_actions.child(self.header_button(
                "resume",
                if matches!(v.status, SessionStatus::Failed) {
                    "再試行"
                } else {
                    "再開"
                },
                !self.running(),
                Tone::Primary,
                cx,
                |s, _, cx| s.mutate(Mutation::Resume, cx),
            ));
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
            header_actions = header_actions.child(self.header_button(
                "stop",
                "録音完了",
                !matches!(v.status, SessionStatus::Pausing | SessionStatus::Stopping),
                Tone::Primary,
                cx,
                |s, _, cx| s.mutate(Mutation::Stop, cx),
            ));
        }
        header_actions = header_actions
            .child(self.tone_icon_button(
                "copy-transcript",
                gpui_kit::assets::IconName::Copy,
                Some("コピー"),
                "全文コピー",
                entity.segments_loaded,
                Tone::Neutral,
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
            .child(self.tone_icon_button(
                "export",
                gpui_kit::assets::IconName::Upload,
                Some("Export"),
                "Export",
                true,
                Tone::Neutral,
                cx,
                |s, w, cx| s.export_dialog(w, cx),
            ))
            .child(self.tone_icon_button(
                "delete",
                gpui_kit::assets::IconName::Trash,
                None,
                "完全削除",
                delete,
                Tone::Danger,
                cx,
                |s, w, cx| s.delete_dialog(w, cx),
            ));
        d = d.child(
            div()
                .h(px(56.))
                .w_full()
                .px_6()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_4()
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(20.))
                                .font_bold()
                                .text_color(theme::ink())
                                .child(v.title.clone()),
                        )
                        .child(self.tone_icon_button(
                            "rename",
                            gpui_kit::assets::IconName::Pencil,
                            None,
                            "タイトルを変更",
                            true,
                            Tone::Ghost,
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
                        )),
                )
                .child(header_actions),
        );
        d = d.child(
            div()
                .h(px(40.))
                .w_full()
                .h_flex()
                .items_center()
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_6()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::muted())
                        .child(div().truncate().child(meta)),
                )
                .child(
                    div()
                        .w(px(260.))
                        .flex_shrink_0()
                        .h_full()
                        .px_3()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .border_l_1()
                        .border_color(theme::line())
                        .when(!q.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if matching == 0 {
                                        theme::danger()
                                    } else {
                                        theme::muted()
                                    })
                                    .child(format!("{matching}件")),
                            )
                        })
                        .child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Search)
                                .size(px(14.))
                                .flex_shrink_0()
                                .text_color(theme::muted()),
                        )
                        .child(
                            Input::new(&self.transcript)
                                .id("transcript-search")
                                .cleanable(true)
                                .appearance(false)
                                .flex_1()
                                .min_w_0()
                                .h(px(30.))
                                .text_sm(),
                        ),
                ),
        );
        if let Some(e) = &v.error {
            d = d.child(
                div()
                    .v_flex()
                    .gap_1()
                    .mx_6()
                    .mt_4()
                    .p_3()
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(theme::danger().alpha(0.35))
                    .bg(theme::danger().alpha(0.06))
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(theme::danger())
                            .child(e.message.clone()),
                    )
                    .child(div().text_xs().text_color(theme::muted()).child(
                        if can_resume(entity) {
                            "保存した位置から再試行できます。"
                        } else {
                            "この録音は再試行できません。"
                        },
                    )),
            )
        }
        if matches!(v.status, SessionStatus::Preparing) {
            d = d.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .mx_6()
                    .mt_4()
                    .px_3()
                    .py_2()
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::panel_alt())
                    .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(theme::signal()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child("音声入力を準備しています…"),
                    ),
            )
        }
        let message = if !q.is_empty() {
            "一致する発言はありません"
        } else if !segments_loaded {
            "詳細を読み込んでいます…"
        } else if active {
            "最初の発言を待っています…"
        } else {
            "保存された発言はありません"
        };
        // Everything above only borrowed the session; the list state can be
        // reconciled with this frame's rows now.
        self.transcript_list.sync(&session_id, q.as_str(), visible);
        let content = if matching == 0 {
            div()
                .v_flex()
                .w_full()
                .max_w(px(820.))
                .px_8()
                .py_6()
                .child(
                    div()
                        .h_flex()
                        .justify_center()
                        .py_8()
                        .text_sm()
                        .text_color(theme::muted())
                        .child(message),
                )
                .into_any_element()
        } else {
            let render_row = cx.processor(
                |this: &mut Self, row: usize, _: &mut Window, cx: &mut Context<Self>| {
                    this.transcript_row(row, cx)
                },
            );
            list(
                self.transcript_list.state.clone(),
                move |row, window, cx| render_row(row, window, cx),
            )
            .size_full()
            .into_any_element()
        };
        d = d.child(
            div()
                .id("segments-frame")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .id("segments")
                        .v_flex()
                        .size_full()
                        .overflow_hidden()
                        .test_support()
                        .child(content),
                )
                .vertical_scrollbar(&self.transcript_list.state),
        );
        if active {
            d = d.child(
                div()
                    .h_flex()
                    .justify_center()
                    .py_2()
                    .child(self.header_button(
                        "latest",
                        "↓ 最新位置へ",
                        true,
                        Tone::Subtle,
                        cx,
                        |s, _, _| s.transcript_list.scroll_to_bottom(),
                    )),
            );
        }
        d
    }
    /// Builds one transcript row. The virtualized list calls this only for the
    /// rows that are inside the viewport.
    fn transcript_row(&self, row: usize, cx: &Context<Self>) -> AnyElement {
        let Some(position) = self.transcript_list.visible.get(row).copied() else {
            return div().into_any_element();
        };
        let Some(seg) = self.single().and_then(|e| e.segments.get(position)) else {
            return div().into_any_element();
        };
        let q = self.transcript.read(cx).value();
        let text = seg.text.clone();
        let index = seg.index as usize;
        let mut content = StyledText::new(text.clone());
        if !q.is_empty() {
            content =
                content.with_highlights(text.match_indices(q.as_str()).map(|(start, matched)| {
                    (
                        start..start + matched.len(),
                        HighlightStyle {
                            color: Some(theme::ink()),
                            font_weight: Some(FontWeight::BOLD),
                            background_color: Some(theme::highlight()),
                            ..Default::default()
                        },
                    )
                }));
        }
        let is_first = row == 0;
        let is_last = row + 1 == self.transcript_list.visible.len();
        let group: SharedString = format!("segment-{index}").into();
        div()
            .w_full()
            .when(is_first, |d| d.pt_6())
            .child(
                div()
                    .id(("segment", index))
                    .group(group.clone())
                    .w_full()
                    .max_w(px(820.))
                    .px_8()
                    .when(is_last, |d| d.pb_6())
                    .when(!is_last, |d| d.pb_5())
                    .child(
                        div()
                            .h_flex()
                            .items_start()
                            .w_full()
                            .gap_6()
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .pt(px(3.))
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(format_timestamp(seg.start_ms)),
                            )
                            .child(
                                div()
                                    .id(("segment-text", index))
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(14.5))
                                    .line_height(px(26.))
                                    .text_color(theme::ink())
                                    .child(content)
                                    .test_support(),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .opacity(0.0)
                                    .group_hover(group, |style| style.opacity(1.0))
                                    .child(
                                        self.button(
                                            ("copy-line", index),
                                            "コピー",
                                            true,
                                            cx,
                                            move |s, _, cx| s.copy(text.clone(), cx),
                                        )
                                        .h(px(22.))
                                        .px_2()
                                        .text_size(px(11.)),
                                    ),
                            ),
                    )
                    .test_support(),
            )
            .into_any_element()
    }
    fn export_panel(&self, cx: &Context<Self>) -> Div {
        let Some(op) = self.exports.operation() else {
            return div();
        };
        let label = match op.state {
            ExportState::Running => "実行中",
            ExportState::Canceling => "中断中",
            ExportState::Canceled => "中断",
            ExportState::Completed => "完了",
            ExportState::Failed => "一部失敗",
        };
        let color = match op.state {
            ExportState::Completed => theme::success(),
            ExportState::Failed => theme::danger(),
            _ => theme::muted(),
        };
        let progress = op.progress.clamp(0., 1.);
        let progress_color = match op.state {
            ExportState::Completed => theme::success(),
            ExportState::Failed => theme::danger(),
            _ => theme::ink(),
        };
        let mut row = div()
            .h_flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(color)
                    .child(format!("Export {label}")),
            )
            .child(div().text_xs().text_color(theme::muted()).child(format!(
                "{}件 · {:.0}%",
                op.session_ids.len(),
                progress * 100.
            )));
        if self.export_busy() {
            if let Some(id) = op.operation_id.clone() {
                row = row.child(self.tone_button(
                    "cancel-export",
                    "中断",
                    op.state == ExportState::Running,
                    Tone::Ghost,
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
                ));
            }
        } else {
            if !op.failed_session_ids.is_empty() {
                let ids = op.failed_session_ids.clone();
                let format = op.format;
                row = row.child(self.tone_button(
                    "retry-export",
                    "失敗分を再試行",
                    true,
                    Tone::Subtle,
                    cx,
                    move |s, _, cx| s.export_save(ids.clone(), format, cx),
                ));
            }
            row = row.child(self.tone_button(
                "dismiss-export",
                "閉じる",
                true,
                Tone::Ghost,
                cx,
                |s, _, _| s.exports.dismiss(),
            ));
        }
        div()
            .v_flex()
            .gap_1()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme::line())
            .bg(theme::panel_alt())
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(row),
            )
            .child(
                div()
                    .h(px(3.))
                    .w_full()
                    .rounded_full()
                    .bg(theme::line())
                    .child(
                        div()
                            .h(px(3.))
                            .rounded_full()
                            .bg(progress_color)
                            .w(relative(progress)),
                    ),
            )
    }
}
impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut d = div()
            .track_focus(&self.focus)
            .key_context("RecoGUI")
            .size_full()
            .v_flex()
            .bg(theme::panel())
            .text_color(theme::ink())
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
                div().flex_1().min_h_0().w_full().child(
                    h_resizable("main-panes")
                        .child(
                            resizable_panel()
                                .size(px(320.))
                                .size_range(px(280.)..px(440.))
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
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(theme::line())
                    .bg(theme::panel_alt())
                    .text_sm()
                    .text_color(theme::ink())
                    .child(div().flex_1().min_w_0().child(msg.clone()))
                    .child(self.tone_button(
                        "dismiss-toast",
                        "閉じる",
                        true,
                        Tone::Ghost,
                        cx,
                        |s, _, _| s.toast = None,
                    )),
            )
        }
        d
    }
}
