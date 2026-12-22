<p align="center"><img src="../desktop/icons/phoenix.svg" width="96" height="96" alt=""></p>

<h1 align="center">Clash Phoenix</h1>

<p align="center">Rust と GPUI で構築された Mihomo 向けネイティブデスクトップクライアント</p>

<p align="center">
  <a href="../README.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="README_es.md">Español</a> · <a href="README_fa.md">فارسی</a> ·
  <a href="README_ko.md">한국어</a> · <a href="README_pt.md">Português</a> ·
  <a href="README_ru.md">Русский</a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="preview_light.png">
  <img src="preview_dark.png" alt="プロファイルとネットワーク制御、ルーティングモード、リアルタイムのアップロード・ダウンロードグラフを表示する Clash Phoenix のホーム画面">
</picture>

Phoenix は [Clash Verge Rev](https://github.com/clash-verge-rev/clash-verge-rev) の独立フォークです。
デスクトップ UI は Rust で書かれており、8 つのページが 1 つのネイティブウィンドウ、
キーボード検索、動作中の Mihomo コアのライブビューを共有しています。

## はじめに

1. [このリポジトリのリリース](https://github.com/Georg1eWifey/clash-phoenix/releases)からビルドをインストールするか、
   [ソースからビルド](#ソースからビルド)してください。アーカイブ版を使う場合は、起動前にディレクトリ全体を展開してください。
2. **プロファイル**でサブスクリプション URL を貼り付けて**インポート**を選ぶか、**新規作成 → ローカル**から YAML ファイルを開きます。
   使用するプロファイルを選択してください。
3. **プロキシ**を開いてノードを選び、遅延を確認します。**ルール**モードはプロファイルのルーティングルールに従います。
4. **ホーム**で**システムプロキシ**を有効にすると、OS のプロキシ設定に従うアプリで利用できます。
   **TUN** には追加の権限が必要であり、システムサービスが必要になる場合があります。

Phoenix は独自の設定ディレクトリを使用します。移行する場合は、既存ファイルのコピーを保持したうえで、
利用するプロファイルをインポートしてください。システム全体のルーティングを有効にする前に、他のプロキシ管理クライアントを終了してください。
2 つのクライアントが同じポート、システムプロキシ、DNS、TUN デバイス、特権サービスを競合させる可能性があります。

## 主な画面と操作

- **ホーム**ではリアルタイムの通信量、コアのメモリ使用量、接続数、ネットワーク状態を確認できます。グラフにカーソルを合わせると
  時刻と正確な速度が表示されます。1 分・5 分・10 分の切り替えや、スムージングの切り替えにも対応しています。
- **プロキシ**はノードをグループ表示し、プロファイルごとの選択を記憶するほか、遅延テスト、並び替え、チェーンに対応します。
- **プロファイル**はサブスクリプション、YAML、JavaScript 拡張、プロファイル固有のルールを管理します。
- **接続**ではセッションの確認と切断、列の並び替え、クイックルールの作成ができます。
- **ルール**は有効なルールセットの検索とプロバイダー一覧表示に対応します。**ログ**ではリアルタイムのメッセージを一時停止・フィルタリングできます。
- **テスト**は現在のルート経由で接続性を確認します。**設定**にはポート、DNS、
  コントローラー、バックアップ、ホットキー、自動起動、外観が含まれます。

| Windows・Linux | macOS | 操作 |
| --- | --- | --- |
| Ctrl+K | ⌘K | ページまたは設定を検索 |
| Ctrl+F | ⌘F | 利用可能な検索欄にフォーカス |
| Ctrl+1 ～ Ctrl+8 | ⌘1 ～ ⌘8 | サイドバーの並び順でページを開く |
| Ctrl+, | ⌘, | 設定を開く |
| Ctrl+B | ⌘B | サイドバーの表示を切り替え |
| Ctrl+R | ⌘R | 現在のビューを再読み込み |
| Ctrl+W | ⌘W | ダッシュボードを閉じる |

**設定 → テーマモード**からシステム設定に追従するか、Rosé Pine、Moon、Dawn を選択できます。
Phoenix のロゴマークはパレットとカスタムアクセントカラーに連動します。Maple Mono NF フォントを同梱しています。
設定検索で**グラフィックス**を検索すると、使用中のレンダラーとデバイスを確認できます。GPUI は Windows で Direct3D 11、
Linux で Vulkan と OpenGL に対応した wgpu、macOS で Metal を使用します。

## ソースからビルド

rustup で Rust をインストールし、[各プラットフォームのネイティブ前提条件](../CONTRIBUTING.md#development-setup)を整えてください。
Cargo は [rust-toolchain.toml](../rust-toolchain.toml) に固定されたバージョンを使用します。

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package
```

最後のコマンドは `target/release/dist` に出力します。各プラットフォーム向けインストーラーには `cargo xtask package --installer` を
使用してください。準備ステップではコア、サービス補助ツール、地理データベースをダウンロードします。
これらのファイルはアプリと一緒に保持してください。デスクトップ版のビルドは一貫して Cargo を使用します。

## このフォークについて

上流の分岐元は [65ebc190](https://github.com/clash-verge-rev/clash-verge-rev/commit/65ebc19020012b793ff3d48ad273aa648b57635c) です。
Phoenix は互換性のある設定・プロファイル形式と、別途配布される
[Mihomo](https://github.com/MetaCubeX/mihomo) コアおよび[サービス](https://github.com/clash-verge-rev/clash-verge-service-ipc)を引き継いでいます。
[GPUI](https://github.com/zed-industries/gpui)、[GPUI Component](https://github.com/longbridge/gpui-component)、
[Rosé Pine](https://rosepinetheme.com/en/palette/)、[Maple Mono](https://github.com/subframe7536/maple-font)、
Material アイコンを使用しています。詳細は[ライセンスとクレジット](NOTICE.md)を参照してください。

[プライバシー](../PRIVACY.md) · [パフォーマンス計測](../scripts/perf/GUIDE.md) ·
[コントリビューション](../CONTRIBUTING.md) · [変更履歴](../Changelog.md) · [GPL-3.0](../LICENSE)
