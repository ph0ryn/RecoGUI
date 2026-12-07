//! Canonical session state shared by history and the active transcript.
//!
//! The core emits summaries, details and committed segments whose `rowVersion` orders every
//! update. This store keeps that ordering: an older version never overwrites a newer one, a
//! detail at the same version merges segments, and the active session is claimed and released by
//! status transitions rather than by the interface that requested them.

use std::collections::{BTreeMap, HashMap};

use reco_core::api_types::{
    AppEvent, InputKind, SessionDetail, SessionStatus, SessionSummary, TranscriptSegment,
};
use time::OffsetDateTime;

use super::decimal::{DecimalString, InvalidDecimalString};

#[derive(Clone, Debug)]
pub struct SessionEntity {
    pub summary: SessionSummary,
    pub row_version: DecimalString,
    pub segments: Vec<TranscriptSegment>,
    pub segments_loaded: bool,
    /// `summary.started_at` parsed once on arrival so frames do not re-parse RFC 3339 text.
    pub started_at_utc: Option<OffsetDateTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEventOutcome {
    Applied,
    Ignored,
    /// A committed segment arrived for a session that is not cached yet.
    UnknownSession,
}

#[derive(Debug, Default)]
pub struct SessionStore {
    active_session_id: Option<String>,
    order: Vec<String>,
    sessions: HashMap<String, SessionEntity>,
    progress: HashMap<String, f32>,
}

impl SessionStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn active_session_id(&self) -> Option<&str> {
        self.active_session_id.as_deref()
    }

    #[must_use]
    pub fn active(&self) -> Option<&SessionEntity> {
        self.active_session_id
            .as_deref()
            .and_then(|id| self.sessions.get(id))
    }

    #[must_use]
    pub fn order(&self) -> &[String] {
        &self.order
    }

    #[must_use]
    pub fn get(&self, session_id: &str) -> Option<&SessionEntity> {
        self.sessions.get(session_id)
    }

    #[must_use]
    pub fn progress(&self, session_id: &str) -> Option<f32> {
        self.progress.get(session_id).copied()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Applies one core event, returning whether it changed this store.
    pub fn apply_event(
        &mut self,
        event: AppEvent,
    ) -> Result<SessionEventOutcome, InvalidDecimalString> {
        match event {
            AppEvent::SessionUpserted { session, .. } => {
                self.merge_summary(session)?;
                Ok(SessionEventOutcome::Applied)
            }
            AppEvent::SegmentCommitted {
                session_id,
                row_version,
                segment_count,
                character_count,
                duration_ms,
                segment,
                ..
            } => self.apply_segment_commit(
                &session_id,
                &row_version,
                segment_count,
                character_count,
                duration_ms,
                segment,
            ),
            AppEvent::SessionsDeleted { session_ids, .. } => {
                self.delete(&session_ids);
                Ok(SessionEventOutcome::Applied)
            }
            AppEvent::SessionProgress {
                session_id,
                processed_audio_ms,
                total_audio_ms,
                ..
            } => {
                let Some(total) = total_audio_ms.filter(|total| *total > 0.0) else {
                    return Ok(SessionEventOutcome::Ignored);
                };
                let progress = (processed_audio_ms / total).clamp(0.0, 1.0);
                self.progress.insert(session_id, progress as f32);
                Ok(SessionEventOutcome::Applied)
            }
            _ => Ok(SessionEventOutcome::Ignored),
        }
    }

    /// Merges a summary, preserving already loaded segments.
    pub fn merge_summary(&mut self, summary: SessionSummary) -> Result<(), InvalidDecimalString> {
        let row_version = DecimalString::parse(&summary.row_version)?;
        let started_at_utc = parse_started_at(&summary);
        let session_id = summary.id.clone();
        let status = summary.status;
        if let Some(current) = self.sessions.get_mut(&session_id) {
            if row_version < current.row_version {
                return Ok(());
            }
            current.segments_loaded =
                current.segments_loaded && summary.segment_count == current.summary.segment_count;
            current.row_version = row_version;
            current.started_at_utc = started_at_utc;
            current.summary = summary;
        } else {
            self.store(SessionEntity {
                row_version,
                summary,
                segments: Vec::new(),
                segments_loaded: false,
                started_at_utc,
            });
            return Ok(());
        }
        self.update_active_ownership(&session_id, status);
        Ok(())
    }

    /// Merges a detail response. Segments are unioned when the versions are equal and replaced
    /// when the response is newer.
    pub fn merge_detail(&mut self, detail: SessionDetail) -> Result<(), InvalidDecimalString> {
        let row_version = DecimalString::parse(&detail.summary.row_version)?;
        let entity = match self.sessions.get(&detail.summary.id) {
            None => entity_from_detail(detail, row_version),
            Some(current) if row_version < current.row_version => SessionEntity {
                summary: current.summary.clone(),
                row_version: current.row_version.clone(),
                segments: merged_segments(&current.segments, detail.segments),
                segments_loaded: current.segments_loaded || detail.next_segment_offset.is_none(),
                started_at_utc: current.started_at_utc,
            },
            Some(current) => {
                let started_at_utc = parse_started_at(&detail.summary);
                let segments = if row_version == current.row_version {
                    merged_segments(&current.segments, detail.segments)
                } else {
                    sorted_segments(detail.segments)
                };
                SessionEntity {
                    summary: detail.summary,
                    row_version,
                    segments,
                    segments_loaded: detail.next_segment_offset.is_none(),
                    started_at_utc,
                }
            }
        };
        self.store(entity);
        Ok(())
    }

    /// Replaces a cached session with the canonical response unless it is older.
    pub fn reconcile_detail(
        &mut self,
        detail: SessionDetail,
    ) -> Result<bool, InvalidDecimalString> {
        let row_version = DecimalString::parse(&detail.summary.row_version)?;
        if let Some(current) = self.sessions.get(&detail.summary.id)
            && row_version < current.row_version
        {
            return Ok(false);
        }
        self.store(entity_from_detail(detail, row_version));
        Ok(true)
    }

    pub fn apply_segment_commit(
        &mut self,
        session_id: &str,
        row_version: &str,
        segment_count: u32,
        character_count: u32,
        duration_ms: f64,
        segment: TranscriptSegment,
    ) -> Result<SessionEventOutcome, InvalidDecimalString> {
        let incoming = DecimalString::parse(row_version)?;
        let Some(current) = self.sessions.get_mut(session_id) else {
            return Ok(SessionEventOutcome::UnknownSession);
        };
        insert_segment(&mut current.segments, segment);

        if incoming < current.row_version {
            return Ok(SessionEventOutcome::Applied);
        }

        current.summary.character_count = character_count;
        current.summary.duration_ms = duration_ms;
        current.summary.row_version = row_version.to_owned();
        current.summary.segment_count = segment_count;
        current.row_version = incoming;
        Ok(SessionEventOutcome::Applied)
    }

    /// Renames a session when the caller's version is not stale.
    pub fn rename(
        &mut self,
        session_id: &str,
        row_version: &str,
        title: String,
    ) -> Result<bool, InvalidDecimalString> {
        let incoming = DecimalString::parse(row_version)?;
        let Some(current) = self.sessions.get_mut(session_id) else {
            return Ok(false);
        };
        if incoming < current.row_version {
            return Ok(false);
        }
        current.summary.title = title;
        current.summary.row_version = row_version.to_owned();
        current.row_version = incoming;
        Ok(true)
    }

    pub fn delete(&mut self, session_ids: &[String]) {
        for session_id in session_ids {
            self.sessions.remove(session_id);
            self.progress.remove(session_id);
        }
        self.order.retain(|id| !session_ids.contains(id));
        if self
            .active_session_id
            .as_ref()
            .is_some_and(|active| session_ids.contains(active))
        {
            self.active_session_id = None;
        }
    }

    /// Applies one page of history results and the ordering it establishes.
    pub fn apply_history_page(
        &mut self,
        sessions: Vec<SessionSummary>,
        append: bool,
    ) -> Result<(), InvalidDecimalString> {
        let incoming: Vec<String> = sessions.iter().map(|summary| summary.id.clone()).collect();
        for summary in sessions {
            self.merge_summary(summary)?;
        }

        let previous = std::mem::take(&mut self.order);
        let mut order: Vec<String> = Vec::new();
        if append {
            for id in &previous {
                if self.sessions.contains_key(id) && !order.contains(id) {
                    order.push(id.clone());
                }
            }
        }
        for id in &incoming {
            if self.sessions.contains_key(id) && !order.contains(id) {
                order.push(id.clone());
            }
        }
        if !append {
            for id in previous {
                if self.sessions.contains_key(&id) && !order.contains(&id) {
                    order.push(id);
                }
            }
        }
        self.order = order;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.active_session_id = None;
        self.order.clear();
        self.sessions.clear();
        self.progress.clear();
    }

    fn store(&mut self, entity: SessionEntity) {
        let session_id = entity.summary.id.clone();
        if !self.order.contains(&session_id) {
            self.order.push(session_id.clone());
        }
        self.update_active_ownership(&session_id, entity.summary.status);
        self.sessions.insert(session_id, entity);
    }

    fn update_active_ownership(&mut self, session_id: &str, status: SessionStatus) {
        if claims_active(status) {
            self.active_session_id = Some(session_id.to_owned());
        } else if releases_active(status) && self.active_session_id.as_deref() == Some(session_id) {
            self.active_session_id = None;
        }
    }
}

/// Statuses that mean a session is running in this application.
#[must_use]
pub fn claims_active(status: SessionStatus) -> bool {
    matches!(
        status,
        SessionStatus::Preparing
            | SessionStatus::Running
            | SessionStatus::Pausing
            | SessionStatus::Stopping
    )
}

/// Statuses that release the active session.
#[must_use]
pub fn releases_active(status: SessionStatus) -> bool {
    matches!(
        status,
        SessionStatus::Paused
            | SessionStatus::Completed
            | SessionStatus::Stopped
            | SessionStatus::Failed
            | SessionStatus::Abandoned
    )
}

#[must_use]
pub fn is_live_input(input_kind: InputKind) -> bool {
    matches!(input_kind, InputKind::Microphone | InputKind::SystemAudio)
}

/// A session can be deleted only once it is no longer running.
#[must_use]
pub fn can_delete(status: SessionStatus) -> bool {
    matches!(
        status,
        SessionStatus::Paused
            | SessionStatus::Completed
            | SessionStatus::Stopped
            | SessionStatus::Failed
            | SessionStatus::Abandoned
    )
}

/// Paused sessions resume; failed file sessions retry from their saved position.
#[must_use]
pub fn can_resume(entity: &SessionEntity) -> bool {
    matches!(entity.summary.status, SessionStatus::Paused)
        || (matches!(entity.summary.status, SessionStatus::Failed)
            && matches!(entity.summary.input_kind, InputKind::File))
}

fn entity_from_detail(detail: SessionDetail, row_version: DecimalString) -> SessionEntity {
    let started_at_utc = parse_started_at(&detail.summary);
    SessionEntity {
        summary: detail.summary,
        row_version,
        segments: sorted_segments(detail.segments),
        segments_loaded: detail.next_segment_offset.is_none(),
        started_at_utc,
    }
}

fn parse_started_at(summary: &SessionSummary) -> Option<OffsetDateTime> {
    super::history::parse_timestamp(&summary.started_at).ok()
}

/// Keeps `segments` ordered by index in place: the loading path appends the next index, so the
/// common case is a push, and out-of-order or repeated indexes are placed by binary search.
fn insert_segment(segments: &mut Vec<TranscriptSegment>, segment: TranscriptSegment) {
    if segments
        .last()
        .is_none_or(|last| last.index < segment.index)
    {
        segments.push(segment);
        return;
    }
    match segments.binary_search_by_key(&segment.index, |existing| existing.index) {
        Ok(position) => segments[position] = segment,
        Err(position) => segments.insert(position, segment),
    }
}

fn sorted_segments(segments: Vec<TranscriptSegment>) -> Vec<TranscriptSegment> {
    let mut by_index = BTreeMap::new();
    for segment in segments {
        by_index.insert(segment.index, segment);
    }
    by_index.into_values().collect()
}

fn merged_segments(
    current: &[TranscriptSegment],
    incoming: Vec<TranscriptSegment>,
) -> Vec<TranscriptSegment> {
    sorted_segments(current.iter().cloned().chain(incoming).collect())
}

#[cfg(test)]
mod tests {
    use crate::state::history::parse_timestamp;
    use reco_core::api_types::{RecordedModelReference, ResumeMode, SplitReason};

    use super::*;

    fn summary(
        id: &str,
        status: SessionStatus,
        row_version: &str,
        segment_count: u32,
    ) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: format!("session {id}"),
            status,
            started_at: "2025-12-07T00:00:00.000000+00:00".into(),
            ended_at: None,
            duration_ms: 0.0,
            input_kind: InputKind::Microphone,
            input_name: "Built-in Microphone".into(),
            requested_language: None,
            detected_languages: Vec::new(),
            model: RecordedModelReference {
                repo_id: "repo".into(),
                revision: None,
            },
            row_version: row_version.into(),
            segment_count,
            recognized_segment_count: segment_count,
            character_count: 0,
            snippet: None,
            resume_mode: ResumeMode::None,
            error: None,
        }
    }

    fn segment(index: u32, text: &str) -> TranscriptSegment {
        TranscriptSegment {
            index,
            start_ms: f64::from(index) * 1_000.0,
            end_ms: f64::from(index + 1) * 1_000.0,
            split_reason: SplitReason::Silence,
            language: "ja".into(),
            text: text.into(),
        }
    }

    fn detail(summary: SessionSummary, segments: Vec<TranscriptSegment>) -> SessionDetail {
        SessionDetail {
            summary,
            segments,
            next_segment_offset: None,
        }
    }

    fn texts(segments: &[TranscriptSegment]) -> Vec<&str> {
        segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect()
    }

    fn store_with(summary: SessionSummary) -> SessionStore {
        let mut store = SessionStore::new();
        store.merge_summary(summary).unwrap();
        store
    }

    #[test]
    fn snapshot_with_more_segments_requires_detail_loading() {
        let mut store = SessionStore::new();
        let mut page = detail(
            summary("a", SessionStatus::Running, "1", 2),
            vec![segment(0, "先頭")],
        );
        page.next_segment_offset = Some(1);
        store.merge_detail(page).unwrap();
        assert!(!store.get("a").unwrap().segments_loaded);
    }

    #[test]
    fn a_newer_summary_keeps_loaded_segments_while_the_segment_count_is_unchanged() {
        let mut store = store_with(summary("a", SessionStatus::Running, "3", 1));
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Running, "3", 1),
                vec![segment(0, "こんにちは")],
            ))
            .unwrap();

        store
            .merge_summary(summary("a", SessionStatus::Completed, "4", 1))
            .unwrap();
        let entity = store.get("a").unwrap();
        assert!(matches!(entity.summary.status, SessionStatus::Completed));
        assert_eq!(entity.segments.len(), 1);
        assert!(entity.segments_loaded);

        store
            .merge_summary(summary("a", SessionStatus::Completed, "5", 2))
            .unwrap();
        let entity = store.get("a").unwrap();
        assert_eq!(entity.segments.len(), 1);
        assert!(
            !entity.segments_loaded,
            "a new segment count invalidates the cache"
        );
    }

    #[test]
    fn a_stale_summary_is_ignored() {
        let mut store = store_with(summary("a", SessionStatus::Completed, "10", 0));
        let mut stale = summary("a", SessionStatus::Running, "9", 0);
        stale.started_at = "not a timestamp".into();
        store.merge_summary(stale).unwrap();

        assert!(matches!(
            store.get("a").unwrap().summary.status,
            SessionStatus::Completed
        ));
        assert_eq!(store.get("a").unwrap().row_version.as_str(), "10");
        assert_eq!(
            store.get("a").unwrap().started_at_utc,
            Some(parse_timestamp("2025-12-07T00:00:00.000000+00:00").unwrap())
        );
    }

    #[test]
    fn a_detail_at_the_same_version_merges_segments() {
        let mut store = store_with(summary("a", SessionStatus::Paused, "2", 2));
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Paused, "2", 2),
                vec![segment(1, "second")],
            ))
            .unwrap();
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Paused, "2", 2),
                vec![segment(0, "first"), segment(1, "second")],
            ))
            .unwrap();

        let entity = store.get("a").unwrap();
        let texts: Vec<&str> = entity.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["first", "second"]);
    }

    #[test]
    fn a_newer_detail_replaces_segments_and_an_older_one_merges_them() {
        let mut store = store_with(summary("a", SessionStatus::Paused, "2", 2));
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Paused, "2", 1),
                vec![segment(0, "first")],
            ))
            .unwrap();
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Completed, "3", 2),
                vec![segment(1, "second")],
            ))
            .unwrap();
        assert_eq!(
            store
                .get("a")
                .unwrap()
                .segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>(),
            ["second"]
        );

        store
            .merge_detail(detail(
                summary("a", SessionStatus::Paused, "1", 2),
                vec![segment(0, "older-first")],
            ))
            .unwrap();
        let entity = store.get("a").unwrap();
        assert!(matches!(entity.summary.status, SessionStatus::Completed));
        assert_eq!(
            entity
                .segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>(),
            ["older-first", "second"]
        );
    }

    #[test]
    fn refused_reconciliation_keeps_the_canonical_entity() {
        let mut store = store_with(summary("a", SessionStatus::Completed, "4", 0));

        let replaced = store
            .reconcile_detail(detail(
                summary("a", SessionStatus::Running, "3", 0),
                Vec::new(),
            ))
            .unwrap();

        assert!(!replaced);
        assert!(matches!(
            store.get("a").unwrap().summary.status,
            SessionStatus::Completed
        ));
    }

    #[test]
    fn active_ownership_follows_status_transitions() {
        let mut store = SessionStore::new();
        store
            .merge_summary(summary("a", SessionStatus::Preparing, "1", 0))
            .unwrap();
        assert_eq!(store.active_session_id(), Some("a"));

        store
            .merge_summary(summary("b", SessionStatus::Running, "1", 0))
            .unwrap();
        assert_eq!(store.active_session_id(), Some("b"));

        store
            .merge_summary(summary("b", SessionStatus::Paused, "2", 0))
            .unwrap();
        assert_eq!(store.active_session_id(), None);

        store
            .merge_summary(summary("a", SessionStatus::Pausing, "2", 0))
            .unwrap();
        assert_eq!(store.active_session_id(), Some("a"));

        store
            .merge_summary(summary("a", SessionStatus::Abandoned, "3", 0))
            .unwrap();
        assert_eq!(store.active_session_id(), None);
    }

    #[test]
    fn committed_segments_merge_by_index_and_update_the_summary() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 0));

        let outcome = store
            .apply_segment_commit("a", "2", 1, 12, 1_500.0, segment(0, "hello"))
            .unwrap();
        assert_eq!(outcome, SessionEventOutcome::Applied);
        let entity = store.get("a").unwrap();
        assert_eq!(entity.row_version.as_str(), "2");
        assert_eq!(entity.summary.character_count, 12);
        assert_eq!(entity.summary.duration_ms, 1_500.0);
        assert_eq!(entity.segments.len(), 1);

        store
            .apply_segment_commit("a", "3", 1, 12, 1_500.0, segment(0, "hello!"))
            .unwrap();
        assert_eq!(store.get("a").unwrap().segments[0].text, "hello!");
    }

    #[test]
    fn a_stale_commit_only_merges_its_segment() {
        let mut store = store_with(summary("a", SessionStatus::Running, "5", 0));

        store
            .apply_segment_commit("a", "4", 9, 99, 9_999.0, segment(0, "late"))
            .unwrap();

        let entity = store.get("a").unwrap();
        assert_eq!(entity.summary.segment_count, 0);
        assert_eq!(entity.segments.len(), 1);
        assert_eq!(entity.row_version.as_str(), "5");
        assert_eq!(
            entity.started_at_utc,
            Some(parse_timestamp("2025-12-07T00:00:00.000000+00:00").unwrap())
        );
    }

    #[test]
    fn a_commit_appends_the_next_segment_in_order() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 0));

        store
            .apply_segment_commit("a", "2", 1, 4, 1_000.0, segment(0, "zero"))
            .unwrap();
        store
            .apply_segment_commit("a", "3", 2, 8, 2_000.0, segment(1, "one"))
            .unwrap();
        store
            .apply_segment_commit("a", "4", 3, 12, 3_000.0, segment(2, "two"))
            .unwrap();

        let entity = store.get("a").unwrap();
        assert_eq!(texts(&entity.segments), ["zero", "one", "two"]);
        assert_eq!(entity.summary.segment_count, 3);
    }

    #[test]
    fn a_commit_inserts_an_out_of_order_segment_by_index() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 0));

        store
            .apply_segment_commit("a", "2", 1, 4, 1_000.0, segment(2, "two"))
            .unwrap();
        store
            .apply_segment_commit("a", "3", 2, 8, 2_000.0, segment(0, "zero"))
            .unwrap();
        store
            .apply_segment_commit("a", "4", 3, 12, 3_000.0, segment(1, "one"))
            .unwrap();

        let entity = store.get("a").unwrap();
        assert_eq!(texts(&entity.segments), ["zero", "one", "two"]);
    }

    #[test]
    fn a_commit_replaces_a_segment_with_the_same_index() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 0));

        store
            .apply_segment_commit("a", "2", 1, 5, 1_000.0, segment(1, "draft"))
            .unwrap();
        store
            .apply_segment_commit("a", "3", 1, 5, 1_000.0, segment(1, "final"))
            .unwrap();

        let entity = store.get("a").unwrap();
        assert_eq!(texts(&entity.segments), ["final"]);
        assert_eq!(entity.segments[0].index, 1);
    }

    #[test]
    fn a_newer_summary_keeps_segments_and_refreshes_the_cached_timestamp() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 1));
        store
            .merge_detail(detail(
                summary("a", SessionStatus::Running, "1", 1),
                vec![segment(0, "こんにちは")],
            ))
            .unwrap();

        let mut next = summary("a", SessionStatus::Completed, "2", 1);
        next.started_at = "2025-12-08T09:30:00.000000+00:00".into();
        store.merge_summary(next).unwrap();

        let entity = store.get("a").unwrap();
        assert_eq!(texts(&entity.segments), ["こんにちは"]);
        assert!(entity.segments_loaded);
        assert_eq!(entity.row_version.as_str(), "2");
        assert_eq!(
            entity.started_at_utc,
            Some(parse_timestamp("2025-12-08T09:30:00.000000+00:00").unwrap())
        );
    }

    #[test]
    fn started_at_is_cached_only_when_it_parses() {
        let mut store = SessionStore::new();
        store
            .merge_summary(summary("valid", SessionStatus::Completed, "1", 0))
            .unwrap();
        assert_eq!(
            store.get("valid").unwrap().started_at_utc,
            Some(parse_timestamp("2025-12-07T00:00:00.000000+00:00").unwrap())
        );

        let mut invalid = summary("invalid", SessionStatus::Completed, "1", 0);
        invalid.started_at = "not a timestamp".into();
        store.merge_summary(invalid).unwrap();
        assert_eq!(store.get("invalid").unwrap().started_at_utc, None);
    }

    #[test]
    fn details_and_reconciliation_refresh_the_cached_timestamp() {
        let mut store = store_with(summary("a", SessionStatus::Running, "1", 0));

        let mut page = detail(
            summary("a", SessionStatus::Running, "2", 1),
            vec![segment(0, "text")],
        );
        page.summary.started_at = "2025-12-08T01:02:03.000000+00:00".into();
        store.merge_detail(page).unwrap();
        assert_eq!(
            store.get("a").unwrap().started_at_utc,
            Some(parse_timestamp("2025-12-08T01:02:03.000000+00:00").unwrap())
        );

        let mut replacement = detail(summary("a", SessionStatus::Completed, "3", 1), Vec::new());
        replacement.summary.started_at = "not a timestamp".into();
        assert!(store.reconcile_detail(replacement).unwrap());
        assert_eq!(store.get("a").unwrap().started_at_utc, None);
    }

    #[test]
    fn a_commit_for_an_unknown_session_is_reported() {
        let mut store = SessionStore::new();

        assert_eq!(
            store
                .apply_segment_commit("missing", "1", 1, 1, 1.0, segment(0, "text"))
                .unwrap(),
            SessionEventOutcome::UnknownSession
        );
        assert!(store.is_empty());
    }

    #[test]
    fn deletion_removes_sessions_and_releases_active_ownership() {
        let mut store = SessionStore::new();
        store
            .merge_summary(summary("a", SessionStatus::Running, "1", 0))
            .unwrap();
        store
            .merge_summary(summary("b", SessionStatus::Completed, "1", 0))
            .unwrap();

        store.delete(&["a".to_owned()]);

        assert!(store.get("a").is_none());
        assert_eq!(store.active_session_id(), None);
        assert_eq!(order(&store), ["b"]);
    }

    #[test]
    fn history_pages_establish_the_visible_order() {
        let mut store = SessionStore::new();
        store
            .apply_history_page(
                vec![
                    summary("b", SessionStatus::Completed, "1", 0),
                    summary("a", SessionStatus::Completed, "1", 0),
                ],
                false,
            )
            .unwrap();
        assert_eq!(order(&store), ["b", "a"]);

        store
            .apply_history_page(vec![summary("c", SessionStatus::Completed, "1", 0)], true)
            .unwrap();
        assert_eq!(order(&store), ["b", "a", "c"]);

        store
            .apply_history_page(vec![summary("a", SessionStatus::Completed, "2", 0)], false)
            .unwrap();
        assert_eq!(order(&store), ["a", "b", "c"]);
    }

    #[test]
    fn rename_requires_a_current_version() {
        let mut store = store_with(summary("a", SessionStatus::Completed, "2", 0));

        assert!(!store.rename("a", "1", "stale".into()).unwrap());
        assert!(store.rename("a", "3", "fresh".into()).unwrap());
        assert!(!store.rename("missing", "3", "absent".into()).unwrap());

        let entity = store.get("a").unwrap();
        assert_eq!(entity.summary.title, "fresh");
        assert_eq!(entity.row_version.as_str(), "3");
    }

    #[test]
    fn session_progress_is_clamped_to_one() {
        let mut store = SessionStore::new();
        store
            .merge_summary(summary("a", SessionStatus::Running, "1", 0))
            .unwrap();

        store
            .apply_event(AppEvent::SessionProgress {
                sequence: "1".into(),
                session_id: "a".into(),
                run_id: "run".into(),
                processed_audio_ms: 1_500.0,
                total_audio_ms: Some(1_000.0),
                queued_segments: 0,
            })
            .unwrap();

        assert_eq!(store.progress("a"), Some(1.0));
    }

    #[test]
    fn policies_match_the_interface_rules() {
        for status in [
            SessionStatus::Completed,
            SessionStatus::Stopped,
            SessionStatus::Failed,
            SessionStatus::Abandoned,
            SessionStatus::Paused,
        ] {
            assert!(can_delete(status), "expected deletable: {status:?}");
        }
        for status in [
            SessionStatus::Preparing,
            SessionStatus::Running,
            SessionStatus::Pausing,
            SessionStatus::Stopping,
        ] {
            assert!(!can_delete(status), "expected undeletable: {status:?}");
        }
        assert!(claims_active(SessionStatus::Running));
        assert!(!claims_active(SessionStatus::Completed));
        assert!(releases_active(SessionStatus::Failed));
        assert!(!releases_active(SessionStatus::Preparing));
        assert!(is_live_input(InputKind::Microphone));
        assert!(is_live_input(InputKind::SystemAudio));
        assert!(!is_live_input(InputKind::File));
    }

    #[test]
    fn resume_policy_allows_paused_sessions_and_failed_file_sessions() {
        let mut paused = summary("paused", SessionStatus::Paused, "1", 0);
        paused.input_kind = InputKind::Microphone;
        assert!(can_resume(&entity(paused)));

        let mut failed_file = summary("file", SessionStatus::Failed, "1", 0);
        failed_file.input_kind = InputKind::File;
        assert!(can_resume(&entity(failed_file)));

        let mut failed_live = summary("live", SessionStatus::Failed, "1", 0);
        failed_live.input_kind = InputKind::SystemAudio;
        assert!(!can_resume(&entity(failed_live)));

        let completed = summary("done", SessionStatus::Completed, "1", 0);
        assert!(!can_resume(&entity(completed)));
    }

    fn order(store: &SessionStore) -> Vec<&str> {
        store.order().iter().map(String::as_str).collect()
    }

    fn entity(summary: SessionSummary) -> SessionEntity {
        let started_at_utc = parse_started_at(&summary);
        SessionEntity {
            row_version: DecimalString::parse(&summary.row_version).unwrap(),
            summary,
            segments: Vec::new(),
            segments_loaded: false,
            started_at_utc,
        }
    }
}
