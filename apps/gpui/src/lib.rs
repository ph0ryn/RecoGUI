//! RecoGUI desktop application on GPUI.
//!
//! Phase A connects the operating-system integration and the application core to a minimal
//! window. The screens themselves arrive in Phase B.

pub mod core_bridge;
pub mod file_dialogs;
pub mod paths;
pub mod preferences;
pub mod single_instance;
pub mod state;
pub mod system_sleep;

use core_bridge::CoreBridge;
use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Task,
    TaskExt as _, Window, WindowOptions, base::StyledExt as _, div,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StartupError {
    #[error(transparent)]
    Paths(#[from] paths::PathError),
    #[error(transparent)]
    Instance(#[from] single_instance::SingleInstanceError),
    #[error(transparent)]
    Bridge(#[from] core_bridge::BridgeError),
}

/// Starts the desktop application. Returns once the application quits.
pub fn run() -> Result<(), StartupError> {
    let paths = paths::AppPaths::resolve()?;
    let guard = match single_instance::acquire(&paths.database)? {
        single_instance::InstanceLock::Acquired(guard) => guard,
        single_instance::InstanceLock::AlreadyRunning { activated } => {
            eprintln!("RecoGUI is already running (activated existing instance: {activated})");
            return Ok(());
        }
    };

    let bridge = CoreBridge::start(&paths)?;
    system_sleep::install(bridge.core().clone(), bridge.handle());

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |_window, cx| {
                cx.new(|cx| RecoRoot::new(bridge, cx))
            })
            .detach_and_log_err(cx);
        });

    drop(guard);
    Ok(())
}

/// The Phase A shell: it proves the core starts, its events arrive, and the runtime stays alive.
struct RecoRoot {
    // Dropping the runtime would stop the core actor and every in-flight command.
    _runtime: tokio::runtime::Runtime,
    _core: reco_core::ApplicationCore,
    events_seen: u64,
    last_event: &'static str,
    _pump: Task<()>,
}

impl RecoRoot {
    fn new(bridge: CoreBridge, cx: &mut Context<Self>) -> Self {
        let (runtime, core, mut events) = bridge.into_parts();
        let pump = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let kind = core_bridge::event_kind(&event);
                let updated = this.update(cx, |this, cx| {
                    this.events_seen += 1;
                    this.last_event = kind;
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });
        Self {
            _runtime: runtime,
            _core: core,
            events_seen: 0,
            last_event: "starting",
            _pump: pump,
        }
    }
}

impl Render for RecoRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let last_event = self.last_event;
        let events_seen = self.events_seen;
        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child("RecoGUI".to_owned())
            .child(format!("last event: {last_event}"))
            .child(format!("events received: {events_seen}"))
    }
}
