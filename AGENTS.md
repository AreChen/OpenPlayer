# OpenPlayer 仓库指南

在现有 `main` 上开发 OpenPlayer 4.x。沿用 Rust、GPUI Fast 和唯一播放内核 libmpv，保持原生界面，不引入 WebView。先对照[当前架构](docs/architecture/README.md)和 [Cargo 工作区](Cargo.toml)核实已实现的行为，再看 [4.x 路线图](docs/architecture/roadmap.zh-CN.md)和 [4.4 开发计划](docs/architecture/roadmap-4.4.zh-CN.md)。计划中的接口在实现、测试和发布前不可当作现有能力使用。

## 模块职责

- 桌面层负责窗口、输入、平台接入和副作用。可独立测试的播放决策归 `core`，媒体类型归 `media`，mpv 命令与属性转换归 `backend-mpv`。快进调度在三端共用，单次精确跳转和连续预览分别验证。按功能逐步迁移，每一步保持可构建，遵守 [CI 依赖检查](.github/workflows/ci.yml)。
- `renderer` 与 `video-effects` 管理帧、资源寿命和同步。保留平台原生实现，在公用层统一指标含义。按实际能力选择路径，避免为单个设备写特例。保留用户选择的画质、隔离模式和安全回退。
- 通用数据查询规则放在 `catalog`，持久化和迁移归 `storage`。插件通过宿主校验的接口使用自己的数据。索引应能从原记录重建，不向插件提供数据库句柄或其他插件的数据。

## 公共能力与上游贡献

新增公共基础能力前，对照锁定版本、最新正式版、开发分支及直接上游，查阅相关 Issue、Discussion 和 PR。优先复用成熟实现，核实目标平台上的实际行为，避免重复开发。具有普遍价值的缺口按上游贡献规范推进，提供最小复现、测试和真实环境验证。项目专属逻辑保留在宿主、SDK 或插件中。外部讨论、PR 和宣传发布需获得授权。合并后可在项目文档中记录贡献、实际应用及上游链接，注明原作者和支持范围。

## 设置与 AI 控制

- AI 控制是核心功能。新增、迁移或修改设置时，同步检查同类旧设置并补齐 AI 配置能力。普通设置默认在 [shared_entries](apps/desktop/native/src/player/settings/entries.rs) 声明一次，由界面和 `player_settings` 共用当前值、默认值、类型、选项和校验范围。使用稳定键，复用控制器命令与持久化，禁止按界面文案匹配或由 AI 直接读写数据库。
- 已有专用工具（如主题、窗口、插件）沿用其授权与读写路径。权限、凭据、无痕、沙盒、系统注册和破坏性操作不得通过通用设置暴露。新增例外需在代码或文档中说明原因。保持 AI 总开关和私密会话限制。
- 播放器控制只维护一份[英文 Skill](crates/openplayer-integration/skills/openplayer/SKILL.md)，引导 AI 通过运行中的播放器发现设置，不复制设置清单或维护多语言副本。[MCP 接口文档](docs/architecture/control-3.md)及其译文面向开发者，接口变化时同步更新，不打包进 Skill。
- 核对 MCP 发现与旧客户端兼容性。测试发现、合法写入后回读、错误值不生效、重启持久化及敏感设置不可访问。交付说明列明 AI 可控范围与例外。

## 按改动范围检查

- 用户提供的样片、字幕和附件按不可信输入处理。先按[样片检查流程](docs/architecture/regression-checks.md#untrusted-media)完成隔离和查毒，再在一次性离线虚拟机中解析。禁止在开发主机直接预览、探测、解码或上传送检。

- 平台入口和共享界面目前位于[桌面包](apps/desktop/native/Cargo.toml)。复用[原生主题和控件](apps/desktop/native/src/player/)，新增文案按[翻译指南](CONTRIBUTING.md#translating-the-desktop)同步所有[语言包](apps/desktop/native/src/player/locale/)。新增内部命令优先使用 Rust 类型。
- 4.4 性能工作优先 macOS ARM64 实机验证，Linux 先测 Bazzite，Windows 以稳定性回归为主。共享呈现改动覆盖 macOS Metal、Linux Vulkan 与两端软件回退、Windows D3D11 及 NR 与插帧组合。Linux 分别标注 Wayland、XWayland 与原生 X11 的实际覆盖。
- 参考[性能验证计划](tools/benchmarks/4.4.0-plan.md)做同机对照，不设统一数值门槛。分清解码、提交、可见画面变化。监视器用有界采样和只读快照，比较关闭、显示与外部读取时的开销。避免在播放或绘制线程逐帧查询、写日志或等待 GPU。
- 保留原数据目录、偏好、快捷键、浏览器收藏与续播历史的 redb 键，数据库句柄保持短生命周期。无痕模式保留旧记录可见性，不写本次记录，退出后也不补写。
- 插件按 [Rust SDK 3](docs/plugins/native-sdk.md) 开发，保留 API 2 和 API 3 兼容性。官方与第三方使用相同能力和授权流程。新增能力同步更新清单、最低宿主版本、权限、宿主分发、示例、测试和文档。用不同 ID 的包验证可复用性，禁止靠 ID 授权。迁移旧包时保留兼容测试。
- [官方插件仓库](https://github.com/AreChen/openplayer-plugins/tree/main/native)独立构建和发布插件。播放器不捆绑插件或模型。Inspector 和 API 2 测试样本仅用于开发与测试。开发入口见[插件指南](docs/plugins/README.md)。[本地媒体沙盒](docs/architecture/README.md#windows-media-isolation)不覆盖所有插件与网络访问，禁止通过切换完全访问模式来绕过功能故障。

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

按[发版文案规范](docs/AGENTS.md#release-notes)撰写中英文说明。面向用户统一用 **Linux、Mac、Windows** 标注平台。跨平台功能先讲共同体验，再分别列出实测结果。发行版、机型、显卡和驱动放在测试条件里。若确有限制，写清适用的系统、架构或安装包，避免把单机数据推广到全平台。

播放器版本定义在工作区 Cargo.toml。发版时同步 Cargo.lock 和 [版本说明](docs/releases/)，独立管理 SDK 和插件版本。[发布流程](.github/workflows/release.yml)验证 Windows x64、Linux x64、macOS Apple Silicon 三种目标架构、四种完整安装包、Windows 轻量升级包和校验文件。GitHub Latest 指向版本号最高的正式版，旧版维护更新保留独立下载链接。应用内常规更新只选择同一主版本。中英文 README 下载链接对齐实际已发布的资产。
