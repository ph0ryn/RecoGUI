use std::{env, process::Command, time::Duration};

use reco_core::application_core::{
    domain::{SplitReason, VadDiagnostics},
    worker::{AsrEngine, SegmentTranscribeRequest, WorkerTranscriptionConfig},
};

fn child_processes() -> Vec<String> {
    let output = Command::new("pgrep")
        .args(["-P", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires a cached Qwen3-ASR GGUF/mmproj and a Japanese 16 kHz WAV"]
async fn cached_qwen3_model_transcribes_with_forced_and_detected_language() {
    let repo_id = env::var("RECOGUI_TEST_MODEL_REPO").unwrap();
    let revision = env::var("RECOGUI_TEST_MODEL_REVISION").unwrap();
    let file_name = env::var("RECOGUI_TEST_MODEL_FILE").unwrap();
    let audio_path = env::var("RECOGUI_TEST_AUDIO").unwrap();
    let mut audio = hound::WavReader::open(audio_path).unwrap();
    assert_eq!(audio.spec().sample_rate, 16_000);
    assert_eq!(audio.spec().channels, 1);
    let samples: Vec<f32> = audio
        .samples::<i16>()
        .map(|value| value.unwrap() as f32 / 32768.0)
        .collect();
    let initial_children = child_processes();

    let worker = AsrEngine::launch().await.unwrap();
    let models = worker.list_models().await.unwrap().models;
    assert!(models.iter().any(|model| model.repo_id == repo_id
        && model.revision == revision
        && model.file_name == file_name));
    worker
        .load_model(&repo_id, &revision, &file_name)
        .await
        .unwrap();
    assert!(
        worker
            .load_model(&repo_id, &revision, &file_name)
            .await
            .unwrap()
            .reused
    );
    let request = |samples: &[f32], language, repetition_penalty| SegmentTranscribeRequest {
        session_id: "session".into(),
        run_id: "run".into(),
        job_id: "job".into(),
        segment_index: 0,
        start_sample: 0,
        end_sample: samples.len() as u64,
        sample_rate: 16_000,
        split_reason: SplitReason::EndOfInput,
        language,
        vad: VadDiagnostics {
            mean_probability: 0.5,
            peak_probability: 0.5,
            speech_ratio: 0.5,
        },
        options: WorkerTranscriptionConfig {
            generation_tokens_per_second: 20.0,
            max_generation_tokens: 2048,
            min_generation_tokens: 64,
            temperature: 0.0,
            repetition_penalty,
        },
    };
    for (language, repetition_penalty) in [
        (Some("Japanese".into()), None),
        (None, None),
        (Some("Japanese".into()), Some(1.1)),
    ] {
        let result = worker
            .transcribe_segment(&request(&samples, language, repetition_penalty), &samples)
            .await
            .unwrap();
        eprintln!(
            "{}: {} ({} ms)",
            result.language,
            result.text,
            result.diagnostics.model_total_time_ms.unwrap()
        );
        assert!(result.text.contains("テスト"));
        assert_eq!(result.language, "Japanese");
        assert!(result.diagnostics.generation_tokens.unwrap() > 0);
        assert!(!result.text.contains("<asr_text>"));
    }
    let long_samples = samples.repeat(9);
    assert!(long_samples.len() > 30 * 16_000);
    let result = worker
        .transcribe_segment(
            &request(&long_samples, Some("Japanese".into()), None),
            &long_samples,
        )
        .await
        .unwrap();
    assert!(result.text.contains("テスト"));
    let mut limited = request(&samples, Some("Japanese".into()), Some(1.1));
    limited.options.generation_tokens_per_second = 0.01;
    limited.options.min_generation_tokens = 1;
    limited.options.max_generation_tokens = 2;
    let result = worker.transcribe_segment(&limited, &samples).await.unwrap();
    assert_eq!(result.diagnostics.retry_count, 1);
    assert_eq!(result.diagnostics.max_tokens, 2);
    assert!(result.diagnostics.token_limit_reached);

    let mut oversized = request(&samples, None, None);
    oversized.options.min_generation_tokens = 8192;
    oversized.options.max_generation_tokens = 8192;
    assert!(
        worker
            .transcribe_segment(&oversized, &samples)
            .await
            .unwrap_err()
            .to_string()
            .contains("context size")
    );
    let result = worker
        .transcribe_segment(&request(&samples, None, None), &samples)
        .await
        .unwrap();
    assert!(result.text.contains("テスト"), "{}", result.text);

    assert!(worker.unload_model().await.unwrap().unloaded);
    assert!(!worker.unload_model().await.unwrap().unloaded);
    assert!(
        worker
            .transcribe_segment(&request(&samples, None, None), &samples)
            .await
            .is_err()
    );
    assert_eq!(child_processes(), initial_children);
    worker
        .load_model(&repo_id, &revision, &file_name)
        .await
        .unwrap();
    {
        let pending_request = request(&samples, Some("Japanese".into()), None);
        let mut pending = std::pin::pin!(worker.transcribe_segment(&pending_request, &samples));
        std::future::poll_fn(|cx| {
            let _ = std::future::Future::poll(pending.as_mut(), cx);
            std::task::Poll::Ready(())
        })
        .await;
    }
    worker.shutdown().await.unwrap();
    assert_eq!(child_processes(), initial_children);

    let worker = AsrEngine::launch().await.unwrap();
    worker
        .load_model(&repo_id, &revision, &file_name)
        .await
        .unwrap();
    drop(worker);
    tokio::time::timeout(Duration::from_secs(5), async {
        while child_processes() != initial_children {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("embedded ASR must never create a child process");
}

fn write_metadata(path: &std::path::Path, architecture: &str, projector: bool) {
    fn string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }
    let mut bytes = b"GGUF".to_vec();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u64.to_le_bytes()); // No tensors: catalogable, but not loadable.
    bytes.extend_from_slice(&2_u64.to_le_bytes());
    string(&mut bytes, "general.architecture");
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    string(&mut bytes, architecture);
    if projector {
        string(&mut bytes, "clip.audio.projector_type");
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        string(&mut bytes, "qwen3a");
    } else {
        string(&mut bytes, "general.tags");
        bytes.extend_from_slice(&9_u32.to_le_bytes());
        bytes.extend_from_slice(&8_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u64.to_le_bytes());
        string(&mut bytes, "automatic-speech-recognition");
    }
    bytes.resize(bytes.len().next_multiple_of(32), 0);
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn model_loading_uses_embedded_runtime_and_survives_invalid_weights() {
    // Isolate cache/runtime environment from other tests and the user's installed server.
    if std::env::var_os("RECOGUI_TEST_NATIVE_CHILD").is_none() {
        let directory = tempfile::tempdir().unwrap();
        let snapshot = directory
            .path()
            .join("models--test--asr/snapshots/revision");
        std::fs::create_dir_all(&snapshot).unwrap();
        write_metadata(&snapshot.join("model.gguf"), "qwen3vl", false);
        write_metadata(&snapshot.join("mmproj-model.gguf"), "clip", true);
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "model_loading_uses_embedded_runtime_and_survives_invalid_weights",
                "--nocapture",
            ])
            .env("RECOGUI_TEST_NATIVE_CHILD", "1")
            .env("HF_HUB_CACHE", directory.path())
            .env(
                "RECOGUI_LLAMA_SERVER",
                directory.path().join("must-not-run"),
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let engine = AsrEngine::launch().await.unwrap();
    let models = engine.list_models().await.unwrap().models;
    assert_eq!(models.len(), 1);
    for _ in 0..2 {
        let error = engine
            .load_model("test/asr", "revision", "model.gguf")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("GGUF"), "{error}");
        assert!(!engine.unload_model().await.unwrap().unloaded);
        assert!(
            engine
                .transcribe_segment(&invalid_weights_request(), &[0.0; 1600])
                .await
                .unwrap_err()
                .to_string()
                .contains("no ASR model")
        );
    }
    engine.shutdown().await.unwrap();
}

fn invalid_weights_request() -> SegmentTranscribeRequest {
    SegmentTranscribeRequest {
        session_id: "session".into(),
        run_id: "run".into(),
        job_id: "job".into(),
        segment_index: 0,
        start_sample: 0,
        end_sample: 1600,
        sample_rate: 16_000,
        split_reason: SplitReason::EndOfInput,
        language: None,
        vad: VadDiagnostics {
            mean_probability: 0.9,
            peak_probability: 0.9,
            speech_ratio: 1.0,
        },
        options: WorkerTranscriptionConfig {
            generation_tokens_per_second: 20.0,
            max_generation_tokens: 256,
            min_generation_tokens: 64,
            temperature: 0.0,
            repetition_penalty: Some(1.1),
        },
    }
}
