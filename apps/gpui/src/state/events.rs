//! Event ingress for the subscribe-before-snapshot protocol.
//!
//! The UI subscribes to the core event stream first and then requests a snapshot. Events that
//! arrive while the snapshot is in flight are buffered. Once the snapshot sequence is known, only
//! the contiguous run of newer events is applied; a gap means the snapshot is stale and must be
//! requested again.

use std::{cmp::Ordering, collections::BTreeMap};

use reco_core::api_types::AppEvent;

use super::decimal::{DecimalString, InvalidDecimalString};

pub trait SequencedEvent {
    fn sequence(&self) -> &str;
}

impl SequencedEvent for AppEvent {
    fn sequence(&self) -> &str {
        match self {
            Self::SessionUpserted { sequence, .. }
            | Self::SegmentCommitted { sequence, .. }
            | Self::SessionProgress { sequence, .. }
            | Self::SessionsDeleted { sequence, .. }
            | Self::QueueChanged { sequence, .. }
            | Self::ModelChanged { sequence, .. }
            | Self::ExportProgress { sequence, .. }
            | Self::ExportFinished { sequence, .. }
            | Self::CloseConfirmationRequired { sequence, .. }
            | Self::CloseForceRequired { sequence, .. }
            | Self::NotificationError { sequence, .. } => sequence,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushOutcome {
    /// Delivered immediately because it continued the applied sequence.
    Applied,
    /// Retained until the snapshot sequence is known.
    Buffered,
    /// Dropped because it was not newer than the applied sequence.
    Ignored,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Batch<E> {
    /// Whether the buffered events continued the snapshot sequence without a gap.
    pub contiguous: bool,
    pub events: Vec<E>,
}

#[derive(Debug)]
pub struct EventBuffer<E> {
    sequence: Option<DecimalString>,
    buffered: BTreeMap<DecimalString, E>,
}

impl<E> Default for EventBuffer<E> {
    fn default() -> Self {
        Self {
            sequence: None,
            buffered: BTreeMap::new(),
        }
    }
}

impl<E> EventBuffer<E> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn sequence(&self) -> Option<&DecimalString> {
        self.sequence.as_ref()
    }

    #[must_use]
    pub fn buffered_len(&self) -> usize {
        self.buffered.len()
    }
}

impl<E: SequencedEvent> EventBuffer<E> {
    pub fn push(&mut self, event: E) -> Result<PushOutcome, InvalidDecimalString> {
        let sequence = DecimalString::parse(event.sequence())?;
        if let Some(current) = &self.sequence {
            match sequence.cmp(current) {
                Ordering::Less | Ordering::Equal => return Ok(PushOutcome::Ignored),
                Ordering::Greater
                    if self.buffered.is_empty() && sequence == current.increment() =>
                {
                    self.sequence = Some(sequence);
                    return Ok(PushOutcome::Applied);
                }
                Ordering::Greater => {}
            }
        }
        self.buffered.insert(sequence, event);
        Ok(PushOutcome::Buffered)
    }

    /// Records the snapshot sequence and drains every contiguous newer buffered event.
    pub fn snapshot_taken(
        &mut self,
        snapshot_sequence: &str,
    ) -> Result<Batch<E>, InvalidDecimalString> {
        let snapshot = DecimalString::parse(snapshot_sequence)?;
        self.sequence = Some(snapshot.clone());
        let mut expected = snapshot.increment();
        let mut applied = Vec::new();

        for sequence in self.buffered.keys() {
            if sequence <= &snapshot {
                continue;
            }
            if sequence != &expected {
                return Ok(Batch {
                    contiguous: false,
                    events: Vec::new(),
                });
            }
            expected = sequence.increment();
            applied.push(sequence.clone());
        }

        let events = applied
            .into_iter()
            .filter_map(|sequence| self.buffered.remove(&sequence))
            .collect();
        self.buffered.retain(|sequence, _| sequence > &snapshot);
        Ok(Batch {
            contiguous: true,
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use reco_core::api_types::{AppError, AppErrorCode};

    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    struct FakeEvent {
        sequence: String,
        label: &'static str,
    }

    impl FakeEvent {
        fn new(sequence: &str, label: &'static str) -> Self {
            Self {
                sequence: sequence.to_owned(),
                label,
            }
        }
    }

    impl SequencedEvent for FakeEvent {
        fn sequence(&self) -> &str {
            &self.sequence
        }
    }

    fn labels(batch: Batch<FakeEvent>) -> Vec<&'static str> {
        batch.events.into_iter().map(|event| event.label).collect()
    }

    #[test]
    fn events_buffered_before_the_snapshot_are_applied_after_it() {
        let mut buffer = EventBuffer::new();

        assert_eq!(
            buffer.push(FakeEvent::new("2", "second")).unwrap(),
            PushOutcome::Buffered
        );
        assert_eq!(
            buffer.push(FakeEvent::new("3", "third")).unwrap(),
            PushOutcome::Buffered
        );
        let batch = buffer.snapshot_taken("1").unwrap();

        assert!(batch.contiguous);
        assert_eq!(labels(batch), ["second", "third"]);
        assert_eq!(buffer.buffered_len(), 0);
        assert_eq!(buffer.sequence().unwrap().as_str(), "1");
    }

    #[test]
    fn a_sequence_gap_requires_another_snapshot() {
        let mut buffer = EventBuffer::new();

        buffer.push(FakeEvent::new("1", "stale")).unwrap();
        buffer.push(FakeEvent::new("3", "after-gap")).unwrap();
        let batch = buffer.snapshot_taken("1").unwrap();

        assert!(!batch.contiguous);
        assert!(batch.events.is_empty());
        assert_eq!(buffer.buffered_len(), 2);
    }

    #[test]
    fn events_at_or_before_the_applied_sequence_are_ignored() {
        let mut buffer = EventBuffer::new();
        buffer.snapshot_taken("5").unwrap();

        assert_eq!(
            buffer.push(FakeEvent::new("5", "duplicate")).unwrap(),
            PushOutcome::Ignored
        );
        assert_eq!(
            buffer.push(FakeEvent::new("4", "stale")).unwrap(),
            PushOutcome::Ignored
        );
        assert_eq!(buffer.buffered_len(), 0);
    }

    #[test]
    fn the_contiguous_successor_is_applied_immediately() {
        let mut buffer = EventBuffer::new();
        buffer.snapshot_taken("1").unwrap();

        assert_eq!(
            buffer.push(FakeEvent::new("2", "next")).unwrap(),
            PushOutcome::Applied
        );
        assert_eq!(buffer.sequence().unwrap().as_str(), "2");
        assert_eq!(
            buffer.push(FakeEvent::new("4", "gap")).unwrap(),
            PushOutcome::Buffered
        );
        assert_eq!(
            buffer.push(FakeEvent::new("3", "fills-gap")).unwrap(),
            PushOutcome::Buffered
        );
        assert_eq!(buffer.buffered_len(), 2);
    }

    #[test]
    fn large_sequences_do_not_lose_precision() {
        let mut buffer = EventBuffer::new();
        buffer.snapshot_taken("9007199254740993").unwrap();

        assert_eq!(
            buffer
                .push(FakeEvent::new("9007199254740994", "next"))
                .unwrap(),
            PushOutcome::Applied
        );
        assert_eq!(buffer.sequence().unwrap().as_str(), "9007199254740994");
    }

    #[test]
    fn malformed_sequences_are_rejected() {
        let mut buffer = EventBuffer::new();

        assert!(buffer.push(FakeEvent::new("01", "bad")).is_err());
        assert!(buffer.snapshot_taken("").is_err());
    }

    #[test]
    fn application_events_expose_their_sequence() {
        let event = AppEvent::NotificationError {
            sequence: "42".into(),
            error: AppError {
                code: AppErrorCode::Internal,
                message: "boom".into(),
                recoverable: false,
            },
        };

        assert_eq!(event.sequence(), "42");
    }
}
