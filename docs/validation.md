# RecoGUI 検証手順

この文書は Rust ApplicationCore 移行後の検証正本である。テスト件数や過去の実行結果は Git/CI に記録し、ここには固定しない。
自動テストは実 DB のコピーまたは一時 DB を使用し、ユーザーの本体 DB は変更しない。

## 必須 gate

repository root で次を順に実行する。

```sh
pnpm verify
pnpm build
```

`pnpm verify` は Rust、TypeScript、生成 bindings、frontend build を検証する。生成 bindings は
`pnpm check:bindings` で tracked file との一致を確認する。変更時は `pnpm generate:bindings` で更新し、手動編集や起動時生成は行わない。Rust の dependency は lockfile と pinned version を使う。

変更範囲を絞る場合は次を使用する。

```sh
pnpm format
pnpm lint
pnpm typecheck
pnpm test
pnpm check:bindings
```

Rust の対象は root `Cargo.toml` の workspace 全 member を正本とする。core/CLI の個別 compile と workspace 全体の検証を `pnpm verify` で行う。Markdown は package に専用設定がない場合、
`nix run nixpkgs/nixpkgs-unstable#rumdl check --fix docs/requirements.md docs/application-design.md docs/validation.md` を使用する。

CI の dev/test debug 情報は `line-tables-only` とする。CI と同じ設定で検証する場合は次を使用する。

```sh
CARGO_PROFILE_DEV_DEBUG=line-tables-only \
CARGO_PROFILE_TEST_DEBUG=line-tables-only \
pnpm verify
```

ファイル名と行番号を含む backtrace、debug assertion、整数 overflow 検査は維持し、release profile とローカル開発の設定は変更しない。
desktop app の library は `rlib` のみを生成する。crate type を変更した場合は生成 bindings と `.app` の build を確認する。

## CI と bundle smoke

[branch push / pull request の CI](../.github/workflows/check.yml) は macOS で `pnpm verify` と配布用 build を実行する。[release CI](../.github/workflows/release.yml) は version tag のみを対象に公開する。両者は同じ [release build script](../.github/scripts/build-release.sh) を使う。

```sh
bash .github/scripts/build-release.sh build --target aarch64-apple-darwin --bundles app --no-sign
```

script は単独 package の `reco-cli` を build し、生成した app の `Contents/MacOS` へ入れ、ad-hoc 署名を検証して DMG を作る。ユーザーのインストール済み app は置き換えない。branch/PR の CI は公開せず、空の一時 HOME で bundle 内の CLI の `history` が空の JSON 配列を返すことも検証する。これは CLI の起動、bundle 相対の VAD resource 解決と一時 DB の作成を確認する smoke であり、実モデルの認識や実機の録音は検証しない。

## Fixture と Store

- schema v5 の新規 fixture と既存 DB のコピーを開き、`user_version=5`、必須 table/index、FTS5、foreign keys、WAL、integrity check を確認する。
- 既存 paused session、file failure、queue、selected model、`config_json`、fingerprint、checkpoint が Rust の read snapshot で保持されることを確認する。
- v5 以外、table/index 欠損、壊れた保存 JSON、integrity failure、重複 segment、segment index の順序逆転、範囲重複を明示エラーにする。
- writer thread が唯一の write connection であること、read-only snapshot が writer を待たず一貫した row version を読むことを確認する。
- 状態ごとの CAS について許可遷移と拒否遷移を網羅する。汎用 `set_state`、暗黙 migration、dual write が存在しないことを検索する。
- segment、集計、検出言語、row version の同一 transaction と commit-before-display を fault injection で確認する。
- queue claim（item delete、preparing session、revision update）、reorder、remove、clear、stale revision、起動時 auto advance=false を確認する。

## Native media、VAD、source

- Symphonia 0.6.0 で `aac,aif,aiff,caf,flac,m4a,mp3,ogg,wav` の corpus を decode する。`.opus` と `.au` は拒否する。
- 16/44.1/48/96 kHz、mono/stereo/multichannel、integer/float PCM、partial EOF を normalizer に通し、常に 16 kHz mono `f32`、512 frame、連続 sample index になることを確認する。
- file/microphone/systemAudio が同じ `rubato 4.0.0` normalizer と fingerprint 規則を共有することを確認する。
- Silero asset の SHA-256、ORT `2.0.0-rc.12` CPU static 実行、zero-frame と segment 境界の golden parity を確認する。probability 誤差は `1e-5` 以内とする。
- 64-frame context、state reset、padding、hysteresis、adaptive split、60 秒/3,840,000 byte 上限、flush を検証する。VAD fallback は存在してはならない。
- file の ASR queue 容量 2 の backpressure、live の文字起こし待ち PCM 上限 180 秒、最後の 512 未満 frame、resampler drain を確認する。live overflow、PCM 欠落、sequence gap、device disconnect は drop せず session failure にする。
- microphone の platform UID 解決、permission 拒否、device 切断、systemAudio の Process Tap/aggregate device probe、RecoGUI 自身の除外、通常 speaker 出力維持、仮想 output device 非追加を実機で確認する。

## Qwen3-ASR GGUF engine

- HF cache の GGUF を filename ごとに列挙し、同じ repository/revision の複数量子化を区別して選択・保存できることを確認する。
- model と mmproj の欠損・曖昧な組合せ、壊れた GGUF weights、音声非対応 projector、context 超過が明示エラーになることを確認する。
- 通常 gate は実際の組み込み runtime で不正 weights の拒否とロード失敗後の再利用を確認する。外部サーバーのパスが無効でも native loader に到達することを確認する。
- CLI の成功、履歴、Export、並行実行、Ctrl+C は test-support feature の native 境界をテスト実行ファイルだけが明示的に install して検証する。配布 CLI に環境変数で偽エンジンを選ぶ経路は設けない。各ロードと解放が釣り合うことを確認する。CLI の通常入力 fixture は無音なので、これを実モデルの音声認識検証とは扱わない。
- `live_empty_stop_pause_and_source_failure_cancel_model_loading` は通常 gate で、モデル準備前の Stop/Pause と source failure が readiness を解放せずに完了し、native 境界の解放を待つことを確認する。
- 発話 PCM の grouping、pause/resume、録音先行と drain は下記の追加テストを使う。各テストは一時 HF metadata cache と native 境界を専用子プロセスに用意し、実モデルや HTTP fixture は使わない。`RECOGUI_TEST_AUDIO` だけ外部入力として指定する。

  ```sh
  # 30 秒未満、独立した発話が 3 つ以上ある WAV
  RECOGUI_TEST_AUDIO=/path/to/short.wav cargo test --locked -p reco-core queued_short_utterances -- --ignored --nocapture
  RECOGUI_TEST_AUDIO=/path/to/short.wav cargo test --locked -p reco-core live_audio_precedes -- --ignored --nocapture
  # 120 秒超の発話 WAV
  RECOGUI_TEST_AUDIO=/path/to/long.wav cargo test --locked -p reco-core grouped_file_pause -- --ignored --nocapture
  ```

  ASR に渡す全サンプル、gap、segment 順序、resume 後の範囲非重複と保存済み本文を確認する。実音声認識の品質は次の実モデルテストで別途確認する。
- 連続 queue の model lease 再利用、Pause/完了/停止後の unload、古い run の結果破棄を確認する。
- 選択 filename が session config の保存と読み取りで変わらず、旧 MLX session に対して Resume が明示エラーになることを確認する。

手元の GGUF/mmproj cache revision と「テスト」を含む 4〜6 秒の日本語 16 kHz mono PCM16 WAV を使う結合確認は、次の環境変数で実行する。

```sh
RECOGUI_LLAMA_SERVER=/nonexistent/must-not-run \
HF_HUB_CACHE=/path/to/huggingface/hub \
RECOGUI_TEST_MODEL_REPO=ggml-org/Qwen3-ASR-0.6B-GGUF \
RECOGUI_TEST_MODEL_REVISION=<revision> \
RECOGUI_TEST_MODEL_FILE=Qwen3-ASR-0.6B-Q8_0.gguf \
RECOGUI_TEST_AUDIO=/path/to/16khz.wav \
cargo test -p reco-core --test native_asr -- --ignored --nocapture --test-threads=1
```

日本語指定、自動判定、repetition penalty 指定と 30 秒超の音声を処理し、本文・検出言語・生成診断を検証する。
unload、reload、処理待ち推論の shutdown と engine 破棄を確認する。ASR 用の子プロセスは起動しない。
同じ環境変数で `cargo test -p reco-core queued_file_reaches_persisted_transcript_with_native_asr -- --ignored --nocapture`
を実行すると、一時 DB と実ファイルを使い、queue から履歴の確定 segment まで確認できる。

## パフォーマンスの再計測

モデルを維持した性能改善は、[計測結果と制約](performance.md)に従って比較する。
フロントエンドの描画時間、native前処理の処理時間・CPU使用、実モデルの認識時間を分けて扱う。
benchmarkの実行は通常のテストgateに含めず、変更前後で同じ入力と実行条件を使用する。

```sh
pnpm exec vp test bench --run src/App.bench.tsx src/features/sessions/state.bench.ts --maxWorkers 1
cargo run -p reco-core --locked --release \
  --target aarch64-apple-darwin --example runtime-performance -- \
  --vad-frames 8192 --wav /path/to/input.wav
```

## ApplicationCore と lifecycle

- start/pause/resume/stop、queue auto advance、model select、Export、close、sleep を同時実行し、actor の直列化と active slot 一件を確認する。
- preflight 失敗時に row を作らないこと、preparing 保存後は live source の開始時点で録音中を通知し、ASR engine/source 両方成功時だけ running になることを確認する。モデル準備中も録音を停止・一時停止でき、待機・録音中・drain 中の状態を UI が表示することを確認する。
- 古い run/job の ASR engine result、遅延した source callback、重複 event、sequence gap を破棄または snapshot 再取得し、表示が巻き戻らないことを確認する。
- Pause の固定 drain 順序、checkpoint 付き paused、Stop の live=file 別 terminal state、systemSleep/appQuit の stopped、wake 後 auto resume 無しを確認する。
- 明示 pause のみ Resume 可能、保存 model/revision/config/device/fingerprint を厳密に使用、fallback 無し、live failed は非再開、file failed は checkpoint retry 可能であることを確認する。
- native ASR thread failure、internal validation failure、または DB failure では queue 自動進行を停止し、認識 failure では invalid item を残して後続へ進むことを確認する。
- close は queue 停止、session drain、Export cancel、DB commit、capture 解放、ASR engine unload 後だけ native close を許可する。

## Typed frontend contract

- `tauri-specta 2.0.0-rc.25`、`specta 2.0.0-rc.25`、`specta-typescript 0.0.12` の生成結果と `--check` が一致することを確認する。
- 公開 command が allowlist に列挙したものだけであること、旧汎用 dispatcher、手書き wire DTO、unknown payload、manual status cast、path-token cache が無いことを検索する。
- `app://event` の discriminated union（session.upserted、segment.committed、session.progress、sessions.deleted、queue.changed、model.changed、export.progress、
  export.finished、close events、notification.error）を型検査する。React は購読→snapshot→buffer 適用の順序を守り、sequence gap で再取得する。
- `rowVersion`、queue revision、event sequence が decimal string、UI timestamp が milliseconds であることを確認する。source badge、履歴 filter/search、keyboard、focus、reduced motion を確認する。

## Export

- TXT、timestamp 無し TXT、Markdown、JSON、SRT、WebVTT の単一 session 出力を golden fixture と比較する。
- 複数 session の ZIP（各指定形式 + `manifest.json`）を `zip 8.6.0` で生成し、順序、encoding、manifest、既存 destination 非変更を確認する。
- staging への書込、finish/flush/`sync_all`、同一 directory からの atomic publish、cancel/error 時の staging cleanup を fault injection する。
- Export 中に session commit、削除、close が競合しても read-only snapshot が一貫し、cancel 後に destination が破壊されないことを確認する。

## Release / 実機確認

1. `pnpm exec tauri build --target aarch64-apple-darwin` で `.app` を生成し、Finder 起動、macOS 15.0 以降、Apple Silicon で確認する。
2. bundle に ONNX asset が含まれ、MLX、外部 ASR 実行ファイルやモデルが同梱されていないことを確認する。
3. `otool -L` で非 system の ONNX runtime dylib が無いこと、Rust resource の SHA-256 が期待値と一致することを確認する。
4. 組み込み Metal engine で model load/inference が進み、ready/error が通知されること、終了時に native thread とモデルを解放することを確認する。
5. 実機で file、microphone、Mac 全体の desktop audio、permission 拒否、device 切断、output device 変更、ASR engine failure、sleep、quit、全 Export 形式を確認する。
6. 既存 DB の integrity、session/segment 数、paused context をコピー同士で比較する。本体 DB には migration を適用しない。

## 完了時の検索 gate

旧 engine/repository/sidecar/host PCM broker、汎用 command dispatcher、動的 payload、旧 archive 名、旧 capture event、旧 CLI audio FD、
MLX dependency、interpreter、旧 wire protocol が、実装・bundle metadata に残っていないことを検索で確認する。
ASR の外部プロセスや推論用の待受 HTTP server が存在しないことを確認する。互換性テストの旧 MLX データは保持する。

最後に `git status --short --branch` を実行し、作業ツリーを clean にする。merge、push、PR、公開は別途承認を得るまで行わない。
