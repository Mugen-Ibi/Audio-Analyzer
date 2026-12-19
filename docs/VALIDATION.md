# 検証記録

[起動と使い方](../README.md) · [測定条件](MEASUREMENTS.md) · [内部構造](ARCHITECTURE.md) · [CIの実行結果](https://github.com/Mugen-Ibi/Audio-Analyzer/actions/workflows/ci.yml?query=branch%3Amain)

Sonde 0.2.0を2026年12月19日にWindows 11 Education x64（ビルド26300、AMD Ryzen 7 260、16論理プロセッサ）で確認しました。特記のない数値はこの環境での観測値です。ドライバー・機器・負荷が変われば結果は変わります。

## ビルドと自動テスト

| 対象 | 結果 |
| --- | --- |
| Rust 1.95.0、宣言している最低バージョン | コアとCLIの通常試験28件成功、Windows全機能の `cargo check` 成功 |
| Rust 1.99.1、開発構成 | コア28件、機器込み41件、全機能68件成功。構成間で同じ試験を含む |
| Rust 1.100.1、Windows x64のCRT静的リンク版 | 両実行ファイルをビルド。全機能の通常試験68件成功。別途、FFmpeg比較・連続試験と、開発中の同構成での実機2件も成功 |
| Rust 1.99.1 / 1.100.1 | rustfmt、3構成のClippy、全機能のrustdocが警告なしで完了 |

通常試験は機器を開きません。個別試験はFFmpegとの比較1件、合成信号の連続試験1件、実機入出力2件です。実機試験はCIから除外しています。UbuntuとWindowsのジョブの内容は [ci.yml](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/.github/workflows/ci.yml) を参照してください。

```sh
cargo fmt --all -- --check
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo clippy --locked --no-default-features --features devices --all-targets -- -D warnings
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo doc --locked --all-features --no-deps
cargo test --locked --no-default-features --all-targets
cargo test --locked --no-default-features --features devices --all-targets
cargo test --locked --all-features --all-targets
```

Windowsでの配布版ビルド・試験は [ビルド手順](ARCHITECTURE.md#ビルド) を参照。通常の `cargo run` は開発用のリンク設定です。

## 計測・復号の照合

- 既知振幅の信号でDC、ナイキスト、正弦波、左右のレベル差、モノラルとステレオのラウドネス差、サンプル間ピークを検証しました。左右の遅延は正負、極性反転、特定できない場合を確認しました。
- **Studio Monitor** は48 kHz、右が156フレーム遅延する合成信号です。測定結果は +156 フレーム、+3.25 msでした。**Signal Check** はフルスケール、モノ合成による減衰、静音の3件を検出しました。
- 長い音源の候補区間を間引いて調べると、単発のパルスを見落とすことがありました。全フレームから直流成分を除いたエネルギーを計算するよう修正。5秒の音源の3秒地点に左右それぞれ1サンプルだけパルスを置き、全体・選択区間の両方で+156フレームを検出しました。直流成分のある音源の末尾に置いた逆極性のパルスも−81フレームで一致しました。
- 空の区間、不正なレート、入力の途中切断、NaN、無限大、巨大な振幅、極短区間、音のない片側、チャンネルの入れ替えを試験しました。欠損したWAVを完全な計測として受け取らないことを確認しています。
- 8 kHzのモノラルWAVを上限の67,108,864フレームで作成し、8,388.608秒と1 kHzのピークが一致することと最小画面サイズでのPNG出力を確認しました。1フレーム超えたWAVはレポートを作らず拒否しました。
- 日本語と空白を含むファイル名の4チャンネルWAVで、3・4番を指定して+156フレーム、4・3番に入れ替えて−156フレーム、2番単独で1.5 kHzのピークを確認しました。
- 同じ音源の範囲を変えてもピークや検出位置がファイル先頭からの座標であること、波形の拡大縮小で瞬間的なピークが消えないことを確認しました。

### FFmpegを使った独立比較

[コードと信号の生成条件](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/tests/codecs.rs) はリポジトリに含まれます。`ffmpeg` にlibvorbis・libmp3lame・AAC・ALACエンコーダーとebur128フィルターが必要です。

```sh
cargo test --locked --release --test codecs -- --ignored --nocapture
```

44,100 Hz・ステレオ、左1,076.66 Hz、右2,153.32 Hzの信号を123,457フレームで切りました。M4Aは編集区間の丸めを避けるためmovie timescaleを44,100に設定しました。すべての形式で復号後のフレーム数・レート・チャンネル数が一致しました。表の各組は積分ラウドネス（LUFS）とトゥルーピーク（dBTP）です。

| 入力 | Sonde | FFmpeg 9.1 |
| --- | --- | --- |
| WAV PCM 24 bit | −12.805 / −13.551 | −12.8 / −13.6 |
| AIFF PCM 24 bit | −12.805 / −13.551 | −12.8 / −13.6 |
| CAF PCM 16 bit | −12.805 / −13.549 | −12.8 / −13.5 |
| FLAC | −12.805 / −13.551 | −12.8 / −13.6 |
| Ogg Vorbis | −12.805 / −12.854 | −12.8 / −12.9 |
| MP3 | −13.250 / −13.770 | −13.3 / −13.8 |
| M4A ALAC | −12.805 / −13.551 | −12.8 / −13.6 |
| M4A AAC | −12.805 / −12.869 | −12.8 / −12.9 |

FFmpegの要約は小数第1位までです。今回の差は最大約0.05 LU、約0.05 dBでした。回帰試験の許容差は0.11 LUと0.20 dBです。非可逆圧縮は形式ごとにそのファイルを復号した結果を比較します。上記は特定の信号に対する照合で、規格認証や任意の信号に対する精度保証はありません。

## 操作・保存・異常系

開発中のWindowsネイティブ画面で起動、5画面の切り替え、縮小、波形をドラッグして区間を指定、比較基準の固定・解除、機器一覧と入力仕様の取得を確認しました。後続の修正はeguiにポインター・キー・ドロップのイベントを入れる試験と、ウィンドウを開かないPNG生成で再検証しました。OSのファイル選択・保存ダイアログを含む全手順を最終版で手動再走したわけではありません。

- 画面の最小寸法、横長表示、機器情報取得後のダイアログの拡張、正確な時刻・フレーム指定、ドラッグ後の再測定、検出行からの連続ジャンプ、カーソル周辺と選択全体の相関の違いを検証しました。
- ファイルの読み込み失敗やキャンセル、ライブ破棄の後に既存の文書が残ること、設定・音源メニューのクリックが背後の画面に伝わらないことを確認しました。
- JSON再読込、列数と端点を含むCSV、PNGの内容、未知の形式や不正な基準データの拒否を確認しました。READMEと操作ガイドの5画像は配布設定で再生成したPNGとバイト単位で一致しました。
- PNGの取得前に終了操作やファイルのドロップが届く場合を再現しました。表示対象を維持し、画像の書き込み成功後に終了することと、保存に失敗した場合には元のファイルを保護してエラーを表示することを確認しました。試験ではeguiの画面取得コールバックにテスト画像を渡しています。
- Windowsで同名への同時保存を繰り返した際、成功直後に一時ファイルが一覧に残る場合がありました。公開前に書き込みハンドルを閉じるように修正し、同じ競合試験を開発版・最適化版で各200回再実行して失敗0件でした。書き込み途中のエラーと既存ファイルの保護も検証しています。

## 実機と連続動作

| 経路 | 実機での結果 |
| --- | --- |
| MOTU M Series ASIO | 96 kHz、6入力、1,024フレーム。3・4番のペア、3番単独、再度ペアの順で各約2秒接続。46 / 46 / 45回の表示更新を受け、停止後の再解析成功。欠落・中断0 |
| 同機器の3・4番（ドライバーのLoopback） | 約42秒接続。904回の表示更新、保持30.000秒、欠落・中断・非有限値等の修復0。保持上限を超える試験は開発中の最適化版で実行 |
| Windows既定の再生機器 | 44.1 kHzの無音信号を再生。通常の終端、ループ継続、停止を確認。実音の聴感評価は未実施 |
| WindowsのWASAPI入力・再生機器のループバック | 列挙と仕様取得後にストリーム初期化で `0x80070057`。別の最小構成でOSの音声APIを直接呼び出しても再現。原因未特定 |
| Realtek ASIO | ドライバーの `init` が0を返し開始できず。別機器への自動切り替えなし |

MOTUのASIOチャンネルに含まれるLoopbackと、WindowsのWASAPIループバックは別経路です。上記以外のドライバー、Linuxの実機入出力、機器の物理的な抜き差しは未検証です。出力の周波数変換・折り返し抑制・フェード・音量制限はメモリ内の信号でも検証しました。

### 実機試験の手順

機器一覧の番号は0から、入力チャンネルは1から始まります。先に一覧を確認してください。下記の1番と3・4番はこの試験環境の例です。秒数を付けると実際に選んだ機器が開きます。音声はファイルに保存しません。

```powershell
cargo run --locked --release --example inputs
cargo run --locked --release --example inputs -- 1
cargo run --locked --release --example inputs -- 1 42 "3,4"
$env:SONDE_INPUT = "1"
$env:SONDE_CHANNELS = "3,4"
cargo test --locked --release --test hardware -- --ignored --nocapture --test-threads=1
```

### 合成信号での負荷試験

ライブ解析器に最大256フレームずつ信号を投入し、音声40 msごとに表示データを生成しました。時間は信号生成・解析・表示用データ作成・検査を含みます。機器のコールバック、画面描画、実時間の待ちは含みません。

| レート / FFT | 信号長 | 更新数 | 経過 | 最長の更新処理 | 40 ms超 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 44.1 kHz / 1,024 | 32秒 | 800 | 0.457秒 | 5.4932 ms | 0 |
| 96 kHz / 8,192 | 2時間 | 180,000 | 195.275秒 | 7.9648 ms | 0 |
| 384 kHz / 32,768 | 32秒 | 800 | 2.880秒 | 12.0298 ms | 0 |

表は遅延推定の修正後の再試験です。修正前の96 kHz試験では最長19.9985 msでした。OS負荷や実行条件が異なり、両者の時間差を変更の効果とは評価していません。

保持フレーム数、時間履歴・波形・スペクトログラムの上限、伝達関数のゲイン、最後の30秒の取り出しを検証しました。キュー飽和時の欠落処理、ドライバーの再同期、切断は模擬試験です。入力キュー投入・ASIOデータ処理・試聴の出力処理について自作コールバック部分のヒープ確保が0件であることも試験しています。

```powershell
$env:SONDE_STRESS_SECONDS = "7200"
cargo test --locked --release --lib synthetic_stream -- --ignored --nocapture
```

### ファイル測定の所要時間

96 kHz・24 bit・ステレオの180秒WAV（17,280,000フレーム）を配布用CLIの既定設定で3回解析しました。プロセスの起動から要約JSON出力・終了まで **1.761 / 1.681 / 1.678秒**。15 ms間隔で観測したピークワーキングセットは各150.6 MiBでした。OSのファイルキャッシュは消去していません。結果は−8.628 LUFS、−8.181 dBTPでした。

```sh
ffmpeg -n -f lavfi -i "aevalsrc=0.35*sin(2*PI*1500*t)+0.04*sin(2*PI*75*t)|0.28*cos(2*PI*1500*t)+0.04*sin(2*PI*75*t):s=96000:d=180" -c:a pcm_s24le three-minutes.wav
sonde-cli three-minutes.wav
```

## 依存関係

2026年12月19日の `cargo audit` は `Cargo.lock` 内437件を検査し、既知の脆弱性の報告は0件でした。使用した [RustSecデータベース](https://github.com/RustSec/advisory-db/tree/5b2b7853b76ff541d8c5af72de0f8b919abed179) は1,662件です。これは実装の完全な安全性を保証するものではありません。

LinuxのGUIでアクセシビリティを提供する依存経路に、保守停止の通知が3件あります。[zvariant](https://rustsec.org/advisories/RUSTSEC-2026-0370.html)、[zbus_names](https://rustsec.org/advisories/RUSTSEC-2026-0371.html)、[zvariant_derive](https://rustsec.org/advisories/RUSTSEC-2026-0372.html) です。今回のWindows x64の通常依存には含まれません。更新時は `cargo audit` と `cargo tree --target x86_64-unknown-linux-gnu -i zvariant` で状況を再確認してください。
