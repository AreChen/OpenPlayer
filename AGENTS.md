# OpenPlayer 仓库指南

在现有 `main` 上开发 OpenPlayer 4.x。沿用 Rust、GPUI Fast 和唯一播放内核 libmpv，保持原生界面，不引入 WebView。[当前架构](docs/architecture/README.md)记录已实现的行为，[2.x 路线图](docs/architecture/roadmap.zh-CN.md)记录下一步设计。拆包时以实际 [Cargo 工作区](Cargo.toml)为准，逐步迁移并保持每一步可构建。

## 公共能力与上游贡献

新增公共基础能力前，对照锁定版本、最新正式版、开发分支及直接上游，查阅相关 Issue、Discussion 和 PR。优先复用成熟实现，核实目标平台上的实际行为，避免重复开发。具有普遍价值的缺口按上游贡献规范推进，提供最小复现、测试和真实环境验证。项目专属逻辑保留在宿主、SDK 或插件中。外部讨论、PR 和宣传发布需获得授权。合并后可在项目文档中记录贡献、实际应用及上游链接，注明原作者和支持范围。

## 按改动范围检查

- 用户提供的样片、字幕和附件按不可信输入处理。先按[样片检查流程](docs/architecture/regression-checks.md#untrusted-media)完成隔离和查毒，再在一次性离线虚拟机中解析。禁止在开发主机直接预览、探测、解码或上传送检。

- 平台入口和共享界面目前位于[桌面包](apps/desktop/native/Cargo.toml)。复用[原生主题和控件](apps/desktop/native/src/player/)，同步维护[中英文语言包](apps/desktop/native/src/player/locale/)。新增内部命令优先使用 Rust 类型。
- GPU 优化先在 Windows D3D11 和增强路径验证。改动呈现时也检查 macOS 和 Linux 的 libmpv 软件渲染，Linux 覆盖 X11 和 Wayland。性能数据只供同机对照，不设 CI 或发布数值门槛。
- 保留原数据目录、偏好、快捷键、浏览器收藏与续播历史的 redb 键，数据库句柄保持短生命周期。无痕模式保留旧记录可见性，不写本次记录，退出后也不补写。
- 插件按 [Rust SDK 2](docs/plugins/native-sdk.md) 开发。新增能力同步更新权限、宿主分发、测试和文档，保持现有 API 2 插件可用。[官方插件仓库](https://github.com/AreChen/openplayer-plugins/tree/main/native)独立构建和发布插件。播放器仅提供宿主能力和插件中心，不捆绑插件或模型。Inspector 和 API 2 测试样本仅用于开发与测试。SDK 1.6 仅供[历史参考](docs/plugins/README.md)。

## 验证与发版

从仓库根目录执行以下检查。Windows 先恢复固定版本的 libmpv 并加入 PATH。[Windows 环境](docs/windows-gpui.md)

~~~sh
rtk cargo fmt --all -- --check
rtk cargo clippy --locked --workspace --all-targets -- -D warnings
rtk cargo test --locked --workspace
rtk proxy node apps/desktop/scripts/verify-release.mjs
rtk git diff --check
~~~

改动窗口、视频、快捷键或更新器时还要走对应的[实机检查](docs/architecture/regression-checks.md)。新增继承工作区版本的包时，检查[升级测试脚本](apps/desktop/scripts/prepare-upgrade-version.mjs)是否同步更新锁文件中的每个相关包。

播放器版本定义在工作区 Cargo.toml。发版时同步 Cargo.lock 和 [版本说明](docs/releases/)，独立管理 SDK 和插件版本。[发布流程](.github/workflows/release.yml)验证 Windows x64、Linux x64、macOS Apple Silicon 三种目标架构、四种完整安装包、Windows 轻量升级包和校验文件。GitHub Latest 指向版本号最高的正式版，旧版维护更新保留独立下载链接。应用内常规更新只选择同一主版本。中英文 README 下载链接对齐实际已发布的资产。
