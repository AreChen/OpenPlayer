# OpenPlayer 4.4.0 开发计划

[English](roadmap-4.4.md) · [4.x 路线图](roadmap.zh-CN.md) · [架构图](README.md) · [SDK 接口预览](../plugins/sdk-3.11-plan.md) · [性能对照方案](../../tools/benchmarks/4.4.0-plan.md)

**当前为本地候选版。** 正式版仍为 [4.3.0](../releases/v4.3.0.md)。4.4.0 已接入共用快进调度、后台监视器、Mac 直采帧保留、媒体库分页索引和 [SDK 3.11 预览接口](../plugins/sdk-3.11-plan.md)。[实测记录](../../tools/benchmarks/4.4.0.md)和[测试说明](../releases/v4.4.0.md)列出已覆盖的场景。下文保留验收计划。MSIX 和 Flatpak 已做本地验证，两个商店均未上架。

**首要工作是 [Windows 和 Linux 上架](#6-windows-和-linux-上架计划)。** 从第 0 步开始并行准备 Windows 商店包和 Linux 子沙盒验证，分别跟进送审与公开状态。保留以下 4.x 工作，重点是媒体库首屏、连续快进、监视器开销和插件通用能力。

## 推进顺序

| 步骤 | 主要负责模块 | 先交付什么 | 进入下一步的依据 |
| --- | --- | --- | --- |
| 0　保留可复测基线 | 桌面、基准工具 | 4.3.0 的按键序列、播放样本、旧插件和索引样本 | 能分别观察输入、画面提交与首屏读取 |
| 从第 0 步起并行 | Windows 和 Linux 打包 | 在内部测试环境安装 MSIX 和 Flatpak，验证本地隔离播放 | 同渠道从 A 升级到 B，直接安装版不受影响，并核对各语言截图 |
| 1　整理播放核心 | core、backend-mpv、桌面 | 提取快进决策，独立建立帧统计 | 旧行为可重放，采样开销可量化 |
| 2　开放宿主能力 | plugin-sdk、plugin-runtime、桌面 | 用字幕缩放和异步截图验证通用调用 | 官方和独立包在相同授权下结果一致 |
| 3　加速媒体库 | catalog、storage、tasks、插件 | 持久化增量索引，接入媒体库与词汇表样例 | 重开仅读取首屏所需数据，可恢复、可回退 |
| 4　验证与收尾 | 三端桌面、官方插件仓库 | 完成其余操作迁移，复测兼容性、性能与权限 | 公布复测范围、未测项和取舍，再确定发布范围 |

第 1、2 步可并行。帧统计口径确定后即可开始 macOS 优化与 Linux 对照。索引存储原型可独立进行，公开调用沿用第 2 步的权限和取消规则。

## 1. 保持快进手感，把决策移入核心

三端现共用[核心调度策略](../../crates/openplayer-core/src/key_seek.rs)。[桌面适配层](../../apps/desktop/native/src/player/controller/key_seek.rs)负责接收按键、调用播放器和安排定时器。调参前先与 4.3 的按键序列做对照。

| 位置 | 负责的工作 |
| --- | --- |
| [core](../../crates/openplayer-core/src/lib.rs) | 接收单调时间、播放位置、时长、按键增量及完成反馈。返回目标、精确跳转、关键帧预览或合并请求的决策，以及下次处理时间。可用模拟时钟重放 |
| [backend-mpv](../../crates/openplayer-backend-mpv/src/lib.rs) | 查询是否可跳转，把决策转成 mpv 参数，传回完成事件和时间信息 |
| 桌面 | 接收按键，安排定时器，维护录制、进度条和窗口。换片、停止或新命令接管时取消旧定时器，丢弃过期反馈 |

- 单按走精确定位。连续按键时，上一跳已完成就继续精确定位，跟不上时才预览或合并。按累计目标结算，停按后有待完成的预览才补一次精确跳转。开头、结尾和暂停状态都要保持正确。
- 回放快速反向、迟到的完成事件、暂停长关键帧视频、换片和不可跳转流。音频、网络、拖动结束、插件与 MCP 命令保留各自原有语义。
- 用[同一组按键](../../tools/benchmarks/4.3.0.md#repeated-keyboard-seeks)比较软解和硬解，分开报告第一次响应和最后一次精确画面。用带帧号的自制视频核对最终画面，单独记录 mpv 事件时间。

## 2. 让第三方也能使用官方操作

4.3 的[分发实现](../../apps/desktop/native/src/player/player_view/plugins/automation.rs)仍有七个官方包按 ID 映射工具。沿用已有 API 3 工具声明和宿主授权，把操作名称、版本、参数、结果、所需权限和支持平台写入可验证的契约。包 ID 继续标识授权主体、任务和数据归属。

1. 先让独立示例与官方包分别完成字幕缩放和截图保存，覆盖即时修改、文件写入和异步任务。再逐项迁移录制、片段导出、IPTV、网络串流、多画面和 AI 字幕等剩余操作。
2. 原生界面、插件和 AI 复用同一操作实现，各入口保留自己的授权检查。执行前、产生副作用前和交付结果前核对授权。撤权、停用、超时或换片后取消相关任务并丢弃迟到结果。
3. 为旧清单保留兼容映射和现有工具名、返回格式。用真实旧包、API 2/3 样例和不同 ID 的第三方包覆盖允许、拒绝、取消及旧宿主不支持的情况，再逐条移除特判。插件继续独立发布。

能力范围和迁移条件见 [SDK 设计提案](../plugins/sdk-3.11-plan.md)。录制、导出和网络访问继续分别检查权限。通用调用不授予任意命令执行、文件访问或原生 GPU 资源。

## 3. 把媒体库优化做成可复用的索引

4.3 的续播记录已优化。[媒体库存储](../../apps/desktop/native/src/player/player_view/plugins/views/library/store.rs)当时重开要读取记录并重建内存索引。[Windows 合成数据测试](../../tools/benchmarks/4.4.0-plan.md#can-plugins-open-a-large-catalog-without-loading-every-record)中，10 万条重开到构建首页的中位耗时为 **457.34 ms**。这是保留系统文件缓存的宿主测试，未包含界面绘制、图片和网络。

- **存储与检索。** 宿主按插件、集合和来源隔离索引。保存稳定记录引用、排序键和可搜索字段，按页取引用，再按需取详情。支持多语言检索、筛选、稳定排序与分页。游标绑定查询和数据修订号，失效时提示重查。保留现有媒体库按偏移分页的接口。
- **更新与恢复。** 复用 [catalog](../../crates/openplayer-catalog/src/lib.rs)、[storage](../../crates/openplayer-storage/src/lib.rs) 与 [tasks](../../crates/openplayer-tasks/src/lib.rs)。小批事务同步更新变更与修订号。索引有效时重启直接读取。首次构建和损坏重建放后台，播放繁忙时让出资源。保留源记录和旧读取路径，重建中断可重试。
- **权限。** 限制每个插件的存储、批量大小和并行任务。记录引用仅用于定位，取详情和打开文件仍需授权。数据库句柄留在宿主并保持短生命周期。无痕活动及延迟任务不得写入持久索引，旧记录和偏好保持原样。
- **验证。** 用媒体库和无需媒体权限的词汇表插件共用接口。按 1 万、5 万、10 万条记录测初建、无变化重开、单条改动、搜索和重建。分别记录首屏前读取条数、宿主查询时间、首屏可见时间、峰值内存及磁盘增量。复测跨插件隔离、删除来源、断电恢复和分页一致性。

## 4. 让监视器说明帧去了哪里

4.3 的[监视器](../../apps/desktop/native/src/player/player_view/monitor.rs)已有约 800 ms 的媒体信息缓存，刷新时会同步读 mpv 属性。[呈现节奏统计](../../crates/openplayer-renderer/src/cadence.rs)可作为统一定义的起点。

**监视器界面。** 按 Ctrl+Shift+P 一次显示全部可用指标。解码器、帧率、提交间隔和丢帧放在前面，下方显示渲染路径、码率、短期趋势、内存和平台提供的计时信息。小窗口内可以滚动查看，标题保持可见。连续快进保留上次有效值并标注采样中，更换媒体时清空旧值。不可用的值显示「—」。

**采集方式。** 每个播放窗口只维护一份有界统计。播放线程只更新轻量计数和时间戳。低频采样器合并已有事件并发布带时间、媒体代次和单位的只读快照。面板、MCP 和获准插件共享快照，各自只读获准字段。停止最后一个订阅后关闭额外采样。慢读者不能阻塞播放。禁止为监视器逐帧分配、同步查询 IPC、等待 GPU、回读图像或写日志。

**测量方式。** 解码丢帧、mpv 输出丢帧、未消费即被覆盖、原始帧与生成帧提交、重复绘制分别计数。只有独立测量才能报告可见变化。用关闭、仅采样、显示面板、面板与外部读取并发四组对照，检查采样次数、重绘次数、CPU、内存、长帧和快进延迟。详见[测量计划](../../tools/benchmarks/4.4.0-plan.md)。

## 5. 平台工作按证据排序

| 优先级 | 调查与验证 | 回退条件 |
| --- | --- | --- |
| macOS ARM64 优先 | [4.3 开发期间的一次诊断](../../tools/benchmarks/4.3.0.md#apple-silicon)中，工作进程 8 秒产出 480 帧，界面取走 430 帧。先在正式版复测，再关联生产、取帧、GPUI 重绘、Metal 提交和完成。实屏 1×、真实 Retina 与高分辨率离屏分开报告 | 若减少覆盖导致排队延迟、内存或 CPU 上升，保留原调度。GPU 使用完成前禁止复用 IOSurface。保留隔离、读回和软件回退 |
| Linux 同步诊断 | 在 Wayland 下对比 Vulkan、DMA-BUF 槽位等待、纹理更新、合成与软件回退。另列 XWayland 与原生 X11 的覆盖 | 有可重复瓶颈才改对应环节。保留已验证的零额外布局路径和隔离模式 |
| Windows 稳定性回归 | D3D11 软硬解、续播、首秒帧间隔、拖入换片和循环。复测 NR 与 XeMFG 或 LSFG4 组合、倍率变化和全屏往返 | 如果共享改动造成卡死、黑屏、声音继续而画面停住，单独撤回对应改动 |

本轮保留各平台原生后端。暂缓引入第二播放内核、统一 GPU 后端、大规模预解码和破坏现有插件的协议改动。

## 6. Windows 和 Linux 上架计划

**4.4 的分发目标是用同一份源码，分别跑通首次安装、播放和同渠道升级。** 一个版本号可以对应多种安装包。商店审核进度独立记录，只有公开页面可访问且实包验证通过后，才在 README 增加安装按钮。

| 用户从哪里安装 | 谁更新主程序 | 「设置 → 关于」建议入口 |
| --- | --- | --- |
| Windows · GitHub 完整 EXE | 保留自定义安装器和轻量升级，运行库不匹配时下载完整包 | 检查更新 |
| Windows · Microsoft Store MSIX | Microsoft Store | 在 Microsoft Store 中查看 |
| Linux · GitHub AppImage 或 .deb | 沿用原包型升级 | 检查更新 |
| Linux · Flathub 的 Flatpak | 安装时选定的 Flatpak 软件源 | 在软件中心查看，无法跳转时说明更新方法 |
| Mac · GitHub DMG | 沿用现有完整包流程 | 检查更新 |

### 共同规则

- 在[定时检查](../../apps/desktop/native/src/player/player_view/update_flow.rs)及手动检查之前识别来源。Windows 核对包身份与发布者，Linux 核对 Flatpak 元数据和应用 ID，并扩展[现有识别](../../apps/desktop/native/src/unix_package.rs)。商店包不请求 GitHub 的主程序版本、跨主版本提示或安装包。来源不明时提示用户，禁止自动覆盖。
- 保留直接安装版的[原数据目录](../../apps/desktop/native/src/player/controller/preferences.rs)和键。商店版独立保存配置、数据库、缓存、插件和控制会话。首次运行可选择导入语言、外观和快捷键。文件授权、完全访问、插件许可、凭据和无痕数据不随偏好迁移。
- 主程序升级与插件分开管理。逐项审核 Wasm 插件、原生服务、模型和运行库下载。只开放该渠道允许且实测过的功能，说明缺失功能、网络依赖和权限。断开 GitHub 后应仍能启动、打开本地视频和接收渠道自身更新。

### Windows

1. **先验证已安装的 MSIX。** 在 Partner Center 确认名称、包身份和发布者。从同一候选提交分别生成[直接安装包](../../apps/desktop/scripts/build-windows.ps1)和 [Store MSIX](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/choose-distribution-path)。[MSIX 安装文件只读](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-behind-the-scenes)，[现有隔离启动](../../crates/openplayer-isolation/src/process.rs)会尝试调整程序和运行库的访问权限。先在干净账户验证首次预览、AppContainer 播放与按句柄读文件，再测更新后目录变化。不得要求管理员权限或改用完全访问。
2. **分开验证桌面集成。** 通过包声明处理文件关联和协议，核对[现有注册逻辑](../../apps/desktop/native/src/shell_preview/windows/registration.rs)。未首次启动、升级和卸载后分别检查资源管理器缩略图、右键、默认应用识别及 MCP 启动。两版按两种顺序安装、同时运行和分别卸载，另一版应能启动、更新且保留用户选择。
3. **小范围试发。** 核对[商店政策](https://learn.microsoft.com/en-us/windows/apps/publish/store-policies)、[许可与源码](../../NOTICE)、隐私页、支持地址、年龄分级和[目标市场](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/price-and-availability)。按[提交检查表](https://learn.microsoft.com/en-us/windows/apps/publish/store-readiness-checklist)测试受限受众安装 A 版，再由商店更新到 B 版。记录市场、语言和实际可用性。WinGet 后续可复用直接安装包。

### Linux

**两层权限各管一件事。** Flatpak 决定播放器能接触哪些桌面资源。OpenPlayer 决定一次解码能接触什么。用户选择一个文件夹后，媒体浏览器可以列出其中的影片，预览某一部影片的进程只应读到该文件。即使播放器能联网，本地预览进程也不应获得网络。

1. **更换启动方式，保留授权协议。** 直接安装版保留 [bubblewrap](../../crates/openplayer-isolation/src/bubblewrap.rs)。Flatpak 版先用 [Spawn 门户](https://github.com/flatpak/flatpak/blob/main/data/org.freedesktop.portal.Flatpak.xml)验证收紧权限的无网络子沙盒，复用[进程通信和文件描述符授权](../../crates/openplayer-isolation/src/linux.rs)。宿主通过[桌面门户](https://docs.flatpak.org/en/latest/sandbox-permissions.html)取得选择结果，按需交付只读文件。预览不继承音频和 GPU，主播放单独验证音频与图形权限。不能调用宿主机命令、开放整个家目录或自动切换完全访问。
2. **验证真实边界。** 用实包覆盖文件、目录、拖放、移动硬盘、外挂字幕、重启续播和撤权后重新选择。确认工作进程不能按路径重开输入、读写邻文件或配置、写输入、连接回环网络。检查超时和主程序退出后无残留。隔离不可用时阻止受影响操作并说明原因。仅硬件加速不可用时允许同一沙盒内软解。
3. **处理输出和依赖。** 单文件保存授权通常不足以在目标旁创建[锁和暂存文件](../../apps/desktop/native/src/player/capture/work.rs)。验证私有暂存后由宿主写入获准目标，覆盖截图、录制、片段导出和失败清理。单独验证录制修复所需的 FFmpeg 命令行工具，不能假定[媒体运行库](../../apps/desktop/scripts/build-media-runtime.sh)包含它或可以访问系统程序。
4. **两套桌面实测。** 在启用了 Flathub 的两种发行版上分别用 KDE Discover 和 GNOME Software 安装、从 A 升级到 B 并卸载。用同机 [AppImage](linux-vulkan.md) 对照硬解、Vulkan、DMA-BUF、软件回退、首帧、丢帧、CPU 与内存。覆盖 Wayland 和 X11，并记录缩略图、插件及 MCP 差异。
5. **准备人工送审。** 核对[原有打包](../../apps/desktop/scripts/build-linux.sh)、离线源码构建、依赖、许可、AppStream 和可验证的应用 ID。现有数据目录名 `dev.openplayer.app` 以通用词 `.app` 结尾，另选上架 ID。[Flathub 规则](https://docs.flathub.org/docs/for-app-authors/requirements)要求披露应用及打包中已知 AI 生成内容的范围。清单须由人工独立编写，投稿及评审沟通由人工完成。Snap 和发行版仓库暂缓。

### 上架素材与发布判断

- 中英文先行，再扩展到其余七种界面语言。首句说明视频和音频播放，正文自然介绍 MP4、MKV、外挂字幕、进度预览和播放列表。把可选插件与内置功能分开。用[商店字段](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/add-and-edit-store-listing-info)分别维护短介绍、功能、图注和支持地址。
- 每个平台用候选包和干净配置拍摄。首张展示原创人物片段与真实播放控件，后续展示音轨与字幕、播放列表和播放顺序。[Windows 截图](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/screenshots-and-images)使用原始 PNG，宣传横幅独立制作。[Linux 截图](https://docs.flathub.org/docs/for-app-authors/appdata-guidelines/quality-guidelines/)保留真实桌面外观。检查素材来源、可读性和私人路径。
- 每个渠道独立记录候选提交、包版本、测试结果、提交状态和公开链接。出现越权、数据损坏或跨渠道覆盖时暂停该渠道，保留原安装，修复后通过原渠道发更高版本。上架后按市场和语言观察搜索曝光、详情访问和安装转化，比较首图时保持其他文案不变。

## 完成检查

按[仓库检查](../../AGENTS.md#验证与发版)和[回归清单](regression-checks.md)逐项记录。每项提交应可独立构建和撤回。发布评审时同时提供三端测试范围、API 兼容结果、同机原始数据与变化说明。性能数字用作参考，功能故障、越权和数据丢失单独处理。
