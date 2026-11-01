use super::*;

struct NoopEventSink;

impl EventSink for NoopEventSink {
    fn emit(&self, _event: api::AppEvent) {}
}

#[tokio::test(flavor = "current_thread")]
async fn shutdown_acknowledgement_waits_for_a_returned_workers_cleanup() {
    for reason in [
        LifecycleStopReason::AppQuit,
        LifecycleStopReason::SystemSleep,
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let database = temporary.path().join("reco.sqlite3");
        let (guard, _) = RuntimeGuard::acquire(database.clone()).await.unwrap();
        guard.share().unwrap();
        let (sender, mut receiver) = mpsc::channel(CORE_CHANNEL_CAPACITY);
        let (pipeline_events, _pipeline_receiver) = mpsc::channel(PIPELINE_EVENT_CAPACITY);
        let (reply, mut response) = oneshot::channel();
        let mut actor = CoreActor {
            store: Store::open(database).unwrap(),
            runtime_guard: Some(guard),
            vad_asset: temporary.path().join("unused-vad.onnx"),
            audio: Arc::new(AudioCaptureManager::default()),
            events: Arc::new(NoopEventSink),
            sender,
            pipeline_events,
            sequence: 0,
            active: None,
            resume_preparation: None,
            queue: QueueRuntime::default(),
            model: ModelRuntime {
                reusable_worker: Some(AsrEngine::launch().await.unwrap()),
                ..ModelRuntime::default()
            },
            exports: HashMap::new(),
            shutdown: Some(ShutdownState { reason, reply }),
        };

        // A natural Finished event returned its worker after shutdown was requested.
        // finish_active checks completion before handle_pipeline schedules that worker's cleanup.
        actor.complete_shutdown_if_idle();
        assert!(matches!(
            response.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        assert!(actor.runtime_guard.is_some());

        actor.release_reusable_worker();
        assert_eq!(actor.model.cleanups, 1);
        actor.complete_shutdown_if_idle();
        assert!(matches!(
            response.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let command = tokio::time::timeout(std::time::Duration::from_secs(2), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(command, CoreCommand::WorkerReleased));
        actor.handle(command).await;
        response.await.unwrap().unwrap();
        assert_eq!(actor.model.cleanups, 0);
        assert_eq!(
            actor.runtime_guard.is_some(),
            matches!(reason, LifecycleStopReason::SystemSleep)
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn early_stop_or_pause_resolves_both_requests_when_source_preparation_fails() {
    for end in [PipelineEnd::UserStop, PipelineEnd::Pause] {
        let temporary = tempfile::tempdir().unwrap();
        let store = Store::open(temporary.path().join("reco.sqlite3")).unwrap();
        let config = pipeline_config_for_model(Some("fixture.gguf".into())).unwrap();
        let created = store
            .create_session(NewSession {
                session_id: "live".into(),
                source_kind: SourceKind::Microphone,
                source_display_name: "Default microphone".into(),
                source_fingerprint: None,
                source_path: None,
                source_device_id: None,
                model: "fixture/model".into(),
                model_revision: Some("revision".into()),
                language: None,
                title: "Live recording".into(),
                config: config.persisted,
            })
            .await
            .unwrap();
        let audio = Arc::new(AudioCaptureManager::default());
        let (sender, _receiver) = mpsc::channel(CORE_CHANNEL_CAPACITY);
        let (pipeline_events, mut pipeline_receiver) = mpsc::channel(PIPELINE_EVENT_CAPACITY);
        let vad_asset = temporary.path().join("missing-vad.onnx");
        let pipeline = spawn_pipeline(
            PipelineSpec {
                session_id: "live".into(),
                run_id: "run".into(),
                model_repo_id: "fixture/model".into(),
                model_revision: "revision".into(),
                model_file_name: "fixture.gguf".into(),
                language: None,
                next_segment_index: 0,
                resume_sample: 0,
                source: PipelineSource::Live {
                    source: CaptureSource::Microphone { device_id: None },
                    token: audio.reserve_start().unwrap(),
                },
                loaded_worker: None,
                vad_asset: vad_asset.clone(),
                vad_config: config.vad,
                transcription_config: config.transcription,
            },
            audio.clone(),
            pipeline_events.clone(),
        );
        let (start_reply, start_response) = oneshot::channel();
        let mut actor = CoreActor {
            store,
            runtime_guard: None,
            vad_asset,
            audio,
            events: Arc::new(NoopEventSink),
            sender,
            pipeline_events,
            sequence: 0,
            active: Some(ActiveSession {
                session_id: "live".into(),
                run_id: "run".into(),
                row_version: created.row_version,
                pipeline,
                resume_sample: 0,
                preparing: true,
                pending_end: None,
                start_reply: Some(start_reply),
                finish_reply: None,
            }),
            resume_preparation: None,
            queue: QueueRuntime::default(),
            model: ModelRuntime::default(),
            exports: HashMap::new(),
            shutdown: None,
        };
        let (finish_reply, finish_response) = oneshot::channel();
        actor
            .finish_session(
                api::SessionMutation {
                    session_id: "live".into(),
                    expected_row_version: created.row_version.to_string(),
                },
                end,
                finish_reply,
            )
            .await;
        let failure =
            tokio::time::timeout(std::time::Duration::from_secs(2), pipeline_receiver.recv())
                .await
                .unwrap()
                .unwrap();
        assert!(matches!(failure, PipelineEvent::Failed { .. }));
        actor.handle_pipeline(failure).await;
        let start_error = start_response.await.unwrap().unwrap_err();
        assert!(matches!(start_error, CoreError::InvalidState { .. }));
        let finish_error = finish_response.await.unwrap().unwrap_err();
        assert!(matches!(finish_error, CoreError::InvalidVadAsset));
        let detail = contract::detail(actor.store.session_snapshot("live", 0, 1).await.unwrap());
        assert!(matches!(detail.summary.status, api::SessionStatus::Failed));
        assert!(actor.active.is_none());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn concurrent_core_does_not_abandon_another_interfaces_session() {
    let temporary = tempfile::tempdir().unwrap();
    let config = ApplicationCoreConfig {
        database_path: temporary.path().join("reco.sqlite3"),
        vad_asset: temporary.path().join("unused-vad.onnx"),
    };
    let first = ApplicationCore::start(config.clone(), Arc::new(NoopEventSink))
        .await
        .unwrap();
    let store = Store::open(&config.database_path).unwrap();
    store
        .create_session(NewSession {
            session_id: "other-interface".into(),
            source_kind: SourceKind::File,
            source_display_name: "audio.wav".into(),
            source_fingerprint: Some("fingerprint".into()),
            source_path: Some("/audio.wav".into()),
            source_device_id: None,
            model: "test/Qwen3-ASR".into(),
            model_revision: Some("abcd".into()),
            language: None,
            title: "other interface".into(),
            config: pipeline_config_for_model(Some("model.gguf".into()))
                .unwrap()
                .persisted,
        })
        .await
        .unwrap();
    let second = ApplicationCore::start(config.clone(), Arc::new(NoopEventSink))
        .await
        .unwrap();
    let session = second
        .history_get(api::HistoryDetailQuery {
            session_id: "other-interface".into(),
            segment_offset: 0,
            segment_limit: 1,
            expected_row_version: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        session.summary.status,
        api::SessionStatus::Preparing
    ));
    let rename = second
        .history_rename(api::HistoryRename {
            session_id: session.summary.id,
            expected_row_version: session.summary.row_version,
            title: "renamed elsewhere".into(),
        })
        .await;
    assert!(matches!(rename, Err(CoreError::InvalidState { .. })));
    second.shutdown().await.unwrap();
    first.shutdown().await.unwrap();
    let next = ApplicationCore::start(config, Arc::new(NoopEventSink))
        .await
        .unwrap();
    let session = next
        .history_get(api::HistoryDetailQuery {
            session_id: "other-interface".into(),
            segment_offset: 0,
            segment_limit: 1,
            expected_row_version: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        session.summary.status,
        api::SessionStatus::Abandoned
    ));
    next.shutdown().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn sleep_keeps_runtime_ownership_until_process_shutdown() {
    let temporary = tempfile::tempdir().unwrap();
    let config = ApplicationCoreConfig {
        database_path: temporary.path().join("reco.sqlite3"),
        vad_asset: temporary.path().join("unused-vad.onnx"),
    };
    let core = ApplicationCore::start(config.clone(), Arc::new(NoopEventSink))
        .await
        .unwrap();
    core.suspend().await.unwrap();
    // Simulate a new session after wake without requiring audio hardware or a model.
    let store = Store::open(&config.database_path).unwrap();
    store
        .create_session(NewSession {
            session_id: "after-wake".into(),
            source_kind: SourceKind::File,
            source_display_name: "audio.wav".into(),
            source_fingerprint: Some("fingerprint".into()),
            source_path: Some("/audio.wav".into()),
            source_device_id: None,
            model: "fixture/model".into(),
            model_revision: Some("revision".into()),
            language: None,
            title: "After wake".into(),
            config: pipeline_config_for_model(Some("fixture.gguf".into()))
                .unwrap()
                .persisted,
        })
        .await
        .unwrap();
    let cli = ApplicationCore::start(config.clone(), Arc::new(NoopEventSink))
        .await
        .unwrap();
    let query = api::HistoryDetailQuery {
        session_id: "after-wake".into(),
        segment_offset: 0,
        segment_limit: 1,
        expected_row_version: None,
    };
    let session = cli.history_get(query.clone()).await.unwrap();
    assert!(matches!(
        session.summary.status,
        api::SessionStatus::Preparing
    ));
    cli.shutdown().await.unwrap();
    core.shutdown().await.unwrap();
    let next = ApplicationCore::start(config, Arc::new(NoopEventSink))
        .await
        .unwrap();
    let recovered = next.history_get(query).await.unwrap();
    assert!(matches!(
        recovered.summary.status,
        api::SessionStatus::Abandoned
    ));
    next.shutdown().await.unwrap();
}

#[test]
fn native_asr_failures_stop_queue_advancement() {
    assert!(is_fatal_core_error(&CoreError::WorkerClosed));
    assert!(is_fatal_core_error(&CoreError::WorkerUnavailable(
        "missing worker".into()
    )));
    assert!(is_fatal_core_error(&CoreError::WorkerExited(
        "signal".into()
    )));
    assert!(!is_fatal_core_error(&CoreError::AudioDecode(
        "bad file".into()
    )));
    assert!(is_fatal_core_error(&CoreError::WorkerResponse {
        code: "transcriptionFailure".into(),
        message: "llama-server failed".into(),
        recoverable: false,
    }));
}

#[tokio::test(flavor = "current_thread")]
async fn old_mlx_history_remains_readable_and_resume_fails_before_audio_capture() {
    let temporary = tempfile::tempdir().unwrap();
    let database_path = temporary.path().join("fixture.sqlite3");
    let connection = rusqlite::Connection::open(&database_path).unwrap();
    connection
        .execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native/schema-v5.sql"
        )))
        .unwrap();
    drop(connection);
    let core = ApplicationCore::start(
        ApplicationCoreConfig {
            database_path,
            vad_asset: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../src-tauri/vad/silero_vad.onnx"),
        },
        Arc::new(NoopEventSink),
    )
    .await
    .unwrap();
    let query = api::HistoryDetailQuery {
        session_id: "session-paused".into(),
        segment_offset: 0,
        segment_limit: 100,
        expected_row_version: None,
    };
    let before = core.history_get(query.clone()).await.unwrap();
    assert_eq!(before.segments[0].text, "pause");
    let rendered = core
        .history_render(api::HistoryRender {
            session_ids: vec!["session-paused".into()],
            format: api::ExportFormat::Txt,
        })
        .await
        .unwrap();
    assert!(rendered.contains("pause"));
    let error = core
        .resume_session(api::SessionMutation {
            session_id: "session-paused".into(),
            expected_row_version: before.summary.row_version.clone(),
        })
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::WorkerUnavailable(ref message)
        if message.contains("used MLX and cannot be resumed with GGUF")));
    let after = core.history_get(query).await.unwrap();
    assert_eq!(after.summary.row_version, before.summary.row_version);
    assert!(matches!(after.summary.status, api::SessionStatus::Paused));
    assert_eq!(after.segments[0].text, before.segments[0].text);
    core.shutdown().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires RECOGUI_TEST_AUDIO: a speech WAV shorter than 30 seconds"]
async fn queued_short_utterances_reach_one_contiguous_asr_request_and_saved_segment() {
    if super::super::worker::test_runtime::isolate(
        "application_core::core::tests::queued_short_utterances_reach_one_contiguous_asr_request_and_saved_segment",
    ) {
        return;
    }
    use crate::application_core::{
        media::NormalizedFileDecoder,
        vad::{SileroOnnx, VadConfig, VadSegmenter},
    };

    let audio_path = PathBuf::from(std::env::var("RECOGUI_TEST_AUDIO").unwrap());
    let log_path = PathBuf::from(std::env::var("RECOGUI_FIXTURE_LOG").unwrap());
    super::super::worker::test_runtime::install(
        super::super::worker::test_runtime::TestRuntimeConfig {
            log: log_path.clone(),
            scenario: std::env::var("RECOGUI_FIXTURE_SCENARIO").unwrap_or_else(|_| "normal".into()),
            release: std::env::var_os("RECOGUI_FIXTURE_RELEASE").map(PathBuf::from),
        },
    );
    let vad_asset =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/vad/silero_vad.onnx");
    let mut decoder = NormalizedFileDecoder::open(&audio_path, None, 0).unwrap();
    let mut vad =
        VadSegmenter::new(SileroOnnx::load(&vad_asset).unwrap(), VadConfig::default()).unwrap();
    let mut pcm = Vec::new();
    let mut utterances = Vec::new();
    while let Some(frame) = decoder.next_frame().unwrap() {
        pcm.extend_from_slice(&frame.samples);
        utterances.extend(vad.process_frame(frame).unwrap());
    }
    utterances.extend(vad.flush(true));
    assert!(
        utterances.len() >= 2,
        "input must contain separate VAD utterances"
    );
    let start = utterances.first().unwrap().start_sample;
    let end = utterances.last().unwrap().end_sample();
    assert!(end - start < 30 * 16_000, "input must fit one ASR request");

    let temporary = tempfile::tempdir().unwrap();
    let core = ApplicationCore::start(
        ApplicationCoreConfig {
            database_path: temporary.path().join("reco.sqlite3"),
            vad_asset,
        },
        Arc::new(NoopEventSink),
    )
    .await
    .unwrap();
    core.model_list().await.unwrap();
    core.model_select(api::ModelReference {
        repo_id: std::env::var("RECOGUI_TEST_MODEL_REPO").unwrap(),
        revision: std::env::var("RECOGUI_TEST_MODEL_REVISION").unwrap(),
        file_name: Some(std::env::var("RECOGUI_TEST_MODEL_FILE").unwrap()),
    })
    .await
    .unwrap();
    core.enqueue_files(vec![audio_path], None).await.unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let history = core
                .history(api::HistoryQuery {
                    cursor: None,
                    query: None,
                    statuses: vec![],
                    input_kinds: vec![],
                    sort: api::HistorySort::Newest,
                    limit: 10,
                })
                .await
                .unwrap();
            if let Some(session) = history.items.into_iter().next()
                && matches!(
                    session.status,
                    api::SessionStatus::Completed | api::SessionStatus::Failed
                )
            {
                break session;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("file transcription did not finish");
    let detail = core
        .history_get(api::HistoryDetailQuery {
            session_id: completed.id,
            segment_offset: 0,
            segment_limit: 100,
            expected_row_version: None,
        })
        .await
        .unwrap();
    core.shutdown().await.unwrap();
    assert!(matches!(completed.status, api::SessionStatus::Completed));
    assert_eq!(
        detail.segments.len(),
        1,
        "short utterances must share one saved segment"
    );
    assert_eq!(detail.segments[0].start_ms, start as f64 / 16.0);
    assert_eq!(detail.segments[0].end_ms, end as f64 / 16.0);

    let records: Vec<serde_json::Value> = std::fs::read_to_string(log_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let requests: Vec<_> = records
        .iter()
        .filter(|row| row["event"] == "completion")
        .collect();
    assert_eq!(
        requests.len(),
        1,
        "short utterances must share one native inference request"
    );
    let actual: Vec<f32> = serde_json::from_value(requests[0]["samples"].clone()).unwrap();
    assert_eq!(
        actual,
        pcm[start as usize..end as usize],
        "ASR must receive the original PCM including gaps"
    );
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires RECOGUI_TEST_AUDIO: a speech WAV longer than 120 seconds"]
async fn grouped_file_pause_drains_and_resume_does_not_repeat_saved_audio() {
    if super::super::worker::test_runtime::isolate(
        "application_core::core::tests::grouped_file_pause_drains_and_resume_does_not_repeat_saved_audio",
    ) {
        return;
    }
    use crate::application_core::media::NormalizedFileDecoder;

    let audio_path = PathBuf::from(std::env::var("RECOGUI_TEST_AUDIO").unwrap());
    let log_path = PathBuf::from(std::env::var("RECOGUI_FIXTURE_LOG").unwrap());
    super::super::worker::test_runtime::install(
        super::super::worker::test_runtime::TestRuntimeConfig {
            log: log_path.clone(),
            scenario: std::env::var("RECOGUI_FIXTURE_SCENARIO").unwrap_or_else(|_| "normal".into()),
            release: std::env::var_os("RECOGUI_FIXTURE_RELEASE").map(PathBuf::from),
        },
    );
    let release = PathBuf::from(std::env::var("RECOGUI_FIXTURE_RELEASE").unwrap());
    assert!(
        !release.exists(),
        "fixture release must not exist initially"
    );
    let temporary = tempfile::tempdir().unwrap();
    let core = ApplicationCore::start(
        ApplicationCoreConfig {
            database_path: temporary.path().join("reco.sqlite3"),
            vad_asset: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../src-tauri/vad/silero_vad.onnx"),
        },
        Arc::new(NoopEventSink),
    )
    .await
    .unwrap();
    core.model_list().await.unwrap();
    core.model_select(api::ModelReference {
        repo_id: std::env::var("RECOGUI_TEST_MODEL_REPO").unwrap(),
        revision: std::env::var("RECOGUI_TEST_MODEL_REVISION").unwrap(),
        file_name: Some(std::env::var("RECOGUI_TEST_MODEL_FILE").unwrap()),
    })
    .await
    .unwrap();
    core.enqueue_files(vec![audio_path.clone()], None)
        .await
        .unwrap();
    let running = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            if log_path.exists()
                && std::fs::read_to_string(&log_path)
                    .unwrap()
                    .lines()
                    .any(|line| {
                        serde_json::from_str::<serde_json::Value>(line).unwrap()["event"]
                            == "completion"
                    })
            {
                let history = core
                    .history(api::HistoryQuery {
                        cursor: None,
                        query: None,
                        statuses: vec![],
                        input_kinds: vec![],
                        sort: api::HistorySort::Newest,
                        limit: 10,
                    })
                    .await
                    .unwrap();
                break history.items.into_iter().next().unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fixture did not receive an ASR request");
    assert!(matches!(running.status, api::SessionStatus::Running));
    let query = api::HistoryDetailQuery {
        session_id: running.id.clone(),
        segment_offset: 0,
        segment_limit: 100,
        expected_row_version: None,
    };
    let paused = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let (paused, ()) = tokio::join!(
            core.pause_session(api::SessionMutation {
                session_id: running.id,
                expected_row_version: running.row_version,
            }),
            async {
                loop {
                    let detail = core.history_get(query.clone()).await.unwrap();
                    if matches!(detail.summary.status, api::SessionStatus::Pausing) {
                        std::fs::write(&release, []).unwrap();
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }
        );
        paused.unwrap()
    })
    .await
    .expect("pause did not drain ASR requests");
    assert!(matches!(paused.summary.status, api::SessionStatus::Paused));
    assert!(!paused.segments.is_empty());
    let saved = paused.segments.clone();
    core.pause_queue().await.unwrap();
    core.resume_session(api::SessionMutation {
        session_id: paused.summary.id,
        expected_row_version: paused.summary.row_version,
    })
    .await
    .unwrap();
    let completed = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let detail = core.history_get(query.clone()).await.unwrap();
            if matches!(
                detail.summary.status,
                api::SessionStatus::Completed | api::SessionStatus::Failed
            ) {
                break detail;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("resumed file did not finish");
    core.shutdown().await.unwrap();
    assert!(matches!(
        completed.summary.status,
        api::SessionStatus::Completed
    ));
    assert!(
        completed.segments.len() > saved.len(),
        "resume must process additional source audio"
    );
    for (before, after) in saved.iter().zip(&completed.segments) {
        assert_eq!(before.start_ms, after.start_ms);
        assert_eq!(before.end_ms, after.end_ms);
        assert_eq!(before.text, after.text);
    }
    for pair in completed.segments.windows(2) {
        assert!(
            pair[0].end_ms <= pair[1].start_ms,
            "saved ranges must not overlap"
        );
    }
    let mut decoder = NormalizedFileDecoder::open(&audio_path, None, 0).unwrap();
    let mut pcm = Vec::new();
    while let Some(frame) = decoder.next_frame().unwrap() {
        pcm.extend(frame.samples);
    }
    let records: Vec<serde_json::Value> = std::fs::read_to_string(log_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let requests: Vec<_> = records
        .iter()
        .filter(|row| row["event"] == "completion")
        .collect();
    assert_eq!(requests.len(), completed.segments.len());
    for (request, segment) in requests.iter().zip(completed.segments) {
        let actual: Vec<f32> = serde_json::from_value(request["samples"].clone()).unwrap();
        let start = (segment.start_ms * 16.0).round() as usize;
        let end = (segment.end_ms * 16.0).round() as usize;
        assert!(actual.len() <= 30 * 16_000);
        assert_eq!(actual, pcm[start..end]);
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires a cached Qwen3-ASR model and a Japanese speech WAV"]
async fn queued_file_reaches_persisted_transcript_with_native_asr() {
    let repo_id = std::env::var("RECOGUI_TEST_MODEL_REPO").unwrap();
    let revision = std::env::var("RECOGUI_TEST_MODEL_REVISION").unwrap();
    let audio_path = PathBuf::from(std::env::var("RECOGUI_TEST_AUDIO").unwrap());
    let temporary = tempfile::tempdir().unwrap();
    let core = ApplicationCore::start(
        ApplicationCoreConfig {
            database_path: temporary.path().join("reco.sqlite3"),
            vad_asset: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../src-tauri/vad/silero_vad.onnx"),
        },
        Arc::new(NoopEventSink),
    )
    .await
    .unwrap();
    let models = core.model_list().await.unwrap();
    assert!(models.models.iter().any(|model| {
        model.reference.repo_id == repo_id && model.reference.revision == revision
    }));
    core.model_select(api::ModelReference {
        repo_id,
        revision,
        file_name: Some(std::env::var("RECOGUI_TEST_MODEL_FILE").unwrap()),
    })
    .await
    .unwrap();
    core.enqueue_files(vec![audio_path], None).await.unwrap();

    let completed = tokio::time::timeout(std::time::Duration::from_secs(120), async {
        loop {
            let history = core
                .history(api::HistoryQuery {
                    cursor: None,
                    query: None,
                    statuses: vec![],
                    input_kinds: vec![],
                    sort: api::HistorySort::Newest,
                    limit: 10,
                })
                .await
                .unwrap();
            if let Some(session) = history.items.into_iter().next()
                && matches!(
                    session.status,
                    api::SessionStatus::Completed | api::SessionStatus::Failed
                )
            {
                break session;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("file transcription did not finish");
    assert!(
        matches!(completed.status, api::SessionStatus::Completed),
        "{completed:?}"
    );
    let detail = core
        .history_get(api::HistoryDetailQuery {
            session_id: completed.id,
            segment_offset: 0,
            segment_limit: 100,
            expected_row_version: None,
        })
        .await
        .unwrap();
    assert!(
        detail
            .segments
            .iter()
            .any(|segment| segment.text.contains("テスト"))
    );
    assert!(
        detail
            .segments
            .iter()
            .all(|segment| segment.language == "Japanese")
    );
    core.shutdown().await.unwrap();
}
