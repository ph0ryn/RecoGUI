use std::{
    collections::HashSet,
    fs,
    future::Future,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use reco_core::application_core::{
    domain::{HistoryQuery, HistorySort, NewQueueItem, QueueItemState, SessionState},
    store::Store,
};
use tempfile::TempDir;

const CLI_TIMEOUT: Duration = Duration::from_secs(30);

struct Fixture {
    _directory: TempDir,
    home: PathBuf,
    cache: PathBuf,
    log: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("home");
        let cache = directory.path().join("huggingface");
        fs::create_dir_all(&home).unwrap();
        let snapshot = cache.join("models--test--Qwen3-ASR/snapshots/abcd");
        fs::create_dir_all(&snapshot).unwrap();
        write_gguf(
            &snapshot.join("model.gguf"),
            &[("general.architecture", "qwen3vl")],
        );
        write_gguf(
            &snapshot.join("mmproj-model.gguf"),
            &[
                ("general.architecture", "clip"),
                ("clip.audio.projector_type", "qwen3a"),
            ],
        );
        let log = directory.path().join("asr-runtime.jsonl");
        Self {
            _directory: directory,
            home,
            cache,
            log,
        }
    }

    fn audio(&self, name: &str) -> PathBuf {
        let path = self._directory.path().join(name);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..1_600 {
            writer.write_sample(0_i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    fn corrupt_audio(&self, name: &str) -> PathBuf {
        let path = self._directory.path().join(name);
        fs::write(&path, b"this is not a WAV file").unwrap();
        path
    }

    fn database(&self) -> PathBuf {
        self.home
            .join("Library/Application Support/com.ph0ryn.recogui/reco.sqlite3")
    }

    fn command(&self, args: &[&Path]) -> Command {
        // Re-exec the integration test to install the deterministic native boundary.
        // The application binary itself never reads fixture-selection variables.
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "cli_fixture_entry", "--nocapture"])
            .env("RECOGUI_CLI_ARGS", serde_json::to_string(args).unwrap())
            .env("HOME", &self.home);
        command
            .env("HF_HUB_CACHE", &self.cache)
            .env("RECOGUI_FIXTURE_LOG", &self.log)
            .env_remove("RECOGUI_FIXTURE_SCENARIO")
            .env_remove("RECOGUI_FIXTURE_RELEASE")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn command_with_fixture(
        &self,
        args: &[&Path],
        scenario: &str,
        release: Option<&Path>,
    ) -> Command {
        let mut command = self.command(args);
        command.env("RECOGUI_FIXTURE_SCENARIO", scenario);
        if let Some(release) = release {
            command.env("RECOGUI_FIXTURE_RELEASE", release);
        }
        command
    }

    fn spawn_with_fixture(&self, args: &[&Path], scenario: &str, release: Option<&Path>) -> Child {
        self.command_with_fixture(args, scenario, release)
            .spawn()
            .unwrap()
    }

    fn run(&self, args: &[&Path]) -> Output {
        self.wait(self.command(args).spawn().unwrap())
    }

    fn wait(&self, mut child: Child) -> Output {
        let started = Instant::now();
        loop {
            match child.try_wait().unwrap() {
                Some(_) => {
                    let mut output = child.wait_with_output().unwrap();
                    let marker = b"RECOGUI_CLI_BEGIN\n";
                    let offset = output
                        .stdout
                        .windows(marker.len())
                        .position(|bytes| bytes == marker)
                        .expect("fixture child must mark CLI output")
                        + marker.len();
                    output.stdout = output.stdout[offset..].to_vec();
                    return output;
                }
                None if started.elapsed() >= CLI_TIMEOUT => {
                    let _ = child.kill();
                    let output = child.wait_with_output().unwrap();
                    panic!(
                        "CLI did not exit within {CLI_TIMEOUT:?}: stdout={} stderr={}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                }
                None => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn wait_for_fixture_starts(&self, expected: usize) {
        let deadline = Instant::now() + CLI_TIMEOUT;
        while Instant::now() < deadline {
            if fixture_start_count(&self.log) >= expected {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "fixture runtime did not start {expected} times within {CLI_TIMEOUT:?}: {}",
            fs::read_to_string(&self.log).unwrap_or_default()
        );
    }
}

#[test]
fn cli_help_contract_is_exposed() {
    assert!(reco_cli::HELP.contains("transcribe"));
    assert!(reco_cli::HELP.contains("export SESSION_ID"));
    assert!(reco_cli::HELP.contains("history"));
    let fixture = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_reco-cli"))
        .arg("--help")
        .env("HOME", &fixture.home)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), reco_cli::HELP);
}

#[test]
fn transcribe_persists_history_exports_json_and_releases_runtime() {
    let fixture = Fixture::new();
    let audio = fixture.audio("input.wav");
    let inline_export = fixture._directory.path().join("inline.json");
    let output = fixture.run(&[
        Path::new("transcribe"),
        &audio,
        Path::new("--model"),
        Path::new("model.gguf"),
        Path::new("--language"),
        Path::new("Japanese"),
        Path::new("--export"),
        Path::new("json"),
        Path::new("--output"),
        &inline_export,
    ]);
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let ids: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    assert_eq!(ids.len(), 1, "CLI prints one session ID per input file");
    assert!(ids[0].contains('-'), "session ID should be UUID-like");
    let exported: serde_json::Value =
        serde_json::from_slice(&fs::read(&inline_export).unwrap()).unwrap();
    assert_eq!(exported["sessionId"], ids[0].as_str());

    let history = fixture.run(&[Path::new("history")]);
    assert!(history.status.success());
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    assert!(
        history
            .as_array()
            .unwrap()
            .iter()
            .any(|session| session["id"] == ids[0])
    );
    assert!(assert_fixture_runtimes_stopped(&fixture.log) >= 1);
}

#[test]
fn cli_history_and_transcribe_can_run_concurrently() {
    let fixture = Fixture::new();
    let gated_audio = fixture.audio("gated.wav");
    let normal_audio = fixture.audio("normal.wav");
    let release = fixture._directory.path().join("release-gated");
    let gated_args = [
        Path::new("transcribe"),
        &gated_audio,
        Path::new("--model"),
        Path::new("model.gguf"),
    ];
    let gated = fixture.spawn_with_fixture(&gated_args, "loadingGated", Some(&release));
    fixture.wait_for_fixture_starts(1);

    let history = fixture.run(&[Path::new("history")]);
    assert!(
        history.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&history.stdout),
        String::from_utf8_lossy(&history.stderr)
    );
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    assert!(history.as_array().unwrap().iter().any(|session| {
        matches!(
            session["status"].as_str(),
            Some("preparing") | Some("running")
        )
    }));

    let normal_args = [
        Path::new("transcribe"),
        &normal_audio,
        Path::new("--model"),
        Path::new("model.gguf"),
    ];
    let normal = fixture.spawn_with_fixture(&normal_args, "normal", None);
    fixture.wait_for_fixture_starts(2);
    let normal_output = fixture.wait(normal);
    assert!(
        normal_output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&normal_output.stdout),
        String::from_utf8_lossy(&normal_output.stderr)
    );
    let normal_id = session_id(&normal_output);

    fs::write(&release, b"ready").unwrap();
    let gated_output = fixture.wait(gated);
    assert!(
        gated_output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&gated_output.stdout),
        String::from_utf8_lossy(&gated_output.stderr)
    );
    let gated_id = session_id(&gated_output);

    let history = fixture.run(&[Path::new("history")]);
    assert!(history.status.success());
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    for id in [normal_id, gated_id] {
        let session = history
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["id"].as_str() == Some(id.as_str()))
            .unwrap_or_else(|| panic!("completed session {id} is missing from history"));
        assert_eq!(session["status"], "completed");
    }
    assert!(assert_fixture_runtimes_stopped(&fixture.log) >= 2);
}

#[test]
fn cli_transcribe_leaves_an_existing_gui_queue_untouched() {
    let fixture = Fixture::new();
    let queued_audio = fixture.audio("gui-queued.wav");
    let item = NewQueueItem {
        item_id: "gui-pending".into(),
        display_name: "gui-queued.wav".into(),
        source_path: queued_audio.to_string_lossy().into_owned(),
        source_fingerprint: "sha256:gui-queued".into(),
    };
    let before = block_on(async {
        let store = Store::open(fixture.database()).unwrap();
        let before = store.enqueue(vec![item]).await.unwrap();
        drop(store);
        before
    });
    assert_eq!(before.items.len(), 1);
    assert_eq!(before.items[0].item_id, "gui-pending");
    assert_eq!(before.items[0].state, QueueItemState::Pending);

    let input = fixture.audio("cli-input.wav");
    let output = fixture.run(&[
        Path::new("transcribe"),
        &input,
        Path::new("--model"),
        Path::new("model.gguf"),
    ]);
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let after = block_on(async {
        let store = Store::open(fixture.database()).unwrap();
        let after = store.queue_snapshot().await.unwrap();
        drop(store);
        after
    });
    assert_eq!(after.items.len(), 1);
    assert_eq!(after.items[0].item_id, "gui-pending");
    assert_eq!(after.items[0].state, QueueItemState::Pending);
    assert_fixture_runtimes_stopped(&fixture.log);
}

#[test]
fn cli_handles_multiple_inputs_saved_models_formats_and_zip_exports() {
    let fixture = Fixture::new();
    let first = fixture.audio("first.wav");
    let second = fixture.audio("second.wav");
    let transcribed = fixture.run(&[
        Path::new("transcribe"),
        &first,
        &second,
        Path::new("--model"),
        Path::new("model.gguf"),
    ]);
    assert!(
        transcribed.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&transcribed.stdout),
        String::from_utf8_lossy(&transcribed.stderr)
    );
    let ids = session_ids(&transcribed);
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);

    let history = fixture.run(&[Path::new("history")]);
    assert!(history.status.success());
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    for id in &ids {
        let session = history
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["id"].as_str() == Some(id.as_str()))
            .unwrap_or_else(|| panic!("session {id} is missing from history"));
        assert_eq!(session["status"], "completed");
    }

    let saved_model_audio = fixture.audio("saved-model.wav");
    let saved_model = fixture.run(&[Path::new("transcribe"), &saved_model_audio]);
    assert!(
        saved_model.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&saved_model.stdout),
        String::from_utf8_lossy(&saved_model.stderr)
    );
    let saved_model_id = session_id(&saved_model);

    for (format, extension) in [
        ("timestampedTxt", "txt"),
        ("markdown", "md"),
        ("srt", "srt"),
        ("vtt", "vtt"),
    ] {
        let destination = fixture._directory.path().join(format!("saved.{extension}"));
        let exported = fixture.run(&[
            Path::new("export"),
            Path::new(&saved_model_id),
            Path::new("--format"),
            Path::new(format),
            Path::new("--output"),
            &destination,
        ]);
        assert!(
            exported.status.success(),
            "format={format} stdout={} stderr={}",
            String::from_utf8_lossy(&exported.stdout),
            String::from_utf8_lossy(&exported.stderr)
        );
        assert!(destination.is_file(), "format={format}");
    }

    let zip_destination = fixture._directory.path().join("sessions.zip");
    let exported = fixture.run(&[
        Path::new("export"),
        Path::new(&ids[0]),
        Path::new(&ids[1]),
        Path::new("--format"),
        Path::new("json"),
        Path::new("--output"),
        &zip_destination,
    ]);
    assert!(exported.status.success());
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip_destination).unwrap()).unwrap();
    let mut exported_ids = HashSet::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.name() == "manifest.json" {
            continue;
        }
        let mut content = String::new();
        entry.read_to_string(&mut content).unwrap();
        let session: serde_json::Value = serde_json::from_str(&content).unwrap();
        exported_ids.insert(session["sessionId"].as_str().unwrap().to_owned());
    }
    assert_eq!(exported_ids, ids.iter().cloned().collect());
    assert!(assert_fixture_runtimes_stopped(&fixture.log) >= 3);
}

#[test]
fn ctrl_c_stops_gated_cli_and_persists_terminal_session() {
    let fixture = Fixture::new();
    let audio = fixture.audio("interrupted.wav");
    let release = fixture._directory.path().join("release-never");
    let args = [
        Path::new("transcribe"),
        &audio,
        Path::new("--model"),
        Path::new("model.gguf"),
    ];
    let child = fixture.spawn_with_fixture(&args, "loadingGated", Some(&release));
    let pid = child.id();
    fixture.wait_for_fixture_starts(1);
    assert!(
        Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
    let output = fixture.wait(child);
    assert!(!output.status.success());
    assert!(assert_fixture_runtimes_stopped(&fixture.log) >= 1);

    let persisted = block_on(async {
        let store = Store::open(fixture.database()).unwrap();
        let persisted = store
            .history(HistoryQuery {
                limit: 100,
                sort: HistorySort::Newest,
                ..HistoryQuery::default()
            })
            .await
            .unwrap();
        drop(store);
        persisted
    });
    assert!(persisted.items.iter().any(|session| {
        matches!(
            session.state,
            SessionState::Stopped | SessionState::Failed | SessionState::Abandoned
        )
    }));

    let history = fixture.run(&[Path::new("history")]);
    assert!(history.status.success());
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    assert!(history.as_array().unwrap().iter().any(|session| {
        matches!(
            session["status"].as_str(),
            Some("stopped") | Some("failed") | Some("abandoned")
        )
    }));
}

#[test]
fn export_writes_requested_format_and_rejects_missing_sessions() {
    let fixture = Fixture::new();
    let audio = fixture.audio("input.wav");
    let transcribed = fixture.run(&[
        Path::new("transcribe"),
        &audio,
        Path::new("--model"),
        Path::new("model.gguf"),
    ]);
    assert!(transcribed.status.success());
    let session_id = String::from_utf8(transcribed.stdout)
        .unwrap()
        .trim()
        .to_owned();
    let destination = fixture._directory.path().join("export.txt");
    let exported = fixture.run(&[
        Path::new("export"),
        Path::new(&session_id),
        Path::new("--format"),
        Path::new("txt"),
        Path::new("--output"),
        &destination,
    ]);
    assert!(
        exported.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&exported.stdout),
        String::from_utf8_lossy(&exported.stderr)
    );
    assert!(destination.is_file());

    let missing_destination = fixture._directory.path().join("missing.json");
    let missing = fixture.run(&[
        Path::new("export"),
        Path::new("missing-session"),
        Path::new("--format"),
        Path::new("json"),
        Path::new("--output"),
        &missing_destination,
    ]);
    assert!(!missing.status.success());
}

#[test]
fn cli_rejects_invalid_options() {
    let fixture = Fixture::new();
    let invalid: &[&[&Path]] = &[
        &[Path::new("unknown")],
        &[Path::new("export"), Path::new("session")],
        &[
            Path::new("export"),
            Path::new("session"),
            Path::new("--format"),
            Path::new("json"),
        ],
        &[
            Path::new("export"),
            Path::new("session"),
            Path::new("--output"),
            Path::new("out.json"),
        ],
    ];
    for args in invalid {
        assert!(!fixture.run(args).status.success(), "args: {args:?}");
    }
}

#[test]
fn corrupt_audio_fails_without_starting_native_runtime() {
    let fixture = Fixture::new();
    let audio = fixture.corrupt_audio("broken.wav");
    let output = fixture.run(&[
        Path::new("transcribe"),
        &audio,
        Path::new("--model"),
        Path::new("model.gguf"),
    ]);
    assert!(!output.status.success());
    assert_fixture_runtimes_stopped(&fixture.log);
}

fn write_gguf(path: &Path, metadata: &[(&str, &str)]) {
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
    fs::write(path, bytes).unwrap();
}

fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

fn session_id(output: &Output) -> String {
    let ids = session_ids(output);
    assert_eq!(ids.len(), 1, "CLI prints one session ID per input file");
    ids.into_iter().next().unwrap()
}

fn session_ids(output: &Output) -> Vec<String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn fixture_start_count(log: &Path) -> usize {
    let Ok(contents) = fs::read_to_string(log) else {
        return 0;
    };
    contents
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|entry| entry["event"] == "start")
        .count()
}

fn assert_fixture_runtimes_stopped(log: &Path) -> usize {
    let Ok(contents) = fs::read_to_string(log) else {
        return 0;
    };
    let entries: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry["event"] == "start")
            .count(),
        entries
            .iter()
            .filter(|entry| entry["event"] == "unload")
            .count(),
        "every native model must be released before CLI exit"
    );
    let mut starts = 0;
    for line in contents.lines() {
        let entry: serde_json::Value = serde_json::from_str(line).unwrap();
        let Some(pid) = entry["pid"].as_u64() else {
            continue;
        };
        starts += 1;
        let status = Command::new("ps")
            .args(["-p", &pid.to_string()])
            .status()
            .unwrap();
        assert!(
            !status.success(),
            "fixture runtime pid {pid} is still running"
        );
    }
    starts
}

#[test]
fn cli_fixture_entry() {
    use reco_core::application_core::worker::test_runtime::{TestRuntimeConfig, install};
    use std::io::Write;
    let Some(arguments) = std::env::var_os("RECOGUI_CLI_ARGS") else {
        return;
    };
    install(TestRuntimeConfig {
        log: std::env::var_os("RECOGUI_FIXTURE_LOG").unwrap().into(),
        scenario: std::env::var("RECOGUI_FIXTURE_SCENARIO").unwrap_or_else(|_| "normal".into()),
        release: std::env::var_os("RECOGUI_FIXTURE_RELEASE").map(PathBuf::from),
    });
    println!("RECOGUI_CLI_BEGIN");
    std::io::stdout().flush().unwrap();
    let args: Vec<PathBuf> = serde_json::from_str(&arguments.to_string_lossy()).unwrap();
    let result = reco_cli::run(args.into_iter().map(PathBuf::into_os_string).collect());
    if let Err(error) = result {
        eprintln!("reco-cli: {error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

#[test]
fn shipped_cli_reports_invalid_native_weights_without_external_server() {
    let fixture = Fixture::new();
    let audio = fixture.audio("invalid-weights.wav");
    let output = Command::new(env!("CARGO_BIN_EXE_reco-cli"))
        .args([
            Path::new("transcribe"),
            &audio,
            Path::new("--model"),
            Path::new("model.gguf"),
        ])
        .env("HOME", &fixture.home)
        .env("HF_HUB_CACHE", &fixture.cache)
        .env("RECOGUI_LLAMA_SERVER", "/nonexistent/must-not-run")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("GGUF"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !fixture.log.exists(),
        "shipped CLI must not install the test backend"
    );
}
