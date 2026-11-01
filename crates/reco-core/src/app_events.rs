use crate::api_types::AppEvent;

/// One interface's event destination. Events are emitted only after persisted mutations commit.
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: AppEvent);
}
