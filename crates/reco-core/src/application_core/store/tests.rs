use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::application_core::domain::{TranscriptionDiagnostics, VadDiagnostics};

fn new_session(id: &str) -> NewSession {
    NewSession {
        session_id: id.into(),
        source_kind: SourceKind::File,
        source_display_name: "sample.wav".into(),
        source_fingerprint: Some("sha256:deadbeef".into()),
        source_path: Some("/private/sample.wav".into()),
        source_device_id: None,
        model: "owner/model".into(),
        model_revision: Some("revision".into()),
        language: None,
        title: "Sample".into(),
        config: json!({"temperature": 0}),
    }
}

fn segment(index: u32, start_sample: u64) -> NewSegment {
    NewSegment {
        index,
        start_sample,
        end_sample: start_sample + 512,
        split_reason: SplitReason::Silence,
        text: "hello".into(),
        raw_text: None,
        language: "English".into(),
        vad: VadDiagnostics {
            mean_probability: 0.5,
            peak_probability: 0.9,
            speech_ratio: 0.75,
        },
        transcription: TranscriptionDiagnostics {
            max_tokens: 64,
            ..TranscriptionDiagnostics::default()
        },
        decode_ms: 12,
        queue_wait_ms: 3,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn live_recording_can_pause_and_drain_during_model_preparation() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    let mut session = new_session("preparing-live");
    session.source_kind = SourceKind::Microphone;
    let created = store.create_session(session).await.unwrap();
    let pausing = store
        .begin_pause("preparing-live", created.row_version)
        .await
        .unwrap();
    let committed = store
        .append_segment("preparing-live", pausing.row_version, segment(0, 0))
        .await
        .unwrap();
    store
        .commit_paused("preparing-live", committed.row_version, 512)
        .await
        .unwrap();
    let snapshot = store
        .session_snapshot("preparing-live", 0, 1)
        .await
        .unwrap();
    assert_eq!(snapshot.state, SessionState::Paused);
    assert_eq!(snapshot.segments[0].text, "hello");
    assert_eq!(snapshot.resume_sample, 512);
}

#[tokio::test(flavor = "current_thread")]
async fn writer_commits_segments_atomically_and_reads_a_snapshot() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    let created = store
        .create_session(new_session("session-one"))
        .await
        .unwrap();
    assert_eq!(created.row_version, 1);

    let running = store.start_running("session-one", 1).await.unwrap();
    let committed = store
        .append_segment("session-one", running.row_version, segment(0, 0))
        .await
        .unwrap();
    assert_eq!(committed.row_version, 3);

    let snapshot = store.session_snapshot("session-one", 0, 500).await.unwrap();
    assert_eq!(snapshot.row_version, 3);
    assert_eq!(snapshot.total_segments, 1);
    assert_eq!(snapshot.segments[0].text, "hello");
    assert!(snapshot.next_segment_offset.is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn stale_cas_and_noncontiguous_segment_leave_the_database_unchanged() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    store
        .create_session(new_session("session-two"))
        .await
        .unwrap();

    let error = store.start_running("session-two", 99).await.unwrap_err();
    assert!(matches!(error, CoreError::StaleVersion { .. }));

    let error = store
        .append_segment("session-two", 1, segment(2, 0))
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::InvalidArgument(_)));
    let snapshot = store.session_snapshot("session-two", 0, 500).await.unwrap();
    assert_eq!(snapshot.row_version, 1);
    assert_eq!(snapshot.total_segments, 0);
}

#[test]
fn rejects_non_v5_database_without_migrating_it() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection.pragma_update(None, "user_version", 4).unwrap();
    connection
        .execute("CREATE TABLE legacy (id INTEGER)", [])
        .unwrap();
    drop(connection);

    assert!(matches!(
        Store::open(path),
        Err(CoreError::UnsupportedSchema {
            found: 4,
            expected: APPLICATION_SCHEMA_VERSION
        })
    ));
}

#[test]
fn rejects_damaged_v5_schema_and_json_without_repairing_them() {
    let directory = tempdir().unwrap();
    let missing_index = directory.path().join("missing-index.sqlite3");
    let connection = Connection::open(&missing_index).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    connection
        .execute("DROP INDEX app_sessions_started_at", [])
        .unwrap();
    drop(connection);
    assert!(matches!(
        Store::open(&missing_index),
        Err(CoreError::InvalidDatabase(_))
    ));
    let connection =
        Connection::open_with_flags(&missing_index, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'app_sessions_started_at'",
                [],
                |row| row.get::<_, u32>(0),
            )
            .unwrap(),
        0
    );

    let invalid_json = directory.path().join("invalid-json.sqlite3");
    let connection = Connection::open(&invalid_json).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    connection
        .execute(
            "UPDATE app_sessions SET config_json = '[]' WHERE session_id = 'session-file'",
            [],
        )
        .unwrap();
    drop(connection);
    assert!(matches!(
        Store::open(&invalid_json),
        Err(CoreError::InvalidDatabase(_))
    ));
    let connection =
        Connection::open_with_flags(&invalid_json, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT config_json FROM app_sessions WHERE session_id = 'session-file'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "[]"
    );
}

#[test]
fn bundled_sqlite_supports_the_schema_fts_table() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("reco.sqlite3");
    let store = Store::open(&path).unwrap();
    drop(store);
    let connection = open_reader(&path).unwrap();
    let result = connection
        .query_row(
            "SELECT count(*) FROM app_session_search WHERE app_session_search MATCH 'sample'",
            [],
            |row| row.get::<_, u32>(0),
        )
        .unwrap();
    assert_eq!(result, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn opens_the_canonical_v5_fixture_without_repairing_its_data() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("fixture.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    let before = fixture_data_signature(&connection);
    drop(connection);

    let store = Store::open(&path).unwrap();
    let resume = store.resume_context("session-paused").await.unwrap();
    assert_eq!(resume.resume_sample, 16_000);
    assert_eq!(resume.next_segment_index, 1);

    let queue = store.queue_snapshot().await.unwrap();
    assert_eq!(queue.revision, 7);
    assert_eq!(queue.items.len(), 2);
    assert_eq!(queue.items[1].state, QueueItemState::Invalid);

    let model = store.selected_model().await.unwrap().unwrap();
    assert_eq!(model.revision, "0123456789abcdef");

    let first = store
        .history(HistoryQuery {
            text: Some("hello".into()),
            states: vec![SessionState::Completed],
            source_kinds: vec![SourceKind::File],
            sort: HistorySort::Longest,
            cursor: None,
            limit: 1,
        })
        .await
        .unwrap();
    assert_eq!(first.items[0].session_id, "session-file");
    assert_eq!(first.items[0].detected_languages, ["Japanese"]);
    assert_eq!(first.items[0].snippet.as_deref(), Some("hello"));
    drop(store);

    let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(fixture_data_signature(&connection), before);
}

#[tokio::test(flavor = "current_thread")]
async fn history_uses_limit_plus_one_and_sort_specific_cursors() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("fixture.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    drop(connection);
    let store = Store::open(path).unwrap();

    let first = store
        .history(HistoryQuery {
            sort: HistorySort::Longest,
            limit: 1,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(first.items[0].session_id, "session-file");
    assert!(matches!(
        first.next_cursor,
        Some(HistoryCursor::Longest { .. })
    ));
    let second = store
        .history(HistoryQuery {
            sort: HistorySort::Longest,
            cursor: first.next_cursor,
            limit: 1,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(second.items[0].session_id, "session-paused");
    assert!(second.next_cursor.is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn queue_mutations_and_history_deletion_reject_stale_versions() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    let queue = store
        .enqueue(vec![NewQueueItem {
            item_id: "queue-one".into(),
            display_name: "queued.wav".into(),
            source_path: "/private/queued.wav".into(),
            source_fingerprint: "sha256:queued".into(),
        }])
        .await
        .unwrap();
    assert!(matches!(
        store
            .remove_queue_item("queue-one", queue.revision - 1)
            .await,
        Err(CoreError::StaleVersion {
            entity: "queue",
            ..
        })
    ));
    let queue = store
        .remove_queue_item("queue-one", queue.revision)
        .await
        .unwrap();
    assert!(matches!(
        store.clear_queue(queue.revision - 1).await,
        Err(CoreError::StaleVersion {
            entity: "queue",
            ..
        })
    ));

    let created = store
        .create_session(new_session("delete-me"))
        .await
        .unwrap();
    let running = store
        .start_running("delete-me", created.row_version)
        .await
        .unwrap();
    let completed = store
        .complete_running("delete-me", running.row_version)
        .await
        .unwrap();
    assert!(matches!(
        store
            .delete_sessions(vec![DeleteSession {
                session_id: "delete-me".into(),
                expected_row_version: completed.row_version - 1,
            }])
            .await,
        Err(CoreError::StaleVersion {
            entity: "session",
            ..
        })
    ));
    assert_eq!(
        store
            .delete_sessions(vec![DeleteSession {
                session_id: "delete-me".into(),
                expected_row_version: completed.row_version,
            }])
            .await
            .unwrap(),
        1
    );
}

#[tokio::test(flavor = "current_thread")]
async fn recovery_preserves_paused_sessions_and_lifecycle_stop_is_always_stopped() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    store
        .create_session(new_session("abandoned"))
        .await
        .unwrap();
    let paused = store.create_session(new_session("paused")).await.unwrap();
    let running = store
        .start_running("paused", paused.row_version)
        .await
        .unwrap();
    let pausing = store
        .begin_pause("paused", running.row_version)
        .await
        .unwrap();
    let paused = store
        .commit_paused("paused", pausing.row_version, 512)
        .await
        .unwrap();
    assert_eq!(store.recover_startup().await.unwrap(), 1);
    assert_eq!(
        store.session_snapshot("paused", 0, 1).await.unwrap().state,
        SessionState::Paused
    );
    let stopped = store
        .complete_lifecycle_stop(
            "paused",
            paused.row_version,
            LifecycleStopReason::SystemSleep,
        )
        .await
        .unwrap();
    assert_eq!(stopped.state, SessionState::Stopped);
}

#[tokio::test(flavor = "current_thread")]
async fn lifecycle_stop_can_claim_a_preparing_session_without_starting_it() {
    let directory = tempdir().unwrap();
    let store = Store::open(directory.path().join("reco.sqlite3")).unwrap();
    let prepared = store
        .create_session(new_session("preparing"))
        .await
        .unwrap();

    let stopping = store
        .begin_stop_preparing("preparing", prepared.row_version)
        .await
        .unwrap();
    assert_eq!(stopping.state, SessionState::Stopping);

    let stopped = store
        .complete_lifecycle_stop(
            "preparing",
            stopping.row_version,
            LifecycleStopReason::AppQuit,
        )
        .await
        .unwrap();
    assert_eq!(stopped.state, SessionState::Stopped);
}

#[tokio::test(flavor = "current_thread")]
async fn persisted_timestamps_are_rfc3339_and_lexically_ordered() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("fixture.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    drop(connection);
    let store = Store::open(path).unwrap();
    store
        .create_session(new_session("new-session"))
        .await
        .unwrap();
    let page = store
        .history(HistoryQuery {
            sort: HistorySort::Newest,
            limit: 100,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    let timestamp = &page.items[0].started_at;
    assert_eq!(page.items[0].session_id, "new-session");
    assert_eq!(timestamp.len(), 32);
    assert_eq!(&timestamp[4..5], "-");
    assert_eq!(&timestamp[10..11], "T");
    assert_eq!(&timestamp[19..20], ".");
    assert_eq!(&timestamp[26..], "+00:00");
    assert!(timestamp.as_str() > "2026-01-03T03:04:05.000000+00:00");
}

fn fixture_data_signature(connection: &Connection) -> (i64, i64, String, String, String) {
    (
        connection
            .query_row("SELECT COUNT(*) FROM app_sessions", [], |row| row.get(0))
            .unwrap(),
        connection
            .query_row("SELECT COUNT(*) FROM app_segments", [], |row| row.get(0))
            .unwrap(),
        connection
            .query_row(
                "SELECT state || ':' || row_version FROM app_sessions WHERE session_id = 'session-paused'",
                [],
                |row| row.get(0),
            )
            .unwrap(),
        connection
            .query_row(
                "SELECT value FROM app_metadata WHERE key = 'selected_model'",
                [],
                |row| row.get(0),
            )
            .unwrap(),
        connection
            .query_row(
                "SELECT group_concat(item_id || ':' || state, ',') FROM (SELECT item_id, state FROM app_queue_items ORDER BY position)",
                [],
                |row| row.get(0),
            )
            .unwrap(),
    )
}
