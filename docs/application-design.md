# RecoGUI アプリケーション設計

## 文書の役割

この文書は、Rust をアプリケーション本体と ASR 実行環境にする責務境界と不変条件を定義する。
製品要件は [requirements.md](requirements.md)、検証は [validation.md](validation.md) を正本とする。実装履歴は
Git commit で管理し、恒久的な task/change-log 文書は追加しない。

## システム構成

```mermaid
flowchart LR
  UI["GPUI desktop (gpui-kit)"]
  Bridge["CoreBridge / Tokio"]
  CLI["Standalone Rust CLI"]
  Core["Rust ApplicationCore actor"]
  Store["SQLite writer + read snapshots"]
  Media["Native media pipeline"]
  VAD["Silero VAD (ORT static)"]
  ASR["Rust ASR adapter"]
  Server["Embedded llama.cpp / Metal / GGUF"]
  Cache["Hugging Face cache"]
  Export["Rust export pipeline"]

  UI <-->|"Rust types"| Bridge
  Bridge -->|"ApplicationCore methods"| Core
  Core -->|"EventSink / AppEvent"| Bridge
  CLI <--> Core
  Core --> Store
  Core --> Media
  Media --> VAD
  Core --> ASR
  ASR -->|"16 kHz PCM / MTMD"| Server
  ASR --> Cache
  Server --> Cache
  Core --> Export
  Export --> Store
```

`ApplicationCore` は単一 actor として active session、run ID、queue auto advance、model lease、pipeline、Export、
close/sleep を直列化する。decode、resample、VAD、ASR、Export などの重い処理は actor 外で実行し、
`sessionId + runId + jobId` を付けて結果を戻す。actor は stale run の結果を破棄し、DB commit と event 発行の順序を管理する。

### 責務境界

| コンポーネント | 所有する責務 |
| --- | --- |
| GPUI デスクトップ (`gpui-kit`) | 画面描画、キーボード操作、フォーカス、履歴やキューの表示状態、ネイティブダイアログ、クリップボード、ウィンドウとスリープ通知 |
| `CoreBridge` | デスクトップ用 Tokio ランタイムの所有、`ApplicationCore` の起動、`AppEvent` の GPUI への転送 |
| `reco-cli` | CLI の引数、標準入出力、ファイル文字起こし・履歴・Export のコマンド |
| Rust `ApplicationCore` | session/queue lifecycle、状態 CAS、model lease、pipeline、shutdown、sleep、Export orchestration |
| Rust SQLite store | schema v5 の検証、専用 writer、read snapshot、履歴/検索/queue/model 設定、segment transaction |
| Rust media pipeline | native file decode、microphone/systemAudio capture、normalizer、fingerprint、VAD、bounded ASR queue |
| Rust Qwen3-ASR engine | HF cache/revision/GGUF filename 解決、native model/context の所有と解放、単一 speech segment の transcription |
| Hugging Face cache | 既存 model snapshot/revision の保存場所 |

ASR engine は DB、queue、入力音声の path、VAD asset、Export、UI event を認識しない。Rust の actor が model lease と inference を
管理する。旧 engine/repository/sidecar/file/VAD 層、互換 adapter、fallback、feature flag、dual write は設けない。

## ディレクトリと資産

```text
RecoGUI/
├── Cargo.toml / Cargo.lock      # Rust workspace と依存 version の正本
├── crates/reco-core/src/         # 共通の domain、store、media、actor、ASR、Export
│   └── application_core/
│       ├── core/                # 単一 actor の handle/queue/model/session/lifecycle 等
│       └── store/               # 単一 writer の schema/queue/session/history 等
├── apps/
│   ├── cli/                     # 引数、標準入出力、CLI のパス解決
│   └── gpui/src/                # GPUI の画面と macOS 連携
│       ├── core_bridge.rs       # Tokio ランタイムとイベント経路
│       └── state/               # イベント列、履歴、セッション、キュー、Export の表示状態
├── assets/
│   ├── icons/                   # アプリアイコン
│   └── vad/                     # 同梱する Silero ONNX と LICENSE
└── docs/
```

デスクトップと CLI は `reco-core` に依存し、core はどちらにも依存しない。DTO、`EventSink`、音声取得と Export は core が所有する。
デスクトップと CLI は同じ application ID で DB の位置を解決し、バンドル内の VAD 資産はそれぞれの実行ファイルからの相対パスで参照する。

actor の [core](../crates/reco-core/src/application_core/core/mod.rs) と writer の [store](../crates/reco-core/src/application_core/store/mod.rs) は責務別の private module に分かれるが、actor と writer の数、mailbox、queue claim と segment 保存の transaction 境界は増やさない。`QueueRuntime` と `ModelRuntime` も同じ actor が所有する状態である。

`ApplicationCore::suspend()` は session を drain して停止するが、runtime lock を保持する。`shutdown()` はプロセス終了用であり、戻ってきた model worker の解放と非同期 cleanup を含む停止完了後に lock を解放する。スリープ復帰で処理を自動再開しない。

[`CoreBridge`](../apps/gpui/src/core_bridge.rs) は `ApplicationCore` を Tokio 上で動かし、イベントを GPUI 側へチャネルで渡す。
GPUI の executor では Tokio の I/O やタイマーを直接 poll せず、core の操作は Tokio に委ねる。

履歴 entity cache と query ごとの結果 ID・sort・cursor・取得世代は別に保持する。全文検索の結果集合と全履歴の並び順は backend が決め、取得済み本文で再判定しない。query 変更時は進行中ページ取得を無効化し、focus snapshot の default cursor を検索中の cursor に混ぜない。GUI の active ownership は local snapshot、明示的な開始、local lifecycle event で決め、外部 CLI の running session を履歴や詳細から読んだだけでは取得しない。

詳細をページ取得する際は、同じ row version のページだけをまとめる。未取得ページがある active snapshot を全文取得済みとは扱わない。
pause/stop/resume/rename/delete の CAS に使う version の取得には、本文全体を読み直す必要はない。

ONNX asset の SHA-256 は起動時に検証する。Rust 側の resource から直接読み、Application Support へコピーしない。
ASR ランタイムは静的リンクし、モデルはバンドルせず既存の Hugging Face cache から読む。

## Domain、SQLite、状態遷移

`ApplicationCore` の actor state は active slot、monotonic run ID、queue revision、event sequence、model lease、
pipeline handle、close state を保持する。公開される u64 値（rowVersion、queue revision、event sequence）は decimal string。

SQLite は `rusqlite 0.40.1` bundled SQLite を使用する。専用 writer thread が write connection を一つだけ所有し、
短命 read-only snapshot connection が履歴、検索、Export を読む。WAL、`synchronous=FULL`、foreign keys、busy timeout を
設定する。schema user_version は 5 でなければ拒否し、必須 table/index、保存 JSON、integrity check を検証する。暗黙 migration はしない。

一般化された `set_state` は作らない。状態ごとに期待する遷移元を `WHERE` に指定した CAS メソッドを用い、競合時は stale error を返す。
segment、集計値、検出言語、row version は一 transaction で保存し、commit 成功後にのみ `segment.committed` と snapshot 更新を通知する。
起動時には `preparing/running/pausing/stopping` だけを一 transaction で `abandoned` へ回収し、paused、file failure、queue、選択 model は保持する。

保存する file の path/fingerprint、microphone UID、model repository/revision/GGUF filename、language、`config_json`、checkpoint、segment count は
Resume のためだけに使う。queue claim は item 削除、preparing session 作成、queue revision 更新を一 transaction で行う。

## Native media pipeline

ファイルは Symphonia 0.6.0 で decode する。dialog の対応拡張子は `aac,aif,aiff,caf,flac,m4a,mp3,ogg,wav` だけとし、
container/codec probe を通過した入力を許可する。Rust の `rubato 4.0.0` normalizer を file、microphone、systemAudio で共有し、
16 kHz mono `f32`、512 sample frame へ変換する。ASR queue の容量は 2、segment は最大 60 秒/3,840,000 bytes。

microphone は platform UID を使って Rust が stream を開く。systemAudio は Core Audio Process Tap と private aggregate device を
RAII で所有し、RecoGUI 自身の process を除外する。callback は allocation/blocking/log を行わず SPSC ring へコピーする。
ring overflow、device disconnect、sequence gap、capture failure は session failure とし、sample を捨てて継続しない。

Silero VAD は `ort = 2.0.0-rc.12` の CPU static execution provider を使う。64-frame context、512-frame input、hysteresis、adaptive split、
padding、60 秒上限、flush を Rust へ移植し、既存 fixture と確率誤差 `1e-5` 以内で一致させる。VAD fallback は実装しない。

## ASR engine

Rust の専用 thread が組み込み llama.cpp の model/context と MTMD projector を所有し、Hugging Face cache の repository/revision/GGUF filename と同じ snapshot の mmproj を厳密に解決する。
GGUF の string metadata と ASR tag を読み、decoder は `general.architecture=qwen3vl`、projector は `clip.audio.projector_type=qwen3a` として識別する。
同名の mmproj を優先し、同名がなければ一つだけ存在する projector を使用する。欠損・曖昧な組合せはエラーとする。

`llama-cpp-2 = 0.1.160` を Metal/MTMD 有効で静的リンクする。16 kHz mono `f32` PCM を MTMD へ直接渡し、projector の音声対応と sample rate を検証する。
model とそれを参照する context は `self_cell` で所有し、projector を先に解放する。context は 8,192 positions、batch は 512 とし、各推論前に KV cache を消す。
Qwen の ChatML prompt と language prefill を使い、temperature、repetition penalty、token budget、上限時の一回 retry を維持する。
応答から本文、検出言語、token count、stop reason を取り出し、言語タグが欠けても本文を保持して `Unknown` を返す。

unload は所有 thread 上でモデルを解放する。shutdown は共有 atomic flag でロードと推論を協調中断し、thread の join を待つ。
engine 破棄も flag を立てるが await できないため、pipeline の終了経路は明示的な shutdown を待つ。実行中の Metal 呼び出しや projector のロードが戻るまでは待機する。
同じ queue の model lease は再利用する。旧 MLX session に GGUF filename を補完せず、履歴の表示・Export を維持したまま Resume を拒否する。

## Lifecycle sequence

### Start

1. Rust が source、permission、device/tap、selected model を preflight する。失敗時は row を作らない。
2. writer transaction で `preparing` row を作成する。
3. Rust ASR engine の model load と native source 開始を actor 外で実行する。
4. 両方の成功を検証して CAS で `running` へ移し、`session.upserted` を発行する。

### Segment commit

1. VAD が speech segment を確定し、Rust が segment index と job ID を採番する。
2. bounded queue から Rust ASR engine へ PCM を送る。
3. engine result の session/run/job/index を検証し、順序外または stale response を破棄する。
4. text、language、aggregate、row version を一 transaction で保存し、成功後に `segment.committed` を発行する。

### Pause/Stop

queue auto advance を止め、状態を `pausing`/`stopping` へ CAS してから source 停止、normalizer drain、VAD flush、ASR drain、segment commit を行う。
Pause は checkpoint 付き `paused` を保存後に active slot 解放と model unload を行う。Stop は source が live なら `completed`、file なら `stopped`、
app quit/system sleep は常に `stopped` を保存する。

### Resume、failure、close

Resume は保存 config/model/revision/language/checkpoint/device identity を厳密に使う。旧 run の結果は無視する。ASR engine failure は live を非再開可能 `failed`、
file を最後の commit 位置から retry 可能な `failed` とし、queue auto advance を止める。close は queue 停止、session drain、Export cancel、DB commit、capture release、
ASR engine unload の完了後に native close を許可する。sleep は active session を `systemSleep` stop し、wake 後は再開しない。

## デスクトップの状態同期

デスクトップと core は [公開 Rust 型](../crates/reco-core/src/api_types.rs) を共有する。GPUI は `ApplicationCore` のメソッドで操作を依頼し、
`EventSink` に届く `AppEvent` でセッション、キュー、モデル、Export、終了確認などの状態を更新する。

[`EventBuffer`](../apps/gpui/src/state/events.rs) は snapshot の取得中に届いたイベントを保持する。snapshot 以前のイベントは捨て、
以降の連番を適用する。連番に欠番があれば snapshot を取り直す。古い row version や queue revision で表示状態を巻き戻さない。

全文コピーは `history_render` で保存済みの本文を取得し、GPUI がクリップボードに書き込む。画面に表示しているセグメントの範囲には依存しない。

## Export と resources

Export は Rust の read-only snapshot から生成する。`zip 8.6.0` で複数 session の ZIP を作り、同一 directory の staging に書く。finish、flush、`sync_all` 後に atomic publish し、
cancel/error 時は staging のみ削除する。既存 destination は成功した publish 以外では変更しない。

macOS バンドルの `Contents/MacOS` に `reco-gui` と `reco-cli`、`Contents/Resources/vad` に Silero の ONNX とライセンスを置く。
バンドルのバージョンはルート `Cargo.toml` の `[workspace.package]` に従う。

## 設計変更の gate

protocol、schema、media format、lifecycle、event/command DTO の変更は、requirements、実装、fixture、validation を同じ変更境界で更新する。
旧 protocol の互換経路、共有 DB、dual write、runtime feature flag を追加してはならない。完了時には旧 engine、repository、sidecar、host PCM broker、
汎用 command dispatcher の名称と責務が検索結果に残っていないことを確認する。
