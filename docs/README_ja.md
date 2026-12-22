<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="Clash Phoenix">
</picture>

[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) をフォークして、Tauri/React の UI をネイティブの Rust と GPUI に置き換えた。裏で動くのは変わらず Mihomo で、設定やプロファイルの形式もそのまま互換がある。

Windows 11 環境（RTX 4070 SUPER）1 台で元の Tauri 版と比べたところ、ホームが操作できるようになるまで 220 ms 対 577 ms、メモリ使用量は約 81 MiB 対 263 MiB。10万件のルール一覧が表示されるまでは 345 ms 対 1,015 ms だった。あくまで 1 台での実測で、計測方法は [scripts/perf/GUIDE.md](../scripts/perf/GUIDE.md) にまとめてある。

## インストール

[Releases](https://github.com/Georg1eWifey/clash-phoenix/releases) からビルドをダウンロードする：

- Windows：`setup.exe`（x64、arm64）。コード署名していないため SmartScreen の警告が出ることがある。
- macOS：`.dmg`（Intel、Apple Silicon）。公証していないため初回起動時に Gatekeeper が警告を出す。
- Linux：`.deb` と `.rpm`（x64、arm64、armv7）。armv7 ビルドは Wayland のみ対応。

アプリは 1 日 1 回アップデートを確認してバックグラウンドでダウンロードし、インストール準備ができたらサイドバーにボタンを出す。不要なら「設定」でオフにできる。Linux は VM 上のネイティブ Wayland 環境の Sway で動作確認した。Hyprland と macOS はまだ手動で確認していない。

システムプロキシや TUN をオンにする前に、他のプロキシ管理クライアントは終了しておくこと。ポート、DNS、TUN、サービスを取り合ってしまう。Phoenix は独自の設定ディレクトリ（`io.github.georg1ewifey.clash-phoenix`）を使い Verge の設定には触らないので、移行する場合はプロファイルをインポートする。

## ショートカット

| Windows / Linux | macOS | 操作 |
| --- | --- | --- |
| `Ctrl+K` | `⌘K` | ページや設定へ移動 |
| `Ctrl+F` | `⌘F` | 現在のページの検索欄にフォーカス |
| `Ctrl+1` ～ `Ctrl+8` | `⌘1` ～ `⌘8` | サイドバーの並び順でページを切り替え |
| `Ctrl+,` | `⌘,` | 設定を開く |
| `Ctrl+B` | `⌘B` | サイドバーの表示を切り替え |
| `Ctrl+W` | `⌘W` | ウィンドウをトレイに隠す |

## ビルド

rustup で Rust を入れ（バージョンは [rust-toolchain.toml](../rust-toolchain.toml) に固定）、[CONTRIBUTING.md](../CONTRIBUTING.md#development-setup) にあるネイティブの依存パッケージをインストールする。

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

`prepare` は Mihomo と同梱のランタイムファイル（サービス補助ツールや geo データベース）をダウンロードするので、バイナリと同じ場所に置いておく。`package` は `target/release/dist` にポータブルアーカイブ（macOS は `.app` バンドル）を出力する。各プラットフォーム用のインストーラーも欲しい場合は `--installer` を付ける。

バージョンタグをプッシュすると GitHub Actions が全ターゲットをビルドして公開する。詳しくは[リリース手順](../CONTRIBUTING.md#releasing)を参照。

## クレジット

[Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) の [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c) からフォーク。[Mihomo](https://github.com/MetaCubeX/mihomo)、[clash-verge-service-ipc](https://github.com/clash-verge-rev/clash-verge-service-ipc)、[GPUI](https://github.com/zed-industries/gpui)、[GPUI Component](https://github.com/longbridge/gpui-component)、[Rosé Pine](https://rosepinetheme.com/en/palette/)、[Maple Mono](https://github.com/subframe7536/maple-font) を使用している。ライセンスとクレジットの詳細は [docs/NOTICE.md](NOTICE.md) を参照。

[プライバシー](../PRIVACY.md) · [コントリビューション](../CONTRIBUTING.md) · [変更履歴](../Changelog.md) · [GPL-3.0](../LICENSE)
