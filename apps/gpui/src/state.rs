//! Client-side state models for the desktop application.
//!
//! These models are pure: they hold no entities, windows or runtimes, so the event-sync,
//! ownership and presentation rules can be tested without a display. Phase B renders them.

mod decimal;
mod events;
mod export;
mod history;
mod queue;
mod sessions;

pub use decimal::{DecimalString, InvalidDecimalString};
pub use events::{Batch, EventBuffer, PushOutcome, SequencedEvent};
pub use export::{ExportOperation, ExportState, ExportTracker};
pub use history::{
    day_group, format_date, format_duration, format_timestamp, input_kind_label, parse_timestamp,
    status_label,
};
pub use queue::QueueStore;
pub use sessions::{
    SessionEntity, SessionEventOutcome, SessionStore, can_delete, can_resume, claims_active,
    is_live_input, releases_active,
};
