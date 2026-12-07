# RecoGUI

<p align="center">
  <img src="assets/icons/recogui.svg" width="180" alt="RecoGUI app icon">
</p>

RecoGUI transcribes microphone input, desktop audio, and audio files locally on Apple Silicon Macs.

## Requirements

- An Apple Silicon Mac running macOS 15.0 or later
- A Qwen3-ASR GGUF model and its mmproj already present in the same Hugging Face cache snapshot

## Install

1. Download the DMG from [GitHub Releases](https://github.com/ph0ryn/RecoGUI/releases/latest), open it, and drag RecoGUI into Applications.

2. Download a Qwen3-ASR GGUF model and its mmproj to the Hugging Face cache. For example, with the Hugging Face Hub CLI:

   ```sh
   hf download ggml-org/Qwen3-ASR-0.6B-GGUF Qwen3-ASR-0.6B-Q8_0.gguf mmproj-Qwen3-ASR-0.6B-Q8_0.gguf
   ```

   RecoGUI embeds [llama.cpp through `llama-cpp-2`](https://github.com/utilityai/llama-cpp-rs) and performs audio inference with Metal. No separate llama.cpp installation or server is needed. `RECOGUI_LLAMA_SERVER` is no longer used. Audio is passed directly as 16 kHz PCM; inference does not create an HTTP server or audio files.

3. If macOS blocks the first launch, remove the quarantine attribute:

   ```sh
   xattr -dr com.apple.quarantine /Applications/RecoGUI.app
   ```

4. Open RecoGUI, choose the cached GGUF filename, and select microphone, desktop audio, or files as the input.

Each cached GGUF quantization appears as a separate model entry. RecoGUI pairs it with `mmproj-<GGUF filename>` in the same snapshot, or with that snapshot's only Qwen3-ASR projector. Missing or ambiguous projectors produce an error.

## Features

- Transcribe microphone input, Mac-wide desktop audio, or queued audio files.
- Pause and resume sessions without saving the original audio.
- Search, filter, sort, rename, select, and permanently delete transcription history.
- Use the copy button in the transcript pane to copy the full text, or export sessions as timestamped TXT, plain TXT, Markdown, JSON, SRT, or WebVTT.
- Process multiple files in order with a persistent queue.

Audio and transcripts stay local. Microphone and desktop audio are processed in memory and are not recorded as source audio. Desktop audio is captured from the Mac-wide output without adding a virtual output device to System Settings.

## CLI

The release also includes `reco-cli`, an independent interface that shares the Rust application core and SQLite history with the GUI. It can transcribe files, print the full history as JSON, and export one or more sessions in every GUI format. Transcription runs directly through the shared pipeline and store; it does not enter the GUI's persistent queue. The process releases its ASR model and joins the native inference thread after success, failure, or `Ctrl+C`. Cancellation is cooperative: an active Metal call or projector load must return before shutdown can finish.

```sh
alias reco-cli='/Applications/RecoGUI.app/Contents/MacOS/reco-cli'

reco-cli transcribe audio.wav --language Japanese --export srt --output audio.srt
reco-cli history
reco-cli export SESSION_ID --format json --output transcript.json
```

If `--model` is omitted, the CLI uses the saved GUI model selection. Supplying `--model` also updates that saved selection. `history` prints all stored sessions, including their IDs. Supported formats are `txt`, `timestampedTxt`, `markdown`, `json`, `srt`, and `vtt`; exporting multiple session IDs creates a ZIP archive.

The GUI and CLI may run at the same time. Each process owns its own embedded ASR engine and model memory. CLI sessions appear when the GUI regains focus; active sessions are controlled by the interface that started them. Startup recovery marks unfinished sessions on the next launch after all interfaces have closed; recovering a crash while another interface is still running is not supported.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘N` | Start microphone transcription |
| `⌘⇧N` | Select audio files for transcription |
| `⌘F` | Search within the selected transcript |
| `⌘⇧F` | Search all transcription history |
| `⌘S` | Export the selected transcription sessions |
| `⌘⌫` | Open permanent deletion confirmation for the selection |
| `⌘,` | Open settings |

## Current Limitations

- RecoGUI does not download, update, or delete models.
- Existing MLX transcripts remain readable and exportable. Select a GGUF model for new sessions; sessions recorded with MLX cannot be resumed with the GGUF engine.
- Transcripts cannot be edited or imported back into the app.
- Original microphone and desktop audio are not retained.
- Automatic language detection shows `Unknown` when the model does not identify a language; any transcribed text is kept.
- Failed microphone and desktop audio sessions cannot be resumed; completed transcript segments remain available.
- Automatic app updates are not implemented.
- Release builds are ad hoc signed and are not notarized.
- DRM-protected desktop audio may be unavailable or silent.

## Documentation

- [Requirements](docs/requirements.md)
- [Application design](docs/application-design.md)
- [Validation](docs/validation.md)
- [Runtime performance measurements](docs/performance.md)

## Development

The Rust workspace contains the GPUI desktop app (`apps/gpui`, using `gpui-kit`), the standalone CLI (`apps/cli`), and their shared transcription core (`crates/reco-core`).

### Prerequisites

- Rust 1.100 or later, with `rustfmt`, `clippy`, and the `aarch64-apple-darwin` target (set by [`rust-toolchain.toml`](rust-toolchain.toml) when using `rustup`)
- CMake 3.14 or later on PATH
- Xcode or Command Line Tools with Clang/libclang and the macOS SDK

### Set Up and Run

From the repository root:

```sh
git config core.hooksPath .githooks
cargo run -p reco-gui
```

The pre-commit hook checks formatting and whether Cargo can read the workspace manifests.

### Verify and Build

```sh
cargo fmt --all -- --check
cargo check --locked -p reco-core --all-targets
cargo check --locked -p reco-cli --all-targets
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
cargo test --workspace --locked --all-targets --all-features
```

Build a local macOS bundle and DMG without publishing anything:

```sh
bash .github/scripts/build-release.sh
```

The script writes to `target/aarch64-apple-darwin/release/bundle/`, with `RecoGUI.app` in `macos/` and the disk image in `dmg/`. Pass `--app-only` to skip the disk image.
