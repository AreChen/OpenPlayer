# OpenPlayer 4.x 本地控制

[English](control-3.md) · [回归检查](regression-checks.md) · [SDK 3](../plugins/native-sdk.md)

## 接入与撤回

1. 首次运行时 AI 关闭。要使用外部助手，在 **设置 → AI 接入** 单独选择 Codex、Claude Code、OpenCode 或 Pi。安装操作会配置所选客户端的 MCP 和两个 Skill。Pi 需要能读取其 `mcp.json` 的兼容适配器。播放器不会安装助手或适配器。
2. 打开总开关即可使用播放控制、设置、历史、本地媒体、字幕、抽帧、录制、导出和已启用插件，无需逐个授权或添加目录。客户端可能将内容发送到云端。无痕媒体和队列保持隐藏。播放器关闭时也可以让助手直接打开它。旧版桥接程序升级后，如客户端没有自动重连，请重新连接 OpenPlayer MCP。
3. 让助手安装插件时，使用 `plugin_catalog` 查看官方目录、插件中心已添加的源或本地 `.opplugin` 包。确认来源、版本和权限后，助手可通过 `plugin_install` 安装。新安装的插件默认启用。只想安装时可告诉助手“安装后保持停用”，让它传入 `"enable": false` 并核对返回的 `enabled` 值。已安装的插件不会被覆盖。启用后配套指南会同步到已接入的助手。编写插件可使用 `openplayer-plugin-dev` 的离线 SDK 资料。
4. 关闭总开关会停止播放器的本地控制服务。客户端可保持连接，此时工具清单为空。移除客户端注册及受管 Skill 请使用相应的移除操作。已保存的本地任务独立运行，可在播放计划页取消。

## 连接与升级

在同一配置目录升级时，OpenPlayer 会更新已安装的 MCP 和 Skill。正式版开启 AI 接入后，还会检查客户端是否仍指向同一用户数据目录下的 OpenPlayer 测试版。仅当测试版安装记录、命令、配置位置和 Skill 文件校验一致时，才将注册迁移到正式版，并按当前启用的插件更新指南。客户端的停用状态和其他设置会保留。已删除的注册不会自动恢复，手动修改过的命令和 Skill 不会被覆盖。

开启 AI 接入后，即使播放器已关闭，MCP 也会列出核心工具。查询工具和窗口列表不会启动播放器。客户端会收到 `notifications/tools/list_changed` 通知。若客户端缓存了工具列表，可使用 `plugin_list` 和 `plugin_call` 查询和调用当前实例的插件。

Windows 正式安装版通过资源管理器启动独立窗口。助手退出后，播放器可继续运行。助手重新连接时先查询窗口列表，同一控制会话的 `instanceId` 保持不变。窗口关闭或关闭 AI 接入后，旧 ID 失效。启动请求标识只用于确认哪个新窗口响应了请求，不用它控制播放。

1. 用 `player_instances` 查看可控制的窗口及其标题、加载状态、播放状态和进度。无痕窗口不显示。
2. 调用 `player_launch` 并传入 `{}`，启动播放器或复用唯一的实例。需要单独打开另一个播放器时传入 `{"newInstance":true}`。最多等待 20 秒。返回 `ready: true` 后保留 `instanceId`。
3. 将 `instanceId` 放在工具参数的最外层。多个实例同时运行时必须明确指定目标。过期 ID 会返回错误。播放前用 `player_state` 读取当前实例的 `mediaGeneration`，再用 `playback` 的 `pause`、`play` 或 `stop` 暂停、恢复或停止媒体。
4. `player_close` 关闭指定播放器，可附带 `mediaGeneration` 避免误关已切换的视频。录制、录制收尾或导出未完成时拒绝关闭。返回 `closed: true` 表示该实例的控制会话已退出。共享的设置、历史和插件安装仍属于同一个用户配置目录。

### 桌面设置

4.5.1 起，运行中的播放器提供 `player_settings`。启动后刷新工具列表。只传目标窗口的 `instanceId` 可获取可控项，带上 `key` 查询单项，再带上 `value` 修改该项。修改后再次查询核对。下列示例省略窗口 ID。

- `{"key":"seekMedium","value":{"unit":"frames","amount":12}}` 将中跳设为 12 帧。seekShort、seekMedium、seekLong 可分别按秒或帧设置。
- `{"key":"wheelSensitivity","value":125}` 同时调整滚轮与触控板灵敏度。可在返回的范围内使用任意整数百分比。为 `shortcut.seekMediumForward` 绑定快捷键时，应使用未占用的组合，如 `Ctrl+ArrowRight`。冲突时拒绝覆盖。
- `browserAppend` 控制「打开媒体」窗口底部的独立添加按钮，关闭后仍可从「打开所选」旁的箭头添加，不影响主播放栏。关闭 `restoreQueue` 也会清除上次启动列表。
- 4.5.2 起，`showFilename` 控制本地视频文件名是否随播放控件显示，默认开启。`filenamePosition` 支持 `topLeft`、`aboveTimeline`（默认）和 `inBar`。三个位置共用 `filenameSize`，取 10 到 22 的整数，默认 12 逻辑像素。关闭后保留位置和大小。

默认值、范围和选项来自原生设置行。通用接口不暴露无痕、沙盒权限、凭据、设备标识、系统注册或插件数据。主题和插件继续使用专用工具，原有 `setting_set` 仍可调整音量等播放参数。

### 性能监视器

从 4.5.0 起，`player_state.monitorOpacity` 返回监视器的背景不透明度。向 `setting_set` 传入 `{"key":"monitorOpacity","value":0.85}` 可还原默认值。该设置只调整监视器背景，文字、播放栏和其他面板的不透明度保持不变。

Windows、macOS 和 Linux 上的 `player_monitor` 与 **Ctrl+Shift+P** 控制同一个面板。传入目标窗口的 `instanceId` 和 `"visible":true` 显示面板，传入 `"visible":false` 隐藏。重复请求不会反转开关。省略 `visible` 可查询开关状态 `enabled` 和实际显示状态 `visible`。多路播放墙和展开的插件工作区会暂时隐藏面板。`player_state.monitorVisible` 也能查询实际显示状态。

无需打开面板，就能通过 `player_diagnostics` 读取 `videoBitrateBps` 和 `audioBitrateBps`。两项均为 libmpv 根据近期媒体包估算的码率，单位是比特每秒。视频码率的更新频率取决于关键帧间隔。暂无数据时返回 `null`，面板显示 **—**。面板合计显示呈现和解码丢帧，MCP 分别以 `droppedFrames` 和 `decoderDroppedFrames` 返回。Windows 还会在数据可用时显示 D3D11 输出和呈现指标。

随附的 [MCP 桥接程序](../../crates/openplayer-control/Cargo.toml)在桌面未运行时也会列出 `player_monitor`。旧版桥接需先启动桌面，再刷新工具列表。

Windows 常规升级保留已校验且版本兼容的桥接程序和连接。首次从旧版迁移、桥接程序本身更新或文件损坏时，安装器可能需要断开本安装目录下的连接。届时若客户端没有自动恢复，重新连接 OpenPlayer MCP 即可。

## 三个试用场景

**定时播放。** 无需开启 AI。打开本地文件，在 **设置 → 播放计划** 命名并保存当前队列。填入分钟数后选择定时播放或定时停止，在预览中核对时间再保存。播完退出使用集数。指定时刻启动已关闭的播放器需要单独注册系统任务，电脑仍需开机且用户已登录。

**跨插件播放墙。** 安装 IPTV 和多路播放墙，确认两者已启用，再配置频道源。参考[完整计划](../../crates/openplayer-automation/README.md)替换四个频道名。MCP 用 `automation` 预览和提交，在“高级 · 导入多步计划”手工导入时只粘贴 `args` 内的对象。保存后运行，核对四个画面和声音。停用播放墙后任务应在该步暂停。重新启用插件后再继续。执行结果不确定时先核实，避免重复导出。需要助手的步骤会等待外部结果。

**剧集整理。** 单独安装媒体库插件并确认已启用。在资源浏览器的文件夹菜单打开媒体库，先预览一集。向助手指定待整理目录。让助手估算字幕量并先给出一集带时间依据的标题和摘要，确认后再分批写入。已手工编辑的条目应保留。缺少字幕时可选择本地识别服务。抽帧默认返回内存中的 JPEG，可限定时间、尺寸、裁剪、质量及字节预算。

## 开发验证

在 Windows 恢复固定版本 libmpv，准备 FFmpeg、ffprobe 和独立插件仓库的十个本地包。两个脚本使用临时资料目录和测试媒体。控制测试默认从 `../openplayer-plugins/native/target/packages-v3` 读取当前插件包，可用 `--packages` 指定目录。测试会让两个 MCP 客户端同时启动播放器，核对只打开一个窗口，并在其中一个客户端退出后继续控制播放器。

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
