# 講義音声のVADと誤変換の比較

2026-10-04に、`81a4976`を基準としてApple M4 / 24 GBで調査した。
74分38秒の日本語講義音源を使い、VADの速度と分割、ASRの文脈不足を別々に比較した。
アプリの既定設定や保存済みの本文を変更する実験ではない。

## 保存された文字起こしで確認した問題

マイク録音の履歴に、経済学の講義として不自然な固有語・専門語の出力があった。
同じ専門語が一つの区間では正しく、次の区間では別の語になる例もある。
表示用の`text`と`raw_text`が一致しており、表示時の変換ではなくASRの出力だった。

該当する履歴の489区間は、中央値3.456秒、90パーセンタイル12.192秒だった。
一方、18〜26秒の区間にも不自然な語があり、短い分割だけで全ての誤りを説明できない。
履歴のモデルは日本語向けMLX版1.7Bで、言語はJapaneseだった。
音源ファイルとの完全な時刻対応は確認していない。

今回のASR実験は、現在選択されているキャッシュの
`unslothai/Qwen3-ASR-1.7B-GGUF@cad2b8497d1541a8b6f9f7ad32e8c6f9c9908da3`、
`Qwen3-ASR-1.7B-Q8_0.gguf`と同じsnapshotのQ8_0 projectorを使った。
llama.cppは`b11342`、temperatureは0、repeat penaltyは1、prompt cacheは無効とした。
旧MLXモデルとの精度・速度比較ではない。

## VADの比較

### 共通条件

本体の`NormalizedFileDecoder`でAACをdecodeし、rubatoで16 kHz mono f32へ正規化した。
出力は71,648,256 samples、139,938個の512-sample frameだった。
同じPCMを全候補へ渡し、TEN・WebRTC・FireRedには同じ規則で16 bit PCMへ変換した。
Sileroは現在同梱しているv6系列のONNXを使用した。

- TEN VAD: `22a3bcd4509d0faaa8eef4881e8af5f39c178950`、macOS arm64 framework、256-sample hop。
- FireRedVAD: `c30ec49e8cc69642b0ee65362eba11b9d11c6e54`、Stream-VADを公式のpacked-cache方式でONNXへexport、160-sample hop。
- WebRTC: `webrtcvad-wheels 2.0.14.post1`、mode 2、160-sample hop。
- Python 3.11.16、NumPy 2.4.6、ONNX Runtime 1.30.0、ORT CPU 1 thread。

候補側の区間検出postprocessorを通さず、生の確率を本体の32 ms境界へ因果的に整列した。
各境界で完了済みの最新frameを採用し、FireRedの25 ms分析窓による初期遅延も含めた。
同じ`VadSegmenter`、start 0.5 / end 0.35 / silence 800 ms / pad 160 msで区間を作った。
WebRTCだけは確率ではなく0/1判定であり、内部のhangoverも含む。

### 講義全体の結果

| 候補 | Python経路の処理時間 | 実時間倍率 | 区間数 | 区間長の中央値 |
| --- | ---: | ---: | ---: | ---: |
| Silero | 18.65秒 | 約240倍 | 704 | 3.392秒 |
| TEN VAD | 58.66秒 | 約76倍 | 458 | 5.616秒 |
| FireRedVAD Stream | 216.43秒 | 約21倍 | 631 | 3.872秒 |
| WebRTC mode 2 | 0.95秒 | 約4,714倍 | 730 | 3.456秒 |

ロード・decode・リサンプリング・結果のJSON保存は処理時間に含めていない。
Pythonのループと各bindingを含む1回の測定であり、Rustへ統合した後の速度を保証しない。
実装方式とhop数も違うため、モデル演算量だけの比較ではない。
本体のRust Silero推論は18.37秒、区間処理は89 msだった。
Python Sileroと本体の確率差の最大値は`2.98e-8`で、入力・状態の対応を確認した。

全候補を同じ800 msの無音設定へ通すと、区間末尾のpaddingから発行までの遅延は中央値640 msだった。
TENの10/16 ms判定だけでこの800 msの待ちがなくなるわけではない。

### 正解ラベル付き公開音源

[TENの公開testset](https://github.com/TEN-framework/ten-vad/tree/22a3bcd4509d0faaa8eef4881e8af5f39c178950/testset)全30ファイル、計262.316秒でも比較した。
共通10 msの中点で正解区間を評価し、閾値0.5、閾値調整なしで集計した。
FireRedは25 ms分析窓の因果遅延を反映するため、確率列の先頭へ2個のゼロframeを追加した。
各モデルの遅延を取り除くための追加shiftは行っていない。

| 候補 | F1 | 音声の取りこぼし率 | 非音声の誤検出率 |
| --- | ---: | ---: | ---: |
| Silero | 93.82% | 6.18% | 18.73% |
| TEN VAD | 93.10% | 7.89% | 17.53% |
| FireRedVAD Stream | 91.99% | 11.22% | 12.88% |
| WebRTC mode 2 | 89.72% | 5.41% | 49.38% |

この小規模な公開集合で、全指標を改善する置き換えは見つからなかった。
日本語講義の正解境界は未作成であり、この表は講義音声の精度順位ではない。
この表はオフラインのframe分類評価であり、ライブの区間発行遅延の順位でもない。
TEN公式のPR曲線は旧Silero v5と比較し、TENを1 hop shiftしているため、この表とは条件が違う。
FireRed公式の97.57% F1も[別の非ストリーミング評価](https://github.com/FireRedTeam/FireRedVAD)である。

### 配布時の条件

[FireRedVAD](https://github.com/FireRedTeam/FireRedVAD)はApache-2.0で、ONNX・Rust例がある。
ただし、fbank・CMVN・DFSMN cacheの組み込みが必要になる。
[TEN VADのLICENSE](https://github.com/TEN-framework/ten-vad/blob/22a3bcd4509d0faaa8eef4881e8af5f39c178950/LICENSE)にはApache-2.0に追加条件がある。
モデルを替える判断には、配布条件と実機での認識改善の確認が必要である。

## ASR側の比較

現行の[segmenter](../crates/reco-core/src/application_core/vad/segmenter.rs)は800 msの無音で区間を確定する。
[ASR engine](../crates/reco-core/src/application_core/worker/engine.rs)は30秒を超えた区間をさらに30秒ごとに分け、
[llama-server prompt](https://github.com/ph0ryn/RecoGUI/blob/34f461c/crates/reco-core/src/application_core/worker/llama_server.rs)は空のsystem messageで、前区間の本文を渡さない。

冒頭180秒を同じQwenモデルで比較した。
日本語指定と分割を分けて試し、次の差を確認した。
Autoの再測定は`asr-native-auto-180.json`へ保存し、29件の最終終了時刻が180.000秒であることを確認した。

| 条件 | 観測した結果 |
| --- | --- |
| 現行の短い区間・Japanese | 数秒の区間で「地形」「微分」「権謀」など、話題に合わない出力が残った。 |
| 現行の短い区間・Auto | 上記に加え、中国語・広東語への誤判定があった。 |
| 連続30秒・Japanese | 「啓蒙」「身分」といった出力に変わり、前後の文もつながった。一部の誤変換は残った。 |
| 連続30秒・Auto | 同じ冒頭では全区間がJapaneseになった。分割変更だけでも言語誤判定が減った。 |
| 短い区間・Japanese・語彙context | 専門語が改善する一方、5区間でヒント全文を音声の本文として出力した。単独で採用できない。 |
| 連続30秒・Japanese・語彙context | 冒頭ではヒント全文の混入がなく、残っていた「権謀」も「啓蒙」に変わった。 |
| TEN VAD・Japanese | 「身分」へ変わる箇所があったが、「蛍光質素」「権謀」などの出力が残った。 |
| FireRedVAD Stream・Japanese | 「身分」へ変わる箇所があったが、「テーブルハウス」「権謀」などの出力が残った。 |

[Qwen公式のcontext](https://github.com/QwenLM/Qwen3-ASR/blob/main/qwen_asr/inference/qwen3_asr.py)はsystem messageへ入る。
専門語のヒントには使えるが、音声にない内容の出力を防ぐ保証はない。
今回の語彙は同じ音源の別条件の出力を見て選んだもので、独立した未知音源での検証ではない。
正解の全文・CERはまだ作っておらず、上の表は特定箇所の出力差を示す。

後半の2,460〜2,550秒も、30秒区間・日本語指定で追加比較した。
contextなしでは「合理主義」「生産契約」、専門語のcontextありでは「功利主義」「予算制約」に変わった。
一方、「開拓」などの不自然な語は残った。30秒へまとめても、専門語の精度を別に扱う必要がある。
このcontextも同じ講義の出力から選んだ語彙であり、未知音源への一般化を示す試験ではない。

無音待ちを2,000 msへ変えるだけの試験でも文のつながりは改善したが、
30秒を少し超えた区間がASR側で分割され、16 msや832 msの末尾だけを再認識する例があった。
その断片で不自然な出力が起きるため、無音待ちだけの変更では不十分である。
target 25秒 / max 30秒を組み合わせた実験では、全体の区間数は255、中央値17.728秒になり、
ASR側の30秒超過による二次分割はなくなった。ただし、分割位置によって語の精度は変わり、全ての誤変換は解消していない。

### Whisper large-v3-turbo

[Whisper large-v3-turbo](https://huggingface.co/openai/whisper-large-v3-turbo)も、
`mlx-whisper 0.4.3` / MLX 0.32.3でローカル実行した。
モデルは`mlx-community/whisper-large-v3-turbo@a4aaeec0636e6fef84abdcbe3544cb2bf7e9f6fb`の非量子化版で、
本体の正規化PCM、日本語指定、temperature 0を使った。
本体のGGUF engineに統合した試験ではない。

冒頭180秒では、短い区間のQwenで崩れた複数の文や「啓蒙思想」「身分」が読みやすい形で出力された。
ただし、末尾では「啓蒙」に相当すると見られる語が「慶応」や「憲法」になる例が残った。
前区間の本文を渡す設定の有無と、専門語の`initial_prompt`も試し、どの設定でも全ての誤りは解消しなかった。
正解文字起こしによるCERの順位は未測定である。

前区間を渡す設定・initial_promptなしで、74分38秒の全音源も入力した。
`transcribe`呼び出しは812.72秒（約13分33秒）で完了し、2,368区間・17,917文字を出力した。
これは音源decode・モデルdownloadを含まない1回の測定で、本体Qwenの全体速度との比較ではない。
出力時刻の範囲は0.000〜4,477.000秒で、音源の終了時刻内に収まっていた。
ただし、3,432〜3,463秒で「その考え方が、」を31回連続で出力するなど、反復があった。
専門語も崩れており、冒頭の改善だけからWhisperへの全面置き換えを勧めることはできない。
全文・字幕・1分ごとの確認用本文は、ローカルの`whisper-turbo-full.*`と`whisper-turbo-full-review.md`へ保存した。

反復のあった3,400〜3,490秒を独立した90秒入力として再認識すると、
前区間を渡さない設定では長い反復がなくなった一方、渡す設定では今度は「私は、」の反復が生じた。
局所入力は全文入力と音響特徴の正規化条件も異なるので、改善を文脈のresetだけへ帰属することはできない。
少なくとも前区間の出力を常に引き継ぐ方式は、この音源では安全な既定値と判断できない。

Qwenの空systemへ入れるcontextと、Whisperのinitial_promptは別の仕組みである。
[MLXの実装](https://github.com/ml-explore/mlx-examples/blob/main/whisper/mlx_whisper/transcribe.py)では、
initial_promptは過去の文字列としてdecode promptへ入り、condition_on_previous_textは前区間の出力を渡す。
文脈を使える一方、誤りや反復を次へ引き継ぐ可能性がある。

## 現時点の判断

今回の音源では、VADの置き換えだけで誤変換を解消する根拠は得られなかった。
優先する候補は、ASRへ渡す短い区間をまとめ、二段階の分割で極端な断片を作らず、前後の文脈を保持することと、
Whisper系も含めたASRモデルの比較である。
専門語のcontextは、今回手作業で選んだ語彙を与えた場合の参考条件である。
ヒントの自動生成を含む実用上の改善は検証していない。
短い入力への一律適用は本文への混入を確認したため採用できない。
[ヒントを生成しない追加比較](hint-free-asr-investigation.md)では、区間の統合・固定長入力・重なり・180秒入力を試した。
無音待ちを2秒にすると、segmenter上の区間発行は約1.2秒遅くなる。
実ライブのcapture・queue・thread scheduling込みの遅延は未測定であり、ファイル処理とライブ処理の要求を分けて判断する必要がある。

## 再測定と成果物

実音源の本体経路を再測定するhelperを追加した。
入力と出力の内容はローカルに保存し、Gitには実音源・全文・比較用モデル重みを追加しない。

```sh
cargo run -p reco-core --locked --release \
  --example vad-comparison -- /path/to/audio.m4a /tmp/silero-report.json
```

JSONには確率列、設定、各区間の開始・終了・発行sample、推論時間を保存する。
同名の`.f32`は本体が正規化したlittle-endian f32 PCMである。
候補の512 samplesごとの確率配列を渡すと、本体のsegmenterへreplayできる。

```sh
cargo run -p reco-core --locked --release \
  --example vad-comparison -- /path/to/audio.m4a /tmp/candidate-report.json \
  /tmp/candidate-probabilities.json 2000 25000 30000
```

確率の不足・余剰、非有限値、範囲外、設定の不整合は失敗として扱う。
出力先が入力音声・入力確率列と同じファイルの場合や、JSONとPCMの出力先が同じ実体を指す場合も、処理前に拒否する。
出力ファイルのsymlinkと、PCMを書き出す際の`.f32`拡張子のREPORTも拒否する（拡張子は大文字小文字を区別しない）。
音源と確率列の内容の対応はhelperでは検証しないため、同じ正規化PCMから生成した確率列を指定する必要がある。
確率replay時の推論時間0は、推論を省略したことを意味する。
rawログ・本文の比較・候補コードは`performance.local/vad/`にある。
`history-audit-metadata.json`は履歴489件の`raw_text`欠損0件・本文との不一致0件を記録する。
`environment-metadata.json`には実行パッケージの版、正規化PCMのSHA-256とsample数を保存した。
アプリの配布・インストール・保存履歴の書き換えは、この調査の完了条件に含めていない。

検証ではRustの全target・全featureの通常テスト64件が通過した。
既存の外部モデルを必要とする2件のignoreは変更していない。
helperのrelease build、fmt、clippy、Markdown lintも通過した。
実CLIで本体推論と確率replayの一致、出力先の衝突拒否、入力と既存出力の保持を確認した。
