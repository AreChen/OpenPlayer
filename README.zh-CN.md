<p align="center">
  <a href="https://player.playones.com/"><img src="docs/assets/readme/openplayer-cinema.webp" alt="OpenPlayer 官网 · 暮色中的《玻璃之城》" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer 是一款适用于 Windows、macOS 和 Linux 的开源视频和音频播放器。</strong>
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

## 核心功能

| 功能 | 使用场景 |
| --- | --- |
| **原生播放** | 播放 MP4、MKV、WebM 视频，加载外挂字幕，在进度条上预览画面或逐帧查看细节。使用 libmpv 播放内核和 Rust、GPUI Fast 构建的原生界面。 |
| **沙盒播放** | 从 4.0 起，Windows、macOS 和 Linux 默认在受限进程中预览和播放本地媒体。 |
| **画质增强** | Windows 支持 HDR 输出。在兼容设备上，还可以用 LSFG4 或 XeFG 插帧，用 DLSS NR 增强画质。 |
| **媒体管理** | 安装媒体库插件后，浏览本地文件夹、Jellyfin、OpenList 和 WebDAV，从上次停下的位置继续观看。 |
| **插件扩展** | 按需安装 IPTV、录制和片段导出等插件，也可以用 Rust 和 WebAssembly 开发自己的工具。 |
| **AI 控制** | 通过 MCP 连接助手，检索字幕、整理播放列表，或分别控制多个播放窗口。 |
| **多路播放** | 同屏播放最多 16 路视频和直播。单击画面切换声音，双击放大或还原。 |

## 界面预览

![OpenPlayer 播放《云端之上》，右侧展开播放列表，底部显示进度条](docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>展开查看资源浏览器与视频预览</summary>

![展开查看资源浏览器与视频预览](docs/assets/readme/media-browser.webp)

</details>

## 为什么连缩略图也要隔离？

打开一个文件夹时，解码器可能已经在读取视频生成缩略图。OpenPlayer 只把相应媒体的只读访问权交给受限进程，减少解码器出错时能触及的资源，也无需等整段视频扫描完才能播放。沙盒不能证明文件安全，网络播放和插件自身也不在这层保护范围内。

Windows 通过 D3D11 共享画面纹理。Mac 和 Linux 将渲染与播放控制分开，减少慢命令造成的画面等待。Linux 同机测试中，4.0.0 播放同一段 1080p30 视频的 CPU 占用比 3.10.5 降低约 49%。实际效果取决于硬件和驱动。

[查看沙盒边界、性能实测与升级说明](docs/releases/v4.0.0.md)

## 下载

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD%E6%9C%80%E6%96%B0%E7%89%88-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="下载最新版"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

**现在可用 · GitHub 直接下载**

在发布页的 **Assets** 中，按文件名后缀选择安装包。

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

从 3.x 升级请下载完整安装包。Linux 需要 bubblewrap 0.8 或更高版本，AppImage 也需要。

macOS 安装包使用临时签名，尚未经过 Apple 公证。

在 **设置 → 关于** 检查更新。Windows 会在本机 libmpv 校验值匹配时自动选择「轻量更新」。macOS 和 Linux 下载完整包。

**筹备中 · Windows 微软商店和 Linux Flathub**

两个商店版本均未上架。上架后，Windows 商店版计划由 Microsoft Store 更新，Linux Flatpak 版可通过软件中心更新。GitHub 直接下载会继续保留。[查看分发计划](docs/architecture/roadmap-4.4.zh-CN.md)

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
