//! RecoGUI desktop application on GPUI.
pub mod core_bridge;
pub mod file_dialogs;
pub mod paths;
pub mod preferences;
pub mod single_instance;
pub mod state;
pub mod system_sleep;
mod ui;

use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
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

pub fn run() -> Result<(), StartupError> {
    let paths = paths::AppPaths::resolve()?;
    let guard = match single_instance::acquire(&paths.database)? {
        single_instance::InstanceLock::Acquired(guard) => guard,
        single_instance::InstanceLock::AlreadyRunning { activated } => {
            eprintln!("RecoGUI is already running (activated existing instance: {activated})");
            return Ok(());
        }
    };
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::install_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1120.), px(720.)),
                    cx,
                ))),
                window_min_size: Some(size(px(860.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("RecoGUI".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(16.))),
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| ui::Startup::new(paths, window, cx))
            })
            .detach_and_log_err(cx);
        });
    drop(guard);
    Ok(())
}
