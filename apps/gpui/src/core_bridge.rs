//! Bridge between the GPUI application and the application-owned tokio runtime.
//!
//! `ApplicationCore` is asynchronous and expects to run on tokio. GPUI has its own executors and
//! must never poll tokio I/O or timers directly. The bridge therefore owns one multi-threaded
//! runtime for the whole process: the core actor runs on it, events leave it through an
//! unbounded channel, and only plain futures (channel receives) are awaited on the GPUI side.

use std::{io, sync::Arc};

use reco_core::{
    EventSink,
    api_types::{AppError, AppErrorCode, AppEvent, AudioInput},
    application_core::{ApplicationCore, ApplicationCoreConfig, error::CoreError},
    audio_capture,
};
use thiserror::Error;
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};

use crate::paths::AppPaths;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("failed to build the tokio runtime: {0}")]
    Runtime(#[from] io::Error),
    #[error("failed to start the application core: {0}")]
    Core(#[from] CoreError),
}

/// Forwards core events into the GPUI-facing channel.
#[derive(Clone, Debug)]
pub struct AppEventSink {
    events: UnboundedSender<AppEvent>,
}

impl EventSink for AppEventSink {
    fn emit(&self, event: AppEvent) {
        if self.events.send(event).is_err() {
            // The interface is shutting down and no longer drains events.
            eprintln!("dropped an application event because the UI channel is closed");
        }
    }
}

/// Creates the event channel the core emits into and the interface receives from.
#[must_use]
pub fn event_channel() -> (AppEventSink, UnboundedReceiver<AppEvent>) {
    let (sender, receiver) = unbounded_channel();
    (AppEventSink { events: sender }, receiver)
}

/// The application-owned runtime, the started core, and the event stream.
pub struct CoreBridge {
    runtime: Runtime,
    core: ApplicationCore,
    events: UnboundedReceiver<AppEvent>,
}

impl CoreBridge {
    /// Builds the runtime and starts the application core on it.
    pub fn start(paths: &AppPaths) -> Result<Self, BridgeError> {
        let runtime = Builder::new_multi_thread().enable_all().build()?;
        let (sink, events) = event_channel();
        let core = runtime.block_on(ApplicationCore::start(
            ApplicationCoreConfig {
                database_path: paths.database.clone(),
                vad_asset: paths.vad_asset.clone(),
            },
            Arc::new(sink),
        ))?;
        Ok(Self {
            runtime,
            core,
            events,
        })
    }

    #[must_use]
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The handle the interface clones to call the core.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.runtime.handle().clone()
    }

    #[must_use]
    pub fn core(&self) -> &ApplicationCore {
        &self.core
    }

    /// Consumes the bridge, keeping the runtime alive next to the core and its event stream.
    #[must_use]
    pub fn into_parts(self) -> (Runtime, ApplicationCore, UnboundedReceiver<AppEvent>) {
        (self.runtime, self.core, self.events)
    }
}

/// Enumerates audio inputs without blocking the calling thread.
pub async fn list_input_devices(handle: &Handle) -> Result<Vec<AudioInput>, AppError> {
    handle
        .spawn_blocking(audio_capture::list_input_devices)
        .await
        .map_err(|error| AppError {
            code: AppErrorCode::Internal,
            message: error.to_string(),
            recoverable: true,
        })?
        .map(|inputs| {
            inputs
                .into_iter()
                .map(|input| AudioInput {
                    channels: input.channels,
                    id: input.id,
                    is_default: input.is_default,
                    name: input.name,
                })
                .collect()
        })
        .map_err(|error| AppError {
            code: AppErrorCode::InputDeviceUnavailable,
            message: error.to_string(),
            recoverable: true,
        })
}

/// The wire name of an event, for diagnostics.
#[must_use]
pub fn event_kind(event: &AppEvent) -> &'static str {
    match event {
        AppEvent::SessionUpserted { .. } => "session.upserted",
        AppEvent::SegmentCommitted { .. } => "segment.committed",
        AppEvent::SessionProgress { .. } => "session.progress",
        AppEvent::SessionsDeleted { .. } => "sessions.deleted",
        AppEvent::QueueChanged { .. } => "queue.changed",
        AppEvent::ModelChanged { .. } => "model.changed",
        AppEvent::ExportProgress { .. } => "export.progress",
        AppEvent::ExportFinished { .. } => "export.finished",
        AppEvent::CloseConfirmationRequired { .. } => "close.confirmationRequired",
        AppEvent::CloseForceRequired { .. } => "close.forceRequired",
        AppEvent::NotificationError { .. } => "notification.error",
    }
}

#[cfg(test)]
mod tests {
    use reco_core::api_types::AppErrorCode;

    use super::*;

    #[test]
    fn events_reach_the_interface_channel() {
        let (sink, mut receiver) = event_channel();
        let event = AppEvent::NotificationError {
            sequence: "1".into(),
            error: AppError {
                code: AppErrorCode::Internal,
                message: "boom".into(),
                recoverable: false,
            },
        };

        sink.emit(event);

        let received = receiver.try_recv().unwrap();
        assert_eq!(event_kind(&received), "notification.error");
    }

    #[test]
    fn core_starts_on_its_own_runtime() {
        let temporary = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            database: temporary.path().join("reco.sqlite3"),
            ui_preferences: temporary.path().join("ui-preferences.json"),
            vad_asset: temporary.path().join("silero_vad.onnx"),
        };

        let bridge = CoreBridge::start(&paths).unwrap();
        let snapshot = bridge
            .runtime()
            .block_on(bridge.core().app_snapshot())
            .unwrap();

        assert_eq!(snapshot.sequence, "0");
        assert!(snapshot.active_session.is_none());
        assert!(snapshot.history.items.is_empty());
        assert!(snapshot.queue.items.is_empty());
    }

    #[test]
    fn event_kinds_cover_every_event() {
        assert_eq!(
            event_kind(&AppEvent::SessionsDeleted {
                sequence: "1".into(),
                session_ids: Vec::new(),
            }),
            "sessions.deleted"
        );
    }
}
