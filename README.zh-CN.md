<p align="center"><img src="docs/assets/readme/openplayer-orbit.webp" width="100%" alt="OpenPlayer 与紫色环形行星"></p>

<p align="center"><strong>用 Rust 和 libmpv 构建的开源桌面影音播放器。</strong></p>
<p align="center"><a href="https://github.com/AreChen/OpenPlayer/releases/tag/v3.5.0">下载 OpenPlayer</a> · <a href="https://player.playones.com/">官网</a> · <a href="README.md">English</a> · <a href="docs/architecture/README.md">项目架构</a> · <a href="docs/architecture/roadmap.zh-CN.md">路线图</a> · <a href="LICENSE">GPLv3</a></p>

## 播放

打开影片，窗口随画幅调整，竖屏视频也能贴合窗口。鼠标移开，画面就留给影片。移回窗口，可以拖动进度、切换音轨和字幕，也可以逐帧查看。

在 Windows 上，播放时打开**设置 → 画面**，即可调整亮度、对比度、饱和度、色相、伽马和锐化。HDR 输出默认跟随显示器，也可以选择「仅 SDR」。按 **Ctrl+Shift+P** 可对照查看片源格式和播放器的输出模式。

![OpenPlayer 正在播放 Arctic Passage，底部可见播放进度和紧凑的控制栏](docs/assets/readme/playback.webp)

## 浏览

双击空白窗口打开媒体浏览器。可以直接输入路径、收藏常用目录，也可以只收藏某一部影片。视频卡片支持缩略图和悬停静音预览，搜索会遍历子目录。下次打开时，浏览器会恢复上次的目录、排序和筛选。

![英文媒体浏览器内有两个文件夹和三个带预览图的视频](docs/assets/readme/media-browser.webp)

两张截图均来自 Windows 正式版的英文界面。封面和演示影片素材为本项目生成。[图像来源](docs/assets/readme/credits.md)

## 插件

在**设置 → 插件中心 → 发现**中按名称搜索或按类别筛选。安装前请检查权限。3.1会默认启用从「发现」新安装的插件和经你确认首次导入的本地 `.opplugin` 包。可在**设置 → 插件中心**停用。AI 接入仍默认关闭。旧版随播放器附带的插件需要在这里安装一次。

安装[媒体库 3.1.1](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.1.1) 后，可以浏览本地文件夹、Jellyfin、OpenList 和 WebDAV。Windows x64 用户还可对 Jellyfin 点播视频进行本地语音识别。

安装[多路播放墙](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0)后，可以同时观看最多 16 路本地视频和直播。单击画面切换收听，双击放大或还原。窗口模式下，拖动画面可移动窗口，按住 Shift 拖动可交换画面。左右键控制进度，上下键调节音量，中键或 F11 切换全屏。

Windows x64 用户可以在 **AI 实时字幕**中填写自己的 Responses 兼容接口和模型，翻译已有的文字字幕。「保存到本机」将密钥存入 Windows 凭据管理器。「重置服务」可清除接口、模型名称和密钥。需要本地语音识别时，在字幕工作台选择 CPU 或 CUDA，再按需下载运行库和模型。音频始终留在本机。只翻译现有文字字幕时无需下载。升级播放器后，可在插件中心更新 [AI 实时字幕](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.1.1)与[字幕排版](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0)。

在**设置 → 插件**中安装或更新[视频导出和截图录制 3.4.0](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.4.0)。安装 FFmpeg 后，可以将整片或选区导出为 MP4、MKV、GIF 或动态 WebP。Windows 用户还可以选择截取原画，或在截图和录像中保留支持的 NR 和 LSFG4 效果。

IPTV 侧栏可以加载 M3U 地址，搜索频道，按分组浏览。再次选择同一频道即可切换播放源。视频导出和 IPTV 都能通过**设置 → 播放栏**添加快捷按钮。

右键单击播放画面即可打开截图录制工具。你可以在**设置 → 快捷键**中为保存 PNG 截图指定按键。Windows x64 用户还可以在播放时按 **Ctrl+Shift+P** 查看帧率和 GPU 耗时。

想开发自己的工具，可以从 [Rust SDK 3](docs/plugins/native-sdk.md)、[插件 CLI](tools/plugin-cli/README.md) 和[官方插件源码](https://github.com/AreChen/openplayer-plugins/tree/main/native) 开始。

## 使用 AI 助手

在 **设置 → AI 接入** 中开启 AI，选择要接入的 Codex、Claude Code、OpenCode 或 Pi。AI 默认关闭，Pi 需要兼容的 MCP 适配器。从 3.4.0 起，开启后已接入的助手可以直接启动播放器、控制播放、读取本地媒体和历史、提取字幕与画面、安装插件并调用已启用的插件。客户端可能将内容发送给云端模型。 Windows 版在助手退出后会继续播放。重新连接后，助手可以用原来的实例 ID 找到并控制各个窗口。

可以让助手把一季课程整理成播放列表，或从 IPTV 中找到四个频道并用多路播放墙打开。安装媒体库插件后，还可以让助手根据字幕生成分集简介。查看[接入和使用示例](docs/architecture/control-3.zh-CN.md)及[官方 3.0.0 插件](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0)。

## 下载 OpenPlayer 3.5.0

| 平台 | 安装包 |
| --- | --- |
| Windows x64 | [Windows 安装程序](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_x64-setup.exe) |
| macOS | [Apple Silicon DMG](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_arm64.dmg) · [Intel DMG](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_x64.dmg) |
| Linux x64 | [Debian 安装包](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_amd64.deb) · [AppImage](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_amd64.AppImage) |

3.5.0 和 2.5.1 的 macOS 安装包均使用临时签名，未经 Apple 公证。

在 **设置 → 关于** 中，常规更新只提供同一主版本的新版本。2.5.1 用户可单独选择升级至 3.x，跨主版本使用完整安装包。播放器会显示下载进度和速度，校验 SHA-256 后再安装。从 2.3.0 起，Windows 版检测到本机 libmpv 与新版一致时，会自动下载轻量升级包。Linux 可能需要系统授权。若 macOS 无法替换应用，会打开磁盘映像供手动安装。[版本说明与校验文件](https://github.com/AreChen/OpenPlayer/releases/tag/v3.5.0)

## 下载 OpenPlayer 2.5.1

| 平台 | 安装包 |
| --- | --- |
| Windows x64 | [Windows 安装程序](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_x64-setup.exe) |
| macOS | [Apple Silicon DMG](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_arm64.dmg) · [Intel DMG](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_x64.dmg) |
| Linux x64 | [Debian 安装包](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_amd64.deb) · [AppImage](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_amd64.AppImage) |

[OpenPlayer 2.5.1 安装包和校验文件](https://github.com/AreChen/OpenPlayer/releases/tag/v2.5.1) · 使用更早的 2.x 版本时，可先在播放器中更新到 2.5.1。

## 从源码运行

调试版测试接入前，在仓库根目录执行 `cargo build --locked -p openplayer-control --bin openplayer-mcp` 构建配套程序。

`main` 上的 Windows、macOS 和 Linux 共用 Rust 编写的 GPUI Fast 界面。Windows 通过 D3D11 合成视频，macOS 和 Linux 使用 libmpv 软件渲染接口将视频帧放入 GPUI 窗口。

安装 Rust 1.100.0 和对应平台的 libmpv 开发文件后，在仓库根目录运行以下命令。[构建依赖](docs/architecture/README.md#build)

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/your/video.mp4"
```

[Rust 插件 SDK](docs/plugins/native-sdk.md) · [官方插件](https://github.com/AreChen/openplayer-plugins/tree/main/native) · [播放与窗口验证](docs/architecture/regression-checks.md) · [原生依赖与许可](docs/native-deps/README.md) · [反馈问题](https://github.com/AreChen/OpenPlayer/issues)

## 贡献者与许可证

特别感谢 [TuXEKRO](https://github.com/TuXEKRO) 提交 OpenPlayer 首个外部 PR，为播放器带来[西班牙语支持（#9）](https://github.com/AreChen/OpenPlayer/pull/9)。欢迎查看[全部贡献者](https://github.com/AreChen/OpenPlayer/graphs/contributors)，也欢迎[参与翻译](CONTRIBUTING.md)。

从 3.6.0 起，OpenPlayer 采用 [GNU 通用公共许可证第 3 版](LICENSE)（`GPL-3.0-only`）。允许商业使用和销售。分发受 GPL 约束的版本（包括修改后的版本）时，须保留适用的声明，并按照 GPL 向接收者提供对应源码。

[发布页](https://github.com/AreChen/OpenPlayer/releases)提供各版本对应的源码。此前按 MIT 发布的版本仍适用原条款，原版权与许可声明见 [NOTICE](NOTICE)。[原生依赖](docs/native-deps/README.md)和独立分发的插件另有各自的许可说明。
