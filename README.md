# Sonde

**[Windows x64版をダウンロード（v0.2.0 正式版・ZIP）](https://github.com/Mugen-Ibi/Audio-Analyzer/releases/download/v0.2.0/Sonde-0.2.0-Windows-x64.zip)**　[リリースノート](https://github.com/Mugen-Ibi/Audio-Analyzer/releases/tag/v0.2.0) · [SHA-256](https://github.com/Mugen-Ibi/Audio-Analyzer/releases/download/v0.2.0/Sonde-0.2.0-Windows-x64.zip.sha256)

**音源の気になる箇所を見つけ、その前後を聴いて、数値で比較するためのオーディオアナライザー。**

ファイルをドロップすると、波形・周波数・ラウドネス・位相相関を一緒に確認できます。過大なサンプル、モノ合成時の減衰、音の途切れの候補から該当区間へ移動できます。ライブ入力の直近30秒も同じ画面で調べられます。

![Sondeのスペクトラム画面。上から左右の周波数特性、帯域の時間変化、全体の波形。右にレベルと相関、周波数ピーク](docs/images/spectrum.png)

[操作ガイド](docs/GUIDE.md) · [測定値の読み方](docs/MEASUREMENTS.md) · [設計](docs/ARCHITECTURE.md) · [検証記録](docs/VALIDATION.md) · [ライセンス](docs/LICENSES.md)

## 起動する

**Windows x64 配布版**　上のリンクからZIPをダウンロードし、すべて展開して `sonde.exe` を起動してください。数値だけが必要なら同梱の `sonde-cli.exe` を使えます。インストールやGitHubへのサインインは不要です。実行ファイルは未署名です。

**ソースから**　Rust 1.95以上とネイティブのビルド環境を使用します。WindowsではMSVCのC++ビルドツールとWindows SDKが必要です。ASIO SDKやFFmpegを別途用意する必要はありません。

```sh
git clone --branch main https://github.com/Mugen-Ibi/Audio-Analyzer.git
cd Audio-Analyzer
cargo run --release --locked
```

Ubuntuのデスクトップ向け依存パッケージとポータブル版のビルド手順は[開発ガイド](docs/ARCHITECTURE.md#ビルド)にあります。

## 最初の1分

1. 起動時の **Nightfall** は内蔵曲です。音声は自動再生されません。画面下の波形をドラッグすると、選んだ区間だけを再測定します。
2. `B` を押して比較基準を固定します。別の区間をドラッグすると、スペクトラムの破線が前の区間を示します。グラフにカーソルを合わせると周波数ごとの差が出ます。
3. 左上の音源名をクリックし **Signal Check** を開きます。右下の「検出箇所　3 件」から確認したい行を選ぶと、前後200 msを含めて拡大します。試聴する場合は音量を確認し、`Home` で区間の先頭へ移動して `Space` を押します。
4. **Studio Monitor** では左右差を測定できます。伝達関数画面で `+156 samples` を確認し、「位相の遅延補正」で表示を切り替えてください。

## 使い分け

| 調べたいこと | 操作 |
| --- | --- |
| 特定の帯域が強くなる箇所 | `1` スペクトラムでピークを選び、`2` スペクトログラムで時刻を確認 |
| 左右の広がり、モノ再生時の減衰 | `3` ステレオで波形位置を移動し、M/S表示と局所相関を確認 |
| 信号経路の周波数応答と遅延 | 同一ストリームのLを基準、Rを測定に割り当て、`4` 伝達関数で確認 |
| 楽曲の音量変化 | `5` ラウドネスで400 ms・3秒の推移と積分値を確認 |
| 厳密な区間の比較 | `T` で時間またはフレームを指定。`Ctrl+E` でJSON・CSV・PNGに保存 |
| 機器の入力 | 「ライブ入力」で機器と入力番号を指定し「測定を開始」。終了時は「停止して解析」または「破棄して戻る」 |

対応する主な形式はPCM / Float WAV、AIFF、FLAC、MP3、Ogg Vorbis、M4AのAAC・ALAC、PCM CAFです。8〜384 kHzで1本または2本のチャンネルを測定します。1音源の上限は67,108,864フレームです。48 kHzで約23分18秒、96 kHzで約11分39秒に相当します。

Windows x64ではASIOと標準入力、再生デバイスのループバックを選べます。実機で確認できた経路はMOTU M SeriesのASIOです。今回の検証環境ではWASAPI入力・ループバックとRealtek ASIOの初期化に失敗しました。[接続時の確認方法](docs/GUIDE.md#ライブ入力)を参照してください。

## CLIと画像出力

```sh
# 外部ファイルを使わずに遅延を測る
cargo run --release --locked --no-default-features --bin sonde-cli -- --demo response

# 4チャンネル音源の3・4番を2秒から8秒まで測り、再利用できるレポートを保存
sonde-cli mix.wav --channels 3,4 --from 2 --to 8 --fft 8192 -o take.json

# 同じ条件の全周波数ビンをCSVに保存
sonde-cli mix.wav --channels 3,4 --from 2 --to 8 --fft 8192 -o bins.csv

# ウィンドウを開かずにグラフと測定値をPNGに保存
sonde mix.wav --channels 3,4 --from 2 --to 8 --view spectrogram --snapshot take.png
```

PowerShellで展開先の実行ファイルを使うときは `.\sonde-cli.exe` / `.\sonde.exe` と指定し、チャンネルは `--channels "3,4"` のように渡してください。オプション、出力の各列、PNGの扱いは[操作ガイド](docs/GUIDE.md#数値と画像の書き出し)にまとめています。

## データの扱い

- 測定はローカルで完結します。アカウント登録、ネットワーク通信、テレメトリーはありません。
- 起動時にマイクを開きません。ライブ音声をスピーカーへ直接流すこともありません。保持した音声はメモリ上でのみ扱います。
- 保存は新しいファイルに限定します。JSONとCSVには元のパスや音声サンプルを含めません。**PNGには画面上の音源名や比較基準名が写ります。**
- 検出結果は確認の手がかりです。演出による無音や逆相が候補に含まれることがあります。

本体はRustで実装し、[MITライセンス](LICENSE)で提供しています。フォントと依存ライブラリには[各配布元の条件](docs/LICENSES.md)が適用されます。
