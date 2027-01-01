<p align="center">
  <a href="https://player.playones.com/"><picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/readme/openplayer-cinema.webp"><img src="docs/assets/readme/openplayer-cinema.gif" alt="OpenPlayer 官网 · 暮色中的《玻璃之城》" width="100%"></picture></a>
</p>

<p align="center">
  <strong>OpenPlayer 是一款高性能、AI 原生的开源播放器，注重安全与可扩展性，支持 Windows、Mac 和 Linux。</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="下载"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/%E5%AE%98%E7%BD%91-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="官网"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/%E6%8F%92%E4%BB%B6-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="插件"></a>
  <a href="docs/architecture/README.md"><img src="https://img.shields.io/badge/%E6%96%87%E6%A1%A3-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="文档"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/%E5%8F%8D%E9%A6%88%E9%97%AE%E9%A2%98-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="反馈问题"></a>
</p>

<p align="center">
  <a href="README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-7753C5?style=flat" alt="✓ 简体中文" height="24">
  <a href="docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## 为什么做 OpenPlayer？

最初，我们只是好奇播放器是怎么工作的。边学边试，我们渐渐想做出一款自己每天都愿意用的播放器。

**少等一会儿。** 没听清一句台词，往回拖五秒，就想马上听到。为此，我们一直在琢磨怎么让视频打开更快、快进更跟手、播放更流畅。

**多一层保护。** 哪怕只看一张缩略图，播放器也得先读视频。从 4.0 起，本地播放和预览默认交给权限受限的独立进程。即使读视频时出了问题，也能尽量保护电脑里的其他文件。这并不能保证视频本身安全。

**用起来合你的心意。** 喜欢简单，装好就能用。想加点什么，可以装插件，也可以请 AI 帮你做一个。我们还在摸索，欢迎[说说你的想法](https://github.com/AreChen/OpenPlayer/issues)，也欢迎[一起动手](CONTRIBUTING.md)。

## 看看 OpenPlayer

[![OpenPlayer 正在播放《光年》，右侧展开了播放列表](docs/assets/readme/openplayer-film.webp)](docs/assets/readme/openplayer-film.mp4)

[▶ 观看 OpenPlayer 介绍短片 · 38 秒](docs/assets/readme/openplayer-film.mp4)

<details>
<summary>展开查看资源浏览器与视频预览</summary>

![展开查看资源浏览器与视频预览](docs/assets/readme/media-browser.webp)

</details>

## 插件生态

打开 **设置 → 插件 → 发现**，选择插件并确认所需权限。新安装的插件默认启用，插件中心会根据系统和处理器架构筛选可用插件。

用 **媒体库** 连接 Jellyfin，用 **AI 实时字幕** 在本机识别语音，或用 **视频导出** 配合 FFmpeg 把精彩片段做成 GIF。

[官方插件](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](docs/plugins/native-sdk.md) · [Plugin CLI](tools/plugin-cli/README.md)

## AI 助手

AI 接入默认关闭。在 **设置 → AI 接入** 中开启后，可选择 Codex、Claude Code、OpenCode 或 Pi。Pi 需要兼容的 MCP 适配器。

> 把课程目录里的视频按上课顺序整理成播放列表。

> 读一下这集的字幕，给我一份带时间戳的摘要。

> 从我的 IPTV 列表里找四个新闻频道，用四宫格同时播放。

接入的助手可以访问本地媒体和历史记录，客户端可能将内容发送给云端模型。 [MCP & Agent Skills](docs/architecture/control-3.zh-CN.md)

## 开发与贡献

安装项目指定的 Rust 工具链和对应平台的 libmpv 开发文件后，在仓库根目录运行以下命令。

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[构建指南](docs/architecture/README.md#build) · [路线图](docs/architecture/roadmap.zh-CN.md) · [参与贡献](CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## 贡献者

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="贡献者"></a>

[全部贡献者](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [参与翻译](CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## 星标增长曲线

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="星标增长曲线 · AreChen/OpenPlayer">
  </picture>
</a>

## 许可证

[GPLv3](LICENSE)
