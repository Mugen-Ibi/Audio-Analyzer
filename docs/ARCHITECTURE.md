# 設計と開発

[概要](../README.md) · [測定仕様](MEASUREMENTS.md) · [検証記録](VALIDATION.md)

## 方針

音源を開く、測る、気になる区間に絞る、前後を聴く、別の音源と比較する、結果を持ち出す、という作業を1つの画面で完結させる。ライブ測定は同じ画面を使い、停止すると保持済みの音をファイルと同じ手順で再測定する。複数の時計を合わせる処理や音声の編集・録音保存は範囲外とした。

実装はRust 2024。デスクトップはeframe / egui、ファイルの復号はSymphonia、周波数解析はrealfft、音量測定はebur128を使用。WindowsのアイコンとバージョンリソースもRustのビルドスクリプトで生成する。外部プロセスでの音声変換は製品の実行経路にない。

| 境界 | 主な場所 | 担当 |
| --- | --- | --- |
| 音源 | [signal.rs](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/signal.rs)、[media](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/media.rs)、[demo.rs](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/demo.rs) | サンプルレート、チャンネル、範囲の検証、復号、合成 |
| 計測 | [analysis](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/analysis/mod.rs) | FFT・ラウドネス・検出・相互相関・表示用集約。GUIとデバイスに依存しない |
| 入出力 | [device](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/device/mod.rs) | 機器列挙、1入力ストリーム、連続解析、明示的な試聴 |
| 保存 | [report.rs](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/report.rs) | レポート形式、比較基準の検証、新規保存 |
| アプリ | [desktop](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/desktop/mod.rs)、[model](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/desktop/model.rs) | 解析要求、文書、表示位置、操作、非同期処理の完了判定 |
| CLI | [sonde-cli.rs](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/bin/sonde-cli.rs) | 同じ測定と出力を標準入出力から利用 |

`default` は `desktop`。`devices` だけでも機器と解析コアを利用できる。機器も画面も不要なら `--no-default-features --bin sonde-cli` でビルドする。ライブラリ名は `audio_analyzer`。

## ファイルと選択範囲

`Clip` は1フレームを `[f32; 2]` とし、読み取り専用のバッファを共有する。モノラルは右側にも左と同じ値を入れ、測定時のチャンネル数は1とする。非有限値と絶対値が1,000,000を超えるサンプルは0に置き換え、入力全体の修復数を記録する。ビット深度が大きくても内部精度はf32。パワー、二乗和、相互積の集計にはf64を使用する。

- 通常ファイルの既定音声トラックを順次復号する。選択元が128チャンネルを超える場合や、1パケットが4,194,304サンプルを超える場合は拒否する。メタデータのタグは64 KiB、埋め込み画像は0に制限する。
- 1音源は最大 `2²⁶` フレーム。ペアの実データは最大512 MiB。ベクターの余剰容量・復号器・表示・作業領域は別途必要。読み込みの間は旧音源と新音源が同時に存在し得る。これはプロセス全体のメモリ制限ではない。
- WAV、AIFF、FLAC、CAFでフレーム数が宣言されていれば復号結果と照合する。M4AはトラックIDと時刻単位を照合し、通常の単一・等速編集を確認できたときだけ先頭の遅延と末尾のパディングを取り除く。[MP4編集リスト処理](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/media/edits.rs)は走査するボックス数とオフセットを制限する。連結編集、暗号化コンテンツ、全コーデック・コンテナの組み合わせは保証しない。
- `Document` は音声・入力位置・256フレームごとの波形索引を持つ `Asset` と、音源全体および任意の選択範囲の `Reading` を保持する。波形は左右を合わせて加算せず、チャンネル別の上下端を表示する。画面上で重なる検出マークや密な音量履歴は、元の数値を保持しながら描画量を抑える。
- 解析ワーカーは完了時に新しい文書を返す。UIはジョブが成功した場合にだけ文書を交換する。キャンセルはパケット・音量ブロック・FFT窓の境界などで確認し、完了との競合時もキャンセルされた結果を採用しない。区間だけの変更は元音声を再利用し、FFTサイズが変わったまま全体に戻る場合は全体を再測定する。
- 比較基準に残すのは周波数ビン、サンプルレート、FFTサイズ、積分値、表示名。音源を切り替えても利用できる。現在と基準で同じ平滑化を適用し、積算パワーの差による桁落ちを避けるため区間和を木で計算する。

## ライブと試聴

```text
指定した1機器の入力コールバック
  → 固定容量 SPSC キュー
  → 解析ワーカー ─→ 最新の Live 1件 ─→ GUI
         │
         └─ 停止時に直近の連続区間を Clip へ ─→ オフライン解析
```

1. 機器一覧と機器仕様の問い合わせは別ワーカーで行う。選択した機器とチャンネルをストリーム作成時に再確認する。別のマイクへの自動切り替えは行わない。
2. 標準入力はCPAL、Windows x64のASIOは [専用アダプター](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/device/asio.rs) で扱う。入力コールバック内の自作処理はサンプルを取り出し、最大256フレームずつの固定長パケットにして512件のキューに投入する。ロック、ヒープ確保、ファイル操作、FFT、UI呼び出しはない。満杯ならそのパケットを捨て、欠落フレーム数と絶対位置を進める。
3. ワーカーはパケット位置の飛びやドライバーからの再同期要求を検知し、欠落の前後を連結しない。最大30秒のペア音声、帯域履歴、波形、100 msごとの音量履歴を保持する。約40 ms以上の間隔で最新結果を交換する。交換用のロックはワーカーとUIだけが扱う。UIが古い結果を読み飛ばしても入力音声の欠落には数えない。
4. 停止要求は非同期。停止境界で受理済みのキューを読み切り、最後の連続区間を返す。接続失敗や破棄では直前の文書を維持する。停止の最初の要求を優先し、連打による解析・破棄の入れ替わりを防ぐ。入力機器の内部呼び出しは強制終了できない。
5. 試聴は独立した出力ワーカーで、元音声の選択範囲だけを参照する。異なるレートには1,024位相のHann窓付きsinc補間を使い、ダウンサンプリング比に合わせてフィルターを長くする。先頭・末尾に最大4 msのフェードを入れ、ゲインを平滑化し、出力を±1に制限する。コールバック回数で停止を監視するため、再生位置がバッファごとに同じになる短いループでも停止と誤認しない。

### ASIOの安全境界

`unsafe_code` は原則禁止し、例外をWin64の `device/asio.rs` に限定した。`maolan-asio` からABI定義、レジストリ列挙、COM所有権を利用する。ドライバーが保持するコールバックテーブルとバッファ記述子はストリームの終了まで固定アドレスで所有する。対応する入力はリトルエンディアンの16/24/32ビット整数と32/64ビット浮動小数点。

ユーザーデータポインターがないABIのため、問い合わせを含めてプロセス内で同時に1セッションだけ開く。コールバック進入は原子的に排他し、重複時は中断を通知する。終了時は共有ポインターを先に取り外し、進行中のコールバックを待ってからドライバーを停止・バッファを解放する。COMオブジェクトはアパートメントより先に破棄する。外部のネイティブドライバーがバッファ長や寿命の契約を守ることが前提になる。

## 書き出しとプライバシー

`sonde/1` の要約には測定範囲、チャンネル、窓条件、`levels`、`peaks`、`alignment`、`findings` が入る。完全なレポートは `left_dbfs`、`right_dbfs`、`transfer` を加える。スペクトラム配列は `N/2+1` 要素、配列の添字 `k` が周波数 `k × Fs/N` に対応する。モノラルの右と伝達関数は `null`。`source_repaired_samples` は音源全体の修復数。比較基準の読み込みでは通常ファイル、12 MiB以下、スキーマ名、配列長、レベルの範囲を検証する。

同名ファイルは先に拒否し、同じディレクトリに一時ファイルを書き、フラッシュ、同期、クローズ後に `persist_noclobber` で公開する。同時保存の競合を含め、既存ファイルの置換を要求しない。CSVに外部入力の文字列は埋め込まない。JSONにもパスは保存しない。GUIのPNGは描画された画面を保存する。`--snapshot` は同じeguiのレイアウトと描画命令からCPU上でPNGを生成する。

ネットワークへの送信、解析履歴の永続化、録音ファイルの自動作成は行わない。OS側のファイル履歴やページファイル、クラウド同期フォルダー、機器ドライバーの動作はアプリの管理外。音声ファイルの解析は同一プロセス内で行い、悪意あるデコーダー入力を隔離するサンドボックスは備えない。

## ビルド

Windows x64ではRustのMSVCツールチェーンとVisual Studio Build ToolsのC++デスクトップ開発環境、Windows SDKを使う。配布用には明示的に設定ファイルを指定してCRTを静的リンクする。

```powershell
cargo --config .cargo/windows.toml build --locked --release --bins
cargo --config .cargo/windows.toml test --locked --release --all-features --all-targets
```

生成先は `target/x86_64-pc-windows-msvc/release/`。通常の `cargo run --release --locked` は開発用の標準設定を使う。

Ubuntu 24.04の例。ファイルダイアログにはデスクトップ環境のファイル選択ポータルが必要な場合がある。

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libfontconfig1-dev libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev
cargo build --release --locked --bins
```

外部の音声機器やディスプレイに依存しない検証手順と、実機を明示して実行する試験は[検証記録](VALIDATION.md)を参照。
