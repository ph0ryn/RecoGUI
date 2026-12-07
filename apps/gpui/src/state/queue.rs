//! Queue state with monotonic revisions.
//!
//! Every queue mutation carries the revision it is based on. A response or event whose revision
//! is older than the state already held must never roll the queue back, so the newer revision
//! always wins.

use reco_core::api_types::{QueueItem, QueueSnapshot};

use super::decimal::{DecimalString, InvalidDecimalString};

#[derive(Clone, Debug)]
pub struct QueueStore {
    snapshot: QueueSnapshot,
}

impl Default for QueueStore {
    fn default() -> Self {
        Self {
            snapshot: QueueSnapshot {
                revision: "0".into(),
                auto_advance_enabled: false,
                items: Vec::new(),
            },
        }
    }
}

impl QueueStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn snapshot(&self) -> &QueueSnapshot {
        &self.snapshot
    }

    #[must_use]
    pub fn revision(&self) -> &str {
        &self.snapshot.revision
    }

    #[must_use]
    pub fn items(&self) -> &[QueueItem] {
        &self.snapshot.items
    }

    #[must_use]
    pub fn auto_advance_enabled(&self) -> bool {
        self.snapshot.auto_advance_enabled
    }

    /// Applies a snapshot when it is at least as new as the held revision.
    pub fn apply(&mut self, snapshot: QueueSnapshot) -> Result<bool, InvalidDecimalString> {
        let current = DecimalString::parse(&self.snapshot.revision)?;
        let incoming = DecimalString::parse(&snapshot.revision)?;
        if incoming < current {
            return Ok(false);
        }
        self.snapshot = snapshot;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use reco_core::api_types::QueueItemStatus;

    use super::*;

    fn snapshot(revision: &str, auto_advance_enabled: bool) -> QueueSnapshot {
        QueueSnapshot {
            revision: revision.into(),
            auto_advance_enabled,
            items: vec![QueueItem {
                id: format!("item-{revision}"),
                display_name: "recording.wav".into(),
                status: QueueItemStatus::Pending,
                added_at: "2025-12-07T00:00:00.000000+00:00".into(),
                updated_at: "2025-12-07T00:00:00.000000+00:00".into(),
                error: None,
            }],
        }
    }

    #[test]
    fn the_initial_queue_is_empty_at_revision_zero() {
        let queue = QueueStore::new();

        assert_eq!(queue.revision(), "0");
        assert!(queue.items().is_empty());
        assert!(!queue.auto_advance_enabled());
    }

    #[test]
    fn an_older_revision_never_rolls_the_queue_back() {
        let mut queue = QueueStore::new();
        assert!(queue.apply(snapshot("3", true)).unwrap());

        assert!(!queue.apply(snapshot("2", false)).unwrap());

        assert_eq!(queue.revision(), "3");
        assert!(queue.auto_advance_enabled());
        assert_eq!(queue.items()[0].id, "item-3");
    }

    #[test]
    fn the_same_revision_is_applied() {
        let mut queue = QueueStore::new();
        queue.apply(snapshot("4", false)).unwrap();

        assert!(queue.apply(snapshot("4", true)).unwrap());
        assert!(queue.auto_advance_enabled());
    }

    #[test]
    fn a_newer_revision_replaces_the_queue() {
        let mut queue = QueueStore::new();
        queue.apply(snapshot("4", false)).unwrap();

        assert!(queue.apply(snapshot("10", true)).unwrap());

        assert_eq!(queue.revision(), "10");
        assert_eq!(queue.items()[0].id, "item-10");
        assert!(queue.auto_advance_enabled());
    }
}
