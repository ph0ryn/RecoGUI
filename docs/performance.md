# モデルを変えないパフォーマンス改善

2026-10-03〜04に、`db1e380` を基準として現行コードを調査・計測した。
モデルの選択、重み、量子化、projector、認識オプション、VADの閾値、SQLiteの永続化設定は変更していない。

## 検証対象と範囲

- Apple M4、4 performance core + 6 efficiency core、24 GB RAM、AC電源。
- フロントエンドは既存のReact、Vitest、jsdomで公開イベントから描画までを測定した。
- native前処理は`aarch64-apple-darwin`のrelease buildを使用した。
- ASRの比較には既存のllama.cpp `b11342`とQwen3-ASR 0.6B Q8_0の検証用キャッシュを使用した。
  cache revisionは`928ab958557df9aa2ef1c93e0e83c7ad0933fae2`で、modelとmmprojは同じsnapshotにある。
- インストール済みアプリは1.3.1、保存済みの選択はQwen3-ASR 1.7B JA MLX 8bitだった。
  現行コードは以前の変更でGGUFに移行済みであり、今回のGGUF計測はそのMLXモデルの速度・品質の検証ではない。
- 本体DB、インストール済みアプリ、モデルキャッシュは変更していない。

以下の時間はこのマシン・入力での結果であり、音声認識全体の高速化率を示すものではない。
jsdomの測定にはブラウザーのlayout・paintは含まれず、実機WebViewの体感速度は別途確認が必要である。

## 実装した改善

### 確定した発言の追加

[session state](<../src/features/sessions/state.ts>)は、発言を追加するたびに既存の全発言をMapへ入れ直し、全件をsortしていた。
単一の発言が既存の末尾より後に届いた場合だけ、配列への追加で処理するようにした。
重複、順不同、古いrowVersionの扱いは既存の照合経路と回帰テストで確認した。

fixtureの作成と結果検証を計測外に置き、同じ確定イベント列を3回ずつ処理した。各ファイルを1 workerで直列に測定した。

| 順次追加する発言数 | 改善前の平均 | 改善後の平均 | 比率 |
| --- | ---: | ---: | ---: |
| 1,000 | 18.29 ms | 0.50 ms | 36.6倍 |
| 5,000 | 462.94 ms | 8.54 ms | 54.2倍 |
| 10,000 | 2,008.65 ms | 31.87 ms | 63.0倍 |

これは全発言を順に追加する合計時間である。immutableな配列コピーは残るため、無制限の件数を線形時間で処理できる実装ではない。

### 長い文字起こしの描画

[履歴一覧の導出](../src/app/useRecoApplication.ts)で結果を保持し、[本文と各発言](../src/features/sessions/transcript.tsx)をmemo化した。
キューや進捗などの更新では、変更されていない本文を再描画しない。新しい発言が追加された場合も既存の発言を再描画しない。
空の本文検索では全発言の小文字化とfilterを省略する。

5,000件の発言を表示し、初期履歴取得を待った後、各イベントを5回warmupして30回測定した。
イベントの購読、Reactの状態更新、DOMへの反映までを計測し、計測後に発言件数も確認した。

| イベント | 改善前の平均 | 改善後の平均 | 改善前/後の中央値 |
| --- | ---: | ---: | ---: |
| キューの更新 | 38.42 ms | 0.34 ms | 37.53 / 0.31 ms |
| 新しい発言の追加 | 44.16 ms | 8.91 ms | 42.18 / 6.81 ms |

発言追加の改善後の相対誤差は約23%で、GCなどによる外れ値がある。平均値だけから実機のフレーム時間を保証しない。
全発言のDOMは保持しているため、検索、コピー、Cmd+Aの選択範囲、スクロールの仕様は維持される。
初期表示や検索時の全件処理は残る。

### Silero ONNXのCPU使用

[`silero.rs`](../crates/reco-core/src/application_core/vad/silero.rs)でintra-op thread数を1にした。
Silero公式の[OnnxWrapper](https://github.com/snakers4/silero-vad/blob/master/src/silero_vad/utils_vad.py)も1 threadを指定している。
ONNX Runtimeの[thread設定](https://onnxruntime.ai/docs/performance/tune-performance/threading.html)を参考に、実グラフで既定設定との比較を行った。

8,192 frame、262.144秒分の固定入力を3回ずつ処理する同一のbenchmark executableを比較した。
既定設定と1 threadの実行順を交互に変えて5組測定した。

| 指標 | 既定設定 | 1 thread |
| --- | ---: | ---: |
| VAD処理時間の中央値 | 612.87 ms | 597.31 ms |
| benchmarkプロセス全体のCPU時間の中央値 | 3.34秒 | 2.48秒 |

CPU時間は`/usr/bin/time -lp`のuser + sysで、VADだけでなく同一のdecode・normalizer・checksum処理も含む。
処理時間の分布には重なりがあり、大幅なVADレイテンシ改善とは判断していない。採用理由はCPU時間の約26%削減である。
VAD確率列と正規化PCMのchecksumは全組で一致した。
さらに実ONNXの96 frame系列で、非zero/zero/変化波形、途中reset、新規Sessionとの確率差が`1e-5`以内であることを回帰テストした。

## 調査して採用しなかった変更

### 推論設定

実アプリと同じf32 WAV、prompt、generation budget、temperature 0、repeat penalty 1で、5.54秒と27.69秒の日本語音声を処理した。
短い検証音声を反復した合成入力であり、実際の講義音声の品質評価ではない。

| 候補 | 観測結果と判断 |
| --- | --- |
| Flash Attentionをautoからonに変更 | 初期探索では短い音声が改善する場合もあったが、長い音声では改善が一貫しなかった。採用しなかった。 |
| 起動時warmupを有効化 | 新規プロセスを各5回、順序を交互に変えて比較した。ready + 初回推論の中央値は1,177 / 1,150 msで、差が小さいため現状を維持した。 |
| prompt cacheを有効化 | 同じ音声を再利用する合成入力では中央値が短い音声756 / 418 ms、長い音声2,298 / 1,635 msになった。異なる音声が続く通常の文字起こしへの効果は未確認で、MLXモデルにも適用できないため採用しなかった。 |
| contextを縮小、推論を並列化、量子化を変更 | 切り詰め、メモリ、出力品質、順序への影響があるため今回の改善には含めなかった。 |

prompt cacheの比較では、日本語指定・自動判定それぞれ4回のwarm実行で本文が一致した。
ただし、llama.cppの[固定版server README](https://github.com/ggml-org/llama.cpp/blob/f1cee9941b0e843ea260bf8dd9a090fbd9711b6a/tools/server/README.md#L587)は、
cacheによるbatch処理の差で出力が非決定的になり得ると説明している。この小さな音声集合だけで認識品質の同一性は保証できない。

### 前処理と永続化

初期計測では65.536秒分のVADが151 ms、1分の正規化が16 kHz monoで9 ms、48 kHz stereoで51 ms、96 kHz 6chで72 msだった。
checksum計算を含む値でも実時間より十分に短く、推論時間を大きく削減できる根拠は得られなかった。
PCMの所有権コピー、VAD tensor allocation、source fingerprint、SQLiteのFULL commitは維持した。
fingerprintの省略や永続化設定の緩和は、変更検出やcommit-before-displayの保証に影響する。

## 再計測

フロントエンド:

```sh
pnpm exec vp test bench --run \
  src/App.bench.tsx src/features/sessions/state.bench.ts \
  --maxWorkers 1 --reporter=json --outputFile=/tmp/recogui-frontend-performance.json
```

現在の Vite+ / Vitest 5 では benchmark は test 内の `bench` fixture で実行し、JSON は test result ごとの `benchmarks` に保存する。上記は再計測の手順であり、この文書の過去の Vitest 4 計測値を更新するものではない。比較時は runner と入力条件も揃える。

native前処理:

```sh
cargo run -p reco-core --locked \
  --release --target aarch64-apple-darwin \
  --example runtime-performance -- \
  --vad-frames 8192 --wav /path/to/input.wav
```

native probeはVAD load、VAD処理、decode、16/48/96 kHzの正規化の時間と出力checksumをJSONで返す。
VADは32 frameのwarmup後に状態をresetし、decodeと正規化は1回のwarmup後に3回測定する。時間にはchecksum処理も含まれる。
変更前との比較では、同じbenchmarkファイルを`db1e380`のcheckoutへコピーし、同じ環境・入力で実行する。
複数の重いbenchmarkを同時に実行しない。rawログはローカルの`performance.local/`に保存し、Gitには含めていない。

ASRとqueueの実モデル検証は[検証手順](validation.md#qwen3-asr-gguf-engine)に従う。
全体のgateは`pnpm verify`と`pnpm build`である。

## 今回の検証結果

- `pnpm verify`が成功した。Rustの通常テストは64件、TypeScriptは78件が通過した。
- 通常gateでignoreされる実モデルASRとqueue結合テストを、それぞれ検証用GGUFで別途実行し、両方が成功した。
  日本語指定、自動判定、repetition penalty、30秒超の分割、unload/reload/shutdown、子プロセス回収、確定本文のDB保存を確認した。
- `pnpm build`が成功し、ローカルのrelease実行ファイルを生成した。
- 変更したMarkdownのrumdl検査が成功した。
- 独立した読み取り専用レビューで、修正が必要な指摘はなかった。

インストール済み1.3.1の操作、MLX 1.7Bでの実モデル比較、実WebViewでのlayout・paint、microphoneとdesktop音声の実機操作は今回未検証である。
merge、push、PR作成、外部公開、インストールは行っていない。
