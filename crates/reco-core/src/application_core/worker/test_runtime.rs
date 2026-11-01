//! Deterministic ASR boundary for integration tests, never selected by the application.
//! Tests must explicitly install it in an isolated process before creating an engine.

use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, OnceLock, atomic::AtomicBool},
    time::Duration,
};

use super::{
    WorkerTranscriptionConfig,
    native_model::{TranscriptionOutput, ensure_open},
};
use crate::application_core::error::CoreError;

#[derive(Clone)]
pub struct TestRuntimeConfig {
    pub log: PathBuf,
    pub scenario: String,
    pub release: Option<PathBuf>,
}

static CONFIG: OnceLock<TestRuntimeConfig> = OnceLock::new();

pub fn install(config: TestRuntimeConfig) {
    assert!(
        CONFIG.set(config).is_ok(),
        "test ASR runtime already installed"
    );
}

pub(super) fn config() -> Option<&'static TestRuntimeConfig> {
    CONFIG.get()
}

pub(super) struct TestModel {
    config: TestRuntimeConfig,
    closed: Arc<AtomicBool>,
}

impl TestModel {
    pub fn load(config: &TestRuntimeConfig, closed: Arc<AtomicBool>) -> Result<Self, CoreError> {
        let model = Self {
            config: config.clone(),
            closed,
        };
        model.record(serde_json::json!({"event": "start", "pid": std::process::id()}))?;
        if model.config.scenario == "loadingGated" {
            model.wait_for_release()?;
        }
        ensure_open(&model.closed)?;
        Ok(model)
    }

    fn record(&self, value: serde_json::Value) -> Result<(), CoreError> {
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.config.log)?;
        log.write_all(format!("{value}\n").as_bytes())?;
        Ok(())
    }

    fn wait_for_release(&self) -> Result<(), CoreError> {
        let release = self
            .config
            .release
            .as_ref()
            .expect("gated runtime requires release path");
        while !release.exists() {
            ensure_open(&self.closed)?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    pub fn generate(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        _options: &WorkerTranscriptionConfig,
        max_tokens: u32,
    ) -> Result<TranscriptionOutput, CoreError> {
        self.record(serde_json::json!({"event": "completion", "samples": samples, "max_tokens": max_tokens}))?;
        if self.config.scenario == "gated" {
            self.wait_for_release()?;
        }
        ensure_open(&self.closed)?;
        Ok(TranscriptionOutput {
            text: "これはテストです。".into(),
            language: language.unwrap_or("Japanese").into(),
            generation_tokens: 8,
            prompt_tokens: 100,
            token_limit_reached: false,
        })
    }
}

impl Drop for TestModel {
    fn drop(&mut self) {
        self.record(serde_json::json!({"event": "unload"}))
            .expect("write ASR cleanup record");
    }
}

// Unit-test fixtures run in their own process: installation never leaks into other tests.
#[cfg(test)]
pub(crate) fn isolate(name: &str) -> bool {
    if std::env::var("RECOGUI_RUNTIME_TEST_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let directory = tempfile::tempdir().unwrap();
    let snapshot = directory
        .path()
        .join("models--test--asr/snapshots/revision");
    std::fs::create_dir_all(&snapshot).unwrap();
    for (file, metadata) in [
        ("model.gguf", vec![("general.architecture", "qwen3vl")]),
        (
            "mmproj-model.gguf",
            vec![
                ("general.architecture", "clip"),
                ("clip.audio.projector_type", "qwen3a"),
            ],
        ),
    ] {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(0_u64.to_le_bytes());
        bytes.extend((metadata.len() as u64 + 1).to_le_bytes());
        for (key, value) in metadata {
            bytes.extend((key.len() as u64).to_le_bytes());
            bytes.extend(key.as_bytes());
            bytes.extend(8_u32.to_le_bytes());
            bytes.extend((value.len() as u64).to_le_bytes());
            bytes.extend(value.as_bytes());
        }
        let key = "general.tags";
        let tag = "automatic-speech-recognition";
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key.as_bytes());
        bytes.extend(9_u32.to_le_bytes());
        bytes.extend(8_u32.to_le_bytes());
        bytes.extend(1_u64.to_le_bytes());
        bytes.extend((tag.len() as u64).to_le_bytes());
        bytes.extend(tag.as_bytes());
        bytes.resize(bytes.len().next_multiple_of(32), 0);
        std::fs::write(snapshot.join(file), bytes).unwrap();
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--include-ignored", "--nocapture"])
        .env("RECOGUI_RUNTIME_TEST_CHILD", name)
        .env("HF_HUB_CACHE", directory.path())
        .env("RECOGUI_TEST_MODEL_REPO", "test/asr")
        .env("RECOGUI_TEST_MODEL_REVISION", "revision")
        .env("RECOGUI_TEST_MODEL_FILE", "model.gguf")
        .env(
            "RECOGUI_FIXTURE_LOG",
            directory.path().join("runtime.jsonl"),
        )
        .env("RECOGUI_FIXTURE_RELEASE", directory.path().join("release"))
        .env(
            "RECOGUI_FIXTURE_SCENARIO",
            if name.contains("pause_drains") {
                "gated"
            } else {
                "normal"
            },
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}
