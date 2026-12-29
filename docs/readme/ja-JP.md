<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-orbit.webp" alt="OpenPlayer" width="100%"></a>
</p>

<p align="center">
  <strong>高性能な AI ネイティブのメディアプレーヤー。プラグインで機能を拡張でき、Windows、macOS、Linux に対応します。</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="ダウンロード"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/%E5%85%AC%E5%BC%8F%E3%82%B5%E3%82%A4%E3%83%88-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="公式サイト"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/%E3%83%97%E3%83%A9%E3%82%B0%E3%82%A4%E3%83%B3-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="プラグイン"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/%E3%83%89%E3%82%AD%E3%83%A5%E3%83%A1%E3%83%B3%E3%83%88-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="ドキュメント"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/%E5%95%8F%E9%A1%8C%E3%81%AE%E5%A0%B1%E5%91%8A-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="問題の報告"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_%E6%97%A5%E6%9C%AC%E8%AA%9E-7753C5?style=flat" alt="✓ 日本語" height="24">
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## 主な機能

| 機能 | できること |
| --- | --- |
| **ネイティブ再生** | Rust と GPUI Fast で構築したネイティブ UI で libmpv を使って再生。シークバーでのプレビューやコマ送りができます。 |
| **高画質化** | Windows で HDR 出力に対応。対応機器では LSFG4 または XeFG によるフレーム生成や、DLSS NR による高画質化が可能です。 |
| **メディアライブラリ** | ライブラリプラグインでローカルフォルダー、Jellyfin、OpenList、WebDAV を閲覧し、前回の続きから再生できます。 |
| **機能拡張** | IPTV、録画、クリップの書き出しなどを追加できます。Rust と WebAssembly で独自のツールも作れます。 |
| **AI による操作** | MCP でアシスタントと連携し、字幕の検索、プレイリストの整理、ウィンドウごとの再生操作ができます。 |
| **マルチビュー** | 動画やライブ配信を最大 16 本同時に再生。クリックで音声を切り替え、ダブルクリックで拡大・復元できます。 |

## 画面イメージ

![OpenPlayer で Arctic Passage を再生中の画面と操作バー](../../docs/assets/readme/playback.webp)

<details>
<summary>フォルダーと動画のプレビューを表示</summary>

![フォルダーと動画のプレビューを表示](../../docs/assets/readme/media-browser.webp)

</details>

## ダウンロード

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E6%9C%80%E6%96%B0%E7%89%88%E3%82%92%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="最新版をダウンロード"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

リリースページの **Assets** から、ファイル名の末尾を目印にインストーラーを選んでください。

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg` · Intel `x64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

macOS 版はアドホック署名を使用しており、Apple の公証は受けていません。

更新は **設定 → このアプリについて** から確認できます。Windows では libmpv のハッシュが一致すると「軽量アップデート」が選ばれます。macOS と Linux では完全版をダウンロードします。

## プラグイン

**設定 → プラグイン → 見つける** でプラグインを選び、必要な権限を確認します。OS と CPU アーキテクチャに対応するものが表示され、新規インストール時に有効になります。

**メディアライブラリ** で Jellyfin に接続し、**AI 字幕** で音声を端末上で文字に起こせます。**動画の書き出し** と FFmpeg で動画の一部を GIF にできます。

[公式プラグイン](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## AI アシスタント

AI アクセスは初期設定でオフです。**設定 → AI アクセス** で有効にし、Codex、Claude Code、OpenCode、Pi のいずれかを選びます。Pi には対応する MCP アダプターが必要です。

> 講義フォルダーの動画を授業順に並べてプレイリストを作って。

> このエピソードの字幕を読んで、タイムスタンプ付きの要約を作って。

> IPTV のリストからニュースを 4 局選び、2 × 2 で同時に再生して。

接続したアシスタントはローカルメディアや履歴にアクセスできます。クライアントがコンテンツをクラウドモデルに送信する場合があります。 [MCP & Agent Skills](../../docs/architecture/control-3.md)

## 開発に参加する

指定バージョンの Rust ツールチェーンと各 OS 用の libmpv 開発ファイルをインストールし、リポジトリのルートで次のコマンドを実行します。

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[ビルド手順](../../docs/architecture/README.md#build) · [ロードマップ](../../docs/architecture/roadmap.md) · [コントリビューションガイド](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## 貢献者

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer" alt="貢献者"></a>

[貢献者一覧](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [翻訳に参加](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a href="https://github.com/TuXEKRO"><img src="https://avatars.githubusercontent.com/u/25120872?s=64&amp;v=4" width="24" height="24" align="absmiddle" alt="TuXEKRO"></a> 初の外部 PR [#9](https://github.com/AreChen/OpenPlayer/pull/9) でスペイン語訳と言語切り替え機能を提供してくださった [TuXEKRO](https://github.com/TuXEKRO) に感謝します。

<a href="https://github.com/takagen99"><img src="https://avatars.githubusercontent.com/u/53655239?s=64&amp;v=4" width="24" height="24" align="absmiddle" alt="takagen99"></a> PR [#13](https://github.com/AreChen/OpenPlayer/pull/13) で Linux のウィンドウのサイズ変更、Dock アイコンの表示、ウィンドウ位置の復元に関する問題を修正してくださった [takagen99](https://github.com/takagen99) に感謝します。

<a name="stars"></a>

## スター数の推移

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="スター数の推移 · AreChen/OpenPlayer">
  </picture>
</a>

## ライセンス

[GPLv3](../../LICENSE)
