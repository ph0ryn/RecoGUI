# RecoGUI

<!-- rumdl-disable MD033 -->
<p align="center">
  <img src="public/recogui.svg" width="180" alt="RecoGUI app icon">
</p>
<!-- rumdl-enable MD033 -->

RecoGUI is a local Japanese speech-transcription app for Apple Silicon Macs. The Rust application owns sessions, the queue, SQLite history, native audio, VAD, Qwen3-ASR transcription, exports, and shutdown.

## What You Can Do

- Transcribe microphone input, Mac-wide desktop audio, or queued audio files.
- Pause and resume sessions without saving the original audio.
- Search, filter, sort, rename, select, and permanently delete transcription history.
- Export sessions as timestamped TXT, plain TXT, Markdown, JSON, SRT, or WebVTT.
- Process multiple files in order with a persistent queue.

Audio and transcripts stay local. Microphone and desktop audio are processed in memory and are not recorded as source audio. Desktop audio is captured from the Mac-wide output without adding a virtual output device to System Settings.

## Requirements

- An Apple Silicon Mac running macOS 15.0 or later
- A Qwen3-ASR GGUF model and its mmproj already present in the same Hugging Face cache snapshot

RecoGUI itself does not require Python or `uv` at runtime. End users do not need Node.js, pnpm, Rust, or a checkout of this repository.

## Usage

1. Download the latest build from [GitHub Releases](https://github.com/ph0ryn/RecoGUI/releases/latest).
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

### CLI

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
| `⌘A` | Select all visible transcript text when focus is outside an input |
| `⌘S` | Export the selected transcription sessions |
| `⌘⌫` | Open permanent deletion confirmation for the selection |
| `⌘,` | Open settings |

## Current Limitations

- Only Apple Silicon Macs running macOS 15.0 or later are supported.
- RecoGUI does not download, update, or delete models.
- Existing MLX transcripts remain readable and exportable. Select a GGUF model for new sessions; sessions recorded with MLX cannot be resumed with the GGUF engine.
- Transcripts cannot be edited or imported back into the app.
- Original microphone and desktop audio are not retained.
- Automatic language detection shows `Unknown` when the model does not identify a language; any transcribed text is kept.
- Failed microphone and desktop audio sessions cannot be resumed; completed transcript segments remain available.
- Automatic app updates are not implemented.
- Release builds are ad hoc signed and are not notarized.
- DRM-protected desktop audio may be unavailable or silent.

## Development

The commands in this section are for contributors. End users do not need pnpm.

### Prerequisites

- Node.js 24.11 or later in the 24.x LTS line, or Node.js 26 or later
- pnpm 11.10.0
- Rust stable with the `aarch64-apple-darwin` target
- CMake 3.14 or later on PATH
- Xcode or Command Line Tools with Clang/libclang and the macOS SDK

### Set Up and Run

```sh
pnpm install --frozen-lockfile
pnpm dev
```

The development app uses the same Rust ASR engine as a release build. Changes to Rust code require restarting the Tauri application.

Frontend development, builds, tests, lint, formatting, and staged checks use the project-local Vite+ (`vp`); no global installation is required. `pnpm dev` and `pnpm build` still run Tauri, whose frontend hooks invoke Vite+. Formatting, type-aware lint, and staged rules live in [`vite.config.ts`](vite.config.ts). The pre-commit hook keeps Rust formatting and Cargo manifest checks. The separate ESLint naming-convention checks have been removed.

### Verify and Build

```sh
pnpm verify
pnpm build
pnpm exec tauri build --target aarch64-apple-darwin
cargo build --locked -p reco-cli
```

`pnpm build` creates a local build without a distribution bundle. See [`package.json`](package.json) for individual checks.

Rust is a Cargo workspace: `crates/reco-core` owns the shared runtime, `apps/cli` is the standalone CLI, and `src-tauri` contains only desktop adapters. `reco-core` and `reco-cli` have no Tauri or native-dialog dependencies. `pnpm verify` checks each independently before validating every workspace package. Cargo artifacts remain under `src-tauri/target` so Tauri packaging and direct Cargo builds share one output directory.

The desktop app links the Rust library as an `rlib`; standalone `staticlib` and `cdylib` artifacts are not generated.
The ZIP dependency enables only the Deflate backend used by exports and the `time` feature used for ZIP timestamps, avoiding unused codecs and encryption dependencies.

`pnpm verify` checks embedded-runtime loading errors and uses an explicitly installed, test-only native boundary for deterministic CLI/lifecycle tests. Real-model speech and queue tests require cached GGUF/mmproj assets; see [GGUF engine validation](docs/validation.md#qwen3-asr-gguf-engine).

[Branch and pull-request CI](.github/workflows/check.yml) runs these checks, builds the macOS app with its standalone CLI, and checks the bundled CLI against an empty temporary home directory. It does not publish a release. [Release CI](.github/workflows/release.yml) remains restricted to version tags.

Release CI omits Rust dependency caching because it runs only on version tags, which cannot reuse each other's caches. It uses `line-tables-only` debug information for dev/test builds, retaining backtrace file/line information, debug assertions, and overflow checks. Local development keeps full debug information. Cargo compiles and statically links llama.cpp through pinned `llama-cpp-2 = 0.1.160` with Metal and MTMD audio support. Models remain external cache assets; no standalone server is bundled.

## Project Documentation

- [Requirements](docs/requirements.md)
- [Application design](docs/application-design.md)
- [Validation](docs/validation.md)
- [Runtime performance measurements](docs/performance.md)

The original Reco repository is not modified by this project.
