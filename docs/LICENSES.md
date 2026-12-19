# ライセンスと配布物

Sonde本体のソースコードとドキュメントにはリポジトリの [MIT License](../LICENSE) が適用されます。内蔵デモの音声は [demo.rs](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/src/demo.rs) で合成しています。アプリのロゴとWindowsアイコンも本体で生成しています。

## Windows x64版に含まれるもの

実行ファイルに組み込む依存ライブラリの名前、バージョン、著作権表示、ライセンス本文を [THIRD_PARTY_WINDOWS.txt](THIRD_PARTY_WINDOWS.txt) にまとめました。ZIPには本体の `LICENSE`、このファイル、依存ライブラリの表示、下表の各フォントの許諾文を同梱します。

| フォント | 用途 | 許諾文 |
| --- | --- | --- |
| [BIZ UDPGothic](https://github.com/google/fonts/tree/main/ofl/bizudpgothic) Regular | 日本語 | [SIL OFL 1.1](../assets/fonts/BIZUDPGothic-OFL.txt) |
| [Inter](https://github.com/rsms/inter) Medium / SemiBold | 見出し、欧文 | [SIL OFL 1.1](../assets/fonts/Inter-OFL.txt) |
| [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) Regular / Bold | 時間、周波数、数値 | [SIL OFL 1.1](../assets/fonts/OFL.txt) |

- Interは `ferroui-fonts-inter` 0.6.0 に収録されたフォントを使用しています。
- 操作アイコンは [lucide-icons](https://github.com/WhySoBad/lucide-icons-rs/blob/master/LICENSE) と [Lucide](https://github.com/lucide-icons/lucide/blob/main/LICENSE) を使用しています。Lucideの原作に含まれるFeather由来の表示、egui標準フォントの許諾文も `THIRD_PARTY_WINDOWS.txt` に収録しています。
- 音源の読み込みには [Symphonia 0.6.1](https://crates.io/crates/symphonia/0.6.1) 系のクレートを無改変で使っています。MPL 2.0対象ファイルを含む各クレートの対応するソースは、一覧の名前と版を使って `https://crates.io/api/v1/crates/名前/版/download` から入手できます。[Symphoniaの開発リポジトリ](https://github.com/pdeljanov/Symphonia) も参照してください。
- Windows x64のASIO入力には [maolan-asio 0.0.1](https://crates.io/crates/maolan-asio/0.0.1) のABI定義とドライバー列挙、COM関連機能を利用しています。ASIO SDKや機器ドライバーは同梱していません。
- FFmpegは独立した比較試験でのみ使います。製品には同梱していません。

## 依存関係を更新するとき

[Cargo.lock](https://github.com/Mugen-Ibi/Audio-Analyzer/blob/main/Cargo.lock) にある版を基に、Windows向けの通常依存を列挙します。開発時とビルド時のみに必要なツール、別のOSでのみ有効な依存はこの配布物の一覧から除いています。

```sh
cargo tree --locked --target x86_64-pc-windows-msvc --edges normal --prefix none --format "{p}"
```

0.2.0では `cargo-about` 0.9.3 の対象を `x86_64-pc-windows-msvc` に限定して通常依存を抽出し、上の一覧と名前・版を照合しました。共通のライセンス本文をまとめ、アイコン、フォント、個別の著作権表示を補っています。依存や素材を変更した場合は表示内容と配布物の両方を点検してください。
