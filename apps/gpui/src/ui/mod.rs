//! Window controller. Only the Tokio runtime executes core commands; their results are
//! delivered to the window on the GPUI foreground executor.
mod commands;
mod dialogs;
mod panes;
#[cfg(test)]
mod tests;
mod theme;
use crate::{
    core_bridge::CoreBridge,
    preferences::{PreferenceStore, UiPreferences},
    state::*,
};
use gpui_kit::{
    base::StyledExt as _,
    component::{
        WindowExt as _,
        input::{Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
    },
    prelude::*,
    *,
};
use panes::TranscriptList;
use reco_core::{ApplicationCore, api_types::*, application_core::error::CoreError};
use std::{future::Future, time::Duration};
use tokio::sync::mpsc::UnboundedSender;

/// Delay between the last keystroke and the history query it invalidates.
const HISTORY_DEBOUNCE: Duration = Duration::from_millis(150);

/// Show the window before opening the database. Startup errors remain visible even if
/// there is no core handle with which to construct the normal desktop.
pub(super) enum Startup {
    Pending,
    Failed(String),
    Ready(Entity<Desktop>),
}

impl Startup {
    pub(super) fn new(
        paths: crate::paths::AppPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = PreferenceStore::new(paths.ui_preferences.clone());
        let job = cx.background_spawn(async move { CoreBridge::start(&paths) });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |state, w, cx| {
                *state = match result {
                    Ok(bridge) => {
                        crate::system_sleep::install(bridge.core().clone(), bridge.handle());
                        Self::Ready(cx.new(|cx| Desktop::new(bridge, prefs, w, cx)))
                    }
                    Err(e) => Self::Failed(e.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
        Self::Pending
    }
}

impl Render for Startup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match self {
            Self::Ready(view) => view.clone().into_any_element(),
            Self::Pending => div()
                .size_full()
                .h_flex()
                .items_center()
                .justify_center()
                .bg(theme::panel())
                .text_sm()
                .text_color(theme::muted())
                .child("RecoGUI · エンジンを起動しています…")
                .into_any_element(),
            Self::Failed(e) => div()
                .size_full()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(theme::panel())
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(theme::danger())
                        .child("RecoGUI · エンジンを起動できませんでした"),
                )
                .child(
                    div()
                        .max_w(px(480.))
                        .text_xs()
                        .text_color(theme::muted())
                        .child(e.clone()),
                )
                .into_any_element(),
        }
    }
}

actions!(
    recogui,
    [
        Record,
        Import,
        FindTranscript,
        FindHistory,
        Export,
        DeleteSessions,
        Settings,
        Quit
    ]
);
pub(super) fn install_keys(cx: &mut App) {
    theme::install(cx);
    let context = Some("RecoGUI");
    cx.bind_keys([
        KeyBinding::new("cmd-n", Record, context),
        KeyBinding::new("cmd-shift-n", Import, context),
        KeyBinding::new("cmd-f", FindTranscript, context),
        KeyBinding::new("cmd-shift-f", FindHistory, context),
        KeyBinding::new("cmd-s", Export, context),
        KeyBinding::new("cmd-backspace", DeleteSessions, context),
        KeyBinding::new("cmd-,", Settings, context),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    cx.set_menus(vec![
        Menu {
            disabled: false,
            name: "RecoGUI".into(),
            items: vec![
                MenuItem::action("設定…", Settings),
                MenuItem::action("終了", Quit),
            ],
        },
        Menu {
            disabled: false,
            name: "ファイル".into(),
            items: vec![
                MenuItem::action("マイクで録音", Record),
                MenuItem::action("音声ファイルを選択…", Import),
                MenuItem::action("Export…", Export),
                MenuItem::action("完全削除…", DeleteSessions),
            ],
        },
        Menu {
            disabled: false,
            name: "検索".into(),
            items: vec![
                MenuItem::action("本文内検索", FindTranscript),
                MenuItem::action("履歴検索", FindHistory),
            ],
        },
    ]);
}

pub(super) struct Desktop {
    runtime: tokio::runtime::Runtime,
    core: ApplicationCore,
    window: AnyWindowHandle,
    buffer: EventBuffer<AppEvent>,
    syncing: bool,
    ready: bool,
    fatal: Option<String>,
    toast: Option<String>,
    sessions: SessionStore,
    queue: QueueStore,
    model: Option<ModelState>,
    exports: ExportTracker,
    preferences: UiPreferences,
    preferences_tx: UnboundedSender<UiPreferences>,
    search: Entity<InputState>,
    transcript: Entity<InputState>,
    rename: Entity<InputState>,
    focus: FocusHandle,
    query: HistoryQuery,
    search_debounce: Option<Task<()>>,
    visible: Vec<String>,
    next: Option<String>,
    generation: u64,
    selected: Vec<String>,
    anchor: Option<String>,
    loading_detail: Option<(String, String)>,
    models: Vec<CachedModelRevision>,
    devices: Vec<AudioInput>,
    format: ExportFormat,
    transcript_list: TranscriptList,
    starting: bool,
    closing: bool,
    open_picker: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
    _pump: Task<()>,
}
impl Desktop {
    pub(super) fn new(
        bridge: CoreBridge,
        storage: PreferenceStore,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (runtime, core, mut events) = bridge.into_parts();
        let (preferences_tx, mut preference_writes) = tokio::sync::mpsc::unbounded_channel();
        let writer = storage.clone();
        let block = runtime.handle().clone();
        // Detached on purpose: the writer ends when the window drops the sender.
        let _writer = runtime.spawn(async move {
            while let Some(mut preferences) = preference_writes.recv().await {
                // Coalesce every update that queued while the previous write was in flight.
                while let Ok(newer) = preference_writes.try_recv() {
                    preferences = newer;
                }
                let writer = writer.clone();
                let saved = block
                    .spawn_blocking(move || writer.save(&preferences))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|saved| saved.map_err(|error| error.to_string()));
                if let Err(error) = saved {
                    eprintln!("failed to save UI preferences: {error}");
                }
            }
        });
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("履歴を検索"));
        let transcript = cx.new(|cx| InputState::new(w, cx).placeholder("本文内を検索"));
        let rename = cx.new(|cx| InputState::new(w, cx));
        let subs = vec![
            cx.subscribe_in(
                &search,
                w,
                |this: &mut Self, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    // The query is readable synchronously; only the database round trip waits.
                    let s = input.read(cx).value().to_string();
                    this.query.query = (!s.trim().is_empty()).then_some(s);
                    if this.query.query.is_none() {
                        this.search_debounce = None;
                        this.history(false, cx);
                        return;
                    }
                    this.search_debounce = Some(cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(HISTORY_DEBOUNCE).await;
                        let _ = this.update_in(cx, |s, _, cx| s.history(false, cx));
                    }));
                },
            ),
            cx.subscribe(&transcript, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.observe_window_activation(w, |this, w, cx| {
                // Sequence gaps are recovered by the pump, so only a window that never loaded a
                // snapshot, or one that failed, needs a full reload on activation.
                if w.is_window_active() && !this.syncing && (!this.ready || this.fatal.is_some()) {
                    this.sync(0, cx);
                }
            }),
        ];
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            let _ = view.update(cx, |s, cx| s.request_close(w, cx));
            false
        });
        let pump = cx.spawn_in(w, async move |this, cx| {
            while let Some(first) = events.recv().await {
                let updated = this.update_in(cx, |s, w, cx| {
                    let mut batch = vec![first];
                    while let Ok(next) = events.try_recv() {
                        batch.push(next);
                    }
                    if s.ingest_batch(&batch, w, cx) {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let mut s = Self {
            runtime,
            core,
            window: w.window_handle(),
            buffer: Default::default(),
            ready: false,
            syncing: false,
            fatal: None,
            toast: None,
            sessions: Default::default(),
            queue: Default::default(),
            model: None,
            exports: Default::default(),
            preferences: storage.load(),
            preferences_tx,
            search,
            transcript,
            rename,
            focus,
            query: HistoryQuery {
                cursor: None,
                query: None,
                statuses: vec![],
                input_kinds: vec![],
                sort: HistorySort::Newest,
                limit: 50,
            },
            search_debounce: None,
            visible: vec![],
            next: None,
            generation: 0,
            selected: vec![],
            anchor: None,
            loading_detail: None,
            models: vec![],
            devices: vec![],
            format: ExportFormat::TimestampedTxt,
            transcript_list: TranscriptList::new(),
            starting: false,
            closing: false,
            open_picker: None,
            _subscriptions: subs,
            _pump: pump,
        };
        s.sync(0, cx);
        s
    }
    fn task<T: Send + 'static>(
        &self,
        job: impl Future<Output = T> + Send + 'static,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let job = self.runtime.spawn(job);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = window.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    match result {
                        Ok(v) => done(s, v, w, cx),
                        Err(e) => s.fatal = Some(e.to_string()),
                    }
                    cx.notify()
                })
            });
        })
        .detach();
    }
    fn save(&mut self) {
        if self.preferences_tx.send(self.preferences.clone()).is_err() {
            eprintln!("dropped a UI preference write because the writer task has stopped");
        }
    }
    fn sync(&mut self, attempt: u8, cx: &mut Context<Self>) {
        self.syncing = true;
        if attempt == 0 && self.buffer.buffered_len() == 0 {
            self.buffer = EventBuffer::new();
        }
        let c = self.core.clone();
        self.task(
            async move { c.app_snapshot().await },
            cx,
            move |s, result, w, cx| {
                s.syncing = false;
                let result = (|| -> Result<(), String> {
                    let snap = result.map_err(|e| e.to_string())?;
                    let batch = s
                        .buffer
                        .snapshot_taken(&snap.sequence)
                        .map_err(|e| e.to_string())?;
                    if !batch.contiguous {
                        if attempt >= 2 {
                            return Err(
                                "イベントの連番が一致しません。アプリを再起動してください。".into(),
                            );
                        }
                        s.sync(attempt + 1, cx);
                        return Ok(());
                    }
                    s.sessions.clear();
                    s.page(snap.history, false)?;
                    if let Some(d) = snap.active_session {
                        s.sessions.merge_detail(d).map_err(|e| e.to_string())?;
                    }
                    s.queue.apply(snap.queue).map_err(|e| e.to_string())?;
                    s.model = Some(snap.model);
                    if !s.ready {
                        s.selected = s
                            .preferences
                            .last_session_id
                            .clone()
                            .or_else(|| s.sessions.active_session_id().map(str::to_owned))
                            .into_iter()
                            .collect();
                    }
                    s.ready = true;
                    s.fatal = None;
                    s.generation += 1;
                    for event in batch.events {
                        s.buffer.push(event.clone()).map_err(|e| e.to_string())?;
                        s.apply(event, w, cx)?;
                    }
                    if !s.default_query() {
                        s.history(false, cx)
                    }
                    s.load_detail(cx);
                    Ok(())
                })();
                if let Err(e) = result {
                    s.fatal = Some(e)
                }
            },
        );
    }
    fn ingest(&mut self, e: AppEvent, w: &mut Window, cx: &mut Context<Self>) {
        // These events have no representation in AppSnapshot and must survive resynchronization.
        match &e {
            AppEvent::CloseConfirmationRequired { .. } => self.close_dialog(None, w, cx),
            AppEvent::CloseForceRequired { error, .. } => {
                self.close_dialog(Some(error.message.clone()), w, cx)
            }
            AppEvent::ExportProgress { progress, .. } => self.exports.on_progress(progress.clone()),
            AppEvent::ExportFinished { result, .. } => self.exports.on_finished(result.clone()),
            AppEvent::NotificationError { error, .. } => self.toast = Some(error.message.clone()),
            _ => {}
        }
        match self.buffer.push(e.clone()) {
            Ok(PushOutcome::Applied) => {
                if let Err(e) = self.apply(e, w, cx) {
                    self.fatal = Some(e)
                }
            }
            Ok(PushOutcome::Buffered) if !self.syncing && self.fatal.is_none() => self.sync(0, cx),
            Err(e) => self.fatal = Some(e.to_string()),
            _ => {}
        }
    }
    /// Applies one drained batch of core events and reports whether the window needs a frame.
    fn ingest_batch(&mut self, batch: &[AppEvent], w: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut needs_frame = false;
        let had_fatal = self.fatal.is_some();
        for event in batch {
            match event {
                // Progress often arrives far faster than the integer percentage it renders as.
                AppEvent::SessionProgress { session_id, .. } => {
                    let before = self.progress_percent(session_id);
                    self.ingest(event.clone(), w, cx);
                    needs_frame |= self.progress_percent(session_id) != before;
                }
                _ => {
                    self.ingest(event.clone(), w, cx);
                    needs_frame = true;
                }
            }
        }
        // A newly recorded failure is rendered even when the batch only carried hidden progress.
        needs_frame || self.fatal.is_some() != had_fatal
    }
    fn apply(
        &mut self,
        e: AppEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match e {
            AppEvent::QueueChanged { queue, .. } => {
                self.queue.apply(queue).map_err(|e| e.to_string())?;
            }
            AppEvent::ModelChanged { model, .. } => self.model = Some(model),
            e => {
                let refresh = matches!(
                    e,
                    AppEvent::SessionsDeleted { .. } | AppEvent::SessionUpserted { .. }
                );
                if let AppEvent::SessionsDeleted { session_ids, .. } = &e {
                    self.selected.retain(|id| !session_ids.contains(id));
                    self.visible.retain(|id| !session_ids.contains(id));
                    self.persist_selection();
                }
                if let AppEvent::SegmentCommitted { session_id, .. } = &e
                    && self.selected.first() == Some(session_id)
                    && self.at_bottom()
                {
                    self.transcript_list.scroll_to_bottom();
                }
                self.sessions.apply_event(e).map_err(|e| e.to_string())?;
                if refresh {
                    self.history(false, cx);
                    self.load_detail(cx)
                }
            }
        }
        Ok(())
    }
    fn persist_selection(&mut self) {
        self.preferences.last_session_id = self.selected.first().cloned();
        self.save()
    }
    fn at_bottom(&self) -> bool {
        self.transcript_list.at_bottom()
    }
    /// The integer percentage the transcript renders, capped below completion.
    fn progress_percent(&self, session_id: &str) -> u32 {
        (self.sessions.progress(session_id).unwrap_or(0.) * 100.).min(99.) as u32
    }
    fn default_query(&self) -> bool {
        self.query.query.is_none()
            && self.query.statuses.is_empty()
            && self.query.input_kinds.is_empty()
            && matches!(self.query.sort, HistorySort::Newest)
    }
    fn page(&mut self, page: HistoryPage, append: bool) -> Result<(), String> {
        if !append {
            self.visible.clear()
        }
        for row in page.items {
            if !self.visible.contains(&row.id) {
                self.visible.push(row.id.clone())
            }
            self.sessions
                .merge_summary(row)
                .map_err(|e| e.to_string())?
        }
        self.next = page.next_cursor;
        Ok(())
    }
    fn history(&mut self, append: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let mut q = self.query.clone();
        q.cursor = if append { self.next.clone() } else { None };
        let c = self.core.clone();
        self.task(async move { c.history(q).await }, cx, move |s, r, _, _| {
            if s.generation == generation
                && let Err(e) = r.map_err(|e| e.to_string()).and_then(|p| s.page(p, append))
            {
                s.toast = Some(e)
            }
        });
    }
    fn load_detail(&mut self, cx: &mut Context<Self>) {
        let [id] = self.selected.as_slice() else {
            return;
        };
        let entity = self.sessions.get(id);
        if entity.is_some_and(|e| e.segments_loaded) {
            return;
        }
        let version = entity.map(|e| e.summary.row_version.clone());
        let key = (id.clone(), version.clone().unwrap_or_default());
        if self.loading_detail.as_ref() == Some(&key) {
            return;
        }
        self.loading_detail = Some(key.clone());
        let id = id.clone();
        let c = self.core.clone();
        self.task(
            async move {
                let mut q = HistoryDetailQuery {
                    session_id: id,
                    segment_offset: 0,
                    segment_limit: 500,
                    expected_row_version: version,
                };
                let mut detail = c.history_get(q.clone()).await?;
                q.expected_row_version = Some(detail.summary.row_version.clone());
                while let Some(offset) = detail.next_segment_offset {
                    q.segment_offset = offset;
                    let page = c.history_get(q.clone()).await?;
                    detail.segments.extend(page.segments);
                    detail.next_segment_offset = page.next_segment_offset;
                }
                Ok::<_, CoreError>(detail)
            },
            cx,
            move |s, r, _, cx| {
                if s.loading_detail.as_ref() != Some(&key) {
                    return;
                }
                s.loading_detail = None;
                if !matches!(s.selected.as_slice(), [id] if id == &key.0) {
                    return;
                }
                match r {
                    Ok(d) => {
                        if let Err(e) = s.sessions.reconcile_detail(d) {
                            s.fatal = Some(e.to_string())
                        }
                        s.load_detail(cx)
                    }
                    Err(e) => {
                        if matches!(e, CoreError::NotFound { .. }) {
                            s.selected.clear();
                            s.persist_selection()
                        }
                        s.toast = Some(e.to_string())
                    }
                }
            },
        );
    }
    fn running(&self) -> bool {
        self.starting || self.sessions.active().is_some() || self.queue.auto_advance_enabled()
    }
    fn ready_model(&self) -> bool {
        self.model
            .as_ref()
            .is_some_and(|m| m.status == ModelStatus::Ready)
    }
    fn model_label(&self) -> String {
        let Some(m) = &self.model else {
            return "モデルを確認中".into();
        };
        let state = match m.status {
            ModelStatus::Checking => "確認中",
            ModelStatus::Ready => "準備完了",
            ModelStatus::Unavailable => "利用不可",
            ModelStatus::Error => "エラー",
            ModelStatus::Unselected => "未選択",
        };
        format!(
            "モデル: {state} {}",
            m.selected
                .as_ref()
                .map(|r| r.repo_id.as_str())
                .unwrap_or_default()
        )
    }
}
