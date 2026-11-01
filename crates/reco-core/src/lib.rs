//! Shared transcription runtime. Desktop and CLI are adapters; this crate never depends on Tauri.

pub mod api_types;
pub mod app_events;
pub mod application_core;
pub mod audio_capture;
mod native_export;

pub use app_events::EventSink;
pub use application_core::{ApplicationCore, ApplicationCoreConfig};

/// Stable application-data namespace shared by every interface.
pub const APPLICATION_ID: &str = "com.ph0ryn.recogui";
