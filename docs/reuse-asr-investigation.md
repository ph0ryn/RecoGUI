# RE-USEによるノイズ除去とASR精度の比較

2026-11-01に、RecoGUIへ[reuse-rs](https://github.com/altunenes/re-use-rs)を組み込む価値を調べた。
目的は録音の聞きやすさではなく、ノイズ除去によって現在のQwen3-ASRの認識精度が改善するかの確認である。

**今回の結果では、ASR改善を目的とした本体への組み込みを見送る。**
正解付き日本語音声では、雑音が強い条件でノイズ除去後のCERが大幅に悪化した。
手元の実録音には改善らしい出力差もあるが、正解全文がなく、全体の精度向上は確認できなかった。
ノイズ除去の時間・メモリ負担もある。本体、設定、モデル依存関係は変更していない。

## 比較条件

- Apple M4、CPU 10 cores、24 GB RAM。通常のデスクトップ環境で実行した。
- RecoGUIの基準commit: `a39adf5`。
- reuse-rs 0.4.0: `88638f3e137848a50d6aca6906530ed2b2b72acc`。
- NVIDIAのオフラインモデル: `nvidia/NVIDIA-NemotronLabs-RE-USE`、
  revision `31f82f2efad1095034492f236e8dac9239ba713b`。
  重み38,592,940 bytes、SHA-256 `06badaf4029b297f97f7fe48d62990b48d5482608210df577354e0d4e0ed70e1`。
- ノイズ除去: Rust release build、Metal、`Offline::enhance_chunked(samples, 16000, 5.0, 0.5)`。
  1つのモデルをロードして再利用し、最初の1秒でウォームアップした。
- ASR: `unslothai/Qwen3-ASR-1.7B-GGUF@cad2b8497d1541a8b6f9f7ad32e8c6f9c9908da3`、
  `Qwen3-ASR-1.7B-Q8_0.gguf`と同じsnapshotのQ8_0 projector、llama.cpp b11342 / `f1cee9941`。
- Japanese指定、空のsystem context、temperature 0、repeat penalty 1、prompt cache無効、
  context長8,192、parallel 1。生成上限は音声1秒あたり20 tokens、最小64・最大2,048。

音声はFFmpegで16 kHz mono PCM16に変換した。
原音と処理後を同じfloat32 WAV形式でローカルの`/completion`へ渡し、
[本体と同じpromptと生成設定](../crates/reco-core/src/application_core/worker/llama_server.rs)を使用した。
評価順はseed `20261101`で混ぜ、同じserverで逐次実行した。
ノイズ除去とASRを同時実行してGPUを競合させる試験ではない。

入力範囲は両条件で固定した。今回の比較はVADを通さず、最長30秒の音声を直接ASRへ渡した。
したがって、本体のdecode・VAD・queue・保存・再開を通した結合試験ではなく、
ノイズ除去によるASR入力の変化を比較する試験である。

## 正解付き日本語音声のCER

[JSUTの日本語読み上げ音声](https://sites.google.com/site/shinnosuketakamichi/publication/jsut)を使った。
[Hugging Face版](https://huggingface.co/datasets/japanese-asr/ja_asr.jsut_basic5000)の
revision `278db379fc96167ff2293d7abf9ab86976afcd78`、`default/test`の先頭10件を、
結果を見る前に選んだ。単一の女性話者で、合計36.319秒、正規化後の正解は194文字である。

各音声にseed `20261101 + row_idx`の白色Gaussian雑音を加え、クリップ全体のRMSでSNRを合わせた。
10 / 0 / −5 dBには同じ雑音系列を異なる倍率で使用した。
peakが0.95を超える場合は音声と雑音を一緒に縮小する規則とした。
原音を含む4条件、各10件であり、独立した40音源ではない。

CERはNFKC正規化後、空白とUnicodeの句読点・区切り文字を除き、
Levenshtein距離の合計を正解文字数の合計で割った。
漢字・仮名・数字の表記揺れも残るため、意味の正誤だけを測る指標ではない。

| 入力条件 | 原音のCER | RE-USE後のCER | 改善 / 悪化 / 同数の音声数 |
| --- | ---: | ---: | ---: |
| 雑音追加なし | 3.6%（7/194） | 3.6%（7/194） | 0 / 0 / 10 |
| SNR 10 dB | 5.2%（10/194） | 4.6%（9/194） | 1 / 1 / 8 |
| SNR 0 dB | 7.2%（14/194） | 30.4%（59/194） | 0 / 9 / 1 |
| SNR −5 dB | 13.4%（26/194） | 47.4%（92/194） | 0 / 9 / 1 |

10 dBの改善は、全体で1文字だけである。同じ条件に悪化した音声もあり、採用根拠として弱い。
0 dBの1件では、原音で正しく出た「木曜日、停戦会談」が、処理後に「モフリオディ平成会談」へ変わった。
−5 dBでも、原音より処理後の方が誤りが多い例が9件あった。

### 音声指標と認識結果が逆に動いた

既知のclean音声への近さを、DC成分を除いたSI-SDRでも確認した。下表は10件のdB値の算術平均である。
SI-SDRは全体のgain差を無視する音声再構成指標であり、主観的な聞きやすさの評点ではない。

| 雑音条件 | 原音のSI-SDR | RE-USE後のSI-SDR |
| --- | ---: | ---: |
| 10 dB | 10.0 dB | 17.7 dB |
| 0 dB | 0.0 dB | 12.5 dB |
| −5 dB | −5.0 dB | 10.0 dB |

音声再構成の指標は改善したが、同じ入力のASR精度は悪化した。
Qwen3-ASRとの相性や音声の変形が影響した可能性はあるが、原因は特定していない。
[NVIDIAのモデルカード](https://huggingface.co/nvidia/NVIDIA-NemotronLabs-RE-USE)のASR評価はOWSM v3.1を使用しており、
今回のQwen3-ASR GGUF経路の結果を保証するものではない。

## ボイスメモの実録音

手元の3録音から、それぞれ30秒を使用した。
正解全文を人手で作成していないため、CER・改善率・勝敗は付けない。

- 録音Aでは「消費が拡大した」が、処理後に「商品が拡大した」へ変わった。
- 録音Bでは「アダムスミスの幸福論」が「アダムスミスの国富論」へ変わった。
  一方、別の語句には不自然な出力が残った。
- 録音Cでは「経済学です」が「経済」へ変わり、周辺の語句にも差があった。

録音Bは文脈上の改善候補だが、全録音の精度が上がったとは判断できない。
文脈だけで正解を決めたり、改善らしい箇所だけを集計したりしていない。

## 処理コスト

同じ5秒の実録音を、モデルロードと1秒のウォームアップ後に3回処理した。
CPUとMetalは同じMetal feature付きbinaryの別の実行経路である。
推論時間にdecode・保存・モデルロードは含めない。

| 経路 | 5秒音声の処理時間、中央値 | 実時間比 | プロセスの最大RSS |
| --- | ---: | ---: | ---: |
| CPU | 6.17秒 | 1.23 | 4.10 GiB |
| Metal | 2.14秒 | 0.43 | 4.08 GiB |

実時間比は処理時間÷音声時間で、小さいほど速い。
30秒の実録音を5秒窓・50%重複で処理すると、それぞれ29.96 / 29.28 / 29.38秒かかった。
3本合計90秒に88.61秒のノイズ除去が追加される。重複窓のため、5秒1件の倍率をそのまま長い音声へ適用できない。
全43入力235.277秒のノイズ除去時間は170.756秒だった。

RSSはmacOSの`/usr/bin/time -l`で測定したノイズ除去プロセスの値で、ASR serverのメモリは含めない。
重み約39 MBから推論メモリ量を推定してはいけない。
継続運用時のリーク、ライブ入力の遅延、ASRとの並列実行時の競合・総メモリ量は未測定である。

## 確認と限界

- 主比較86リクエストは全て`eos`で完了し、context truncationと空本文は0件だった。
- 全43件のノイズ除去出力について、入力とのsample数の一致と全sampleの有限値を確認した。
- 上流の`tests/offline.rs`を実モデル・Metal指定で実行し、5件成功、skip・ignoreは0件だった。
  長さ、chunkの被覆、対応sample rate、CPU/GPU一致などの確認であり、ASR精度の保証ではない。
- 0 / −5 dBの計4音声について、原音とMetal処理後の8リクエストを再実行し、本文が初回と完全一致した。
- 同じ4音声をCPUでもノイズ除去し、Metalとの最大sample差は`4.03e-7`未満だった。
  CPU処理後のASRも4件全てで原音より文字誤りが増えた。本文はMetalと3件一致し、1件は異なった。
  微小な波形差までASR本文が不変だとは主張しない。
- 公式の`inference.py` / `inference_chunk.py`を確認し、入力に追加のRMS正規化を要求する処理は見当たらなかった。
  NVIDIAのPython実装そのものを実行してRust実装との数値一致を再検証したわけではない。
- 公開音源は10件・194文字・単一話者で、雑音は人工的な白色雑音である。
  残響、実環境の雑音、多人数の重複発話、別のASRモデルに結果を一般化しない。

## 組み込む場合の影響範囲

Rustから16 kHzの`f32`を処理できるため、技術的な接続は可能である。
ただし、前の会話での「3ファイル程度」という見積もりだけでは実装範囲を説明できない。

- [ASR呼び出し](../crates/reco-core/src/application_core/pipeline.rs)の前処理に加え、
  モデルの取得場所・checksum・ロード・解放、停止時の待機、明示エラーを設計する必要がある。
  ASRには既存の[専用thread](../crates/reco-core/src/application_core/worker/engine.rs)がある。
  必要性を確認せず別のworkerやPythonプロセスを追加する理由はない。
- 設定を設けるなら、UI・生成bindings・保存config・Resumeの条件・テストまで変更範囲に含まれる。
  [保存config](../crates/reco-core/src/application_core/config.rs)は`deny_unknown_fields`であり、
  新fieldへの`serde(default)`だけでは旧binaryが新configを読める保証にならない。
- VAD後への挿入では、VADが取りこぼした音声は復元できない。VAD前処理の効果は今回測定していない。
- NVIDIAは重複発話で主話者を残して他話者を抑える設計と明記している。
  会議で全話者の発言を保存したい用途への影響は未検証である。
- 今回のオフライン重みはモデルカード上でOpenMDW-1.1である。
  [配布条件の原文](https://github.com/OpenMDW/OpenMDW/blob/main/1.1/LICENSE.OpenMDW-1.1)を確認し、
  重みを配布する場合はlicenseと適用されるnoticeを保持する必要がある。

現時点ではこれらの実装コストを負担する精度改善の根拠を得られていない。
再検討するなら、実際に困っている雑音付き録音へ人手の正解を付け、現行ASRとの比較を先に行う。
