# OpenPlayer 3.0 本地控制

[English](control-3.md) · [本地验收计划](roadmap-3.0.zh-CN.md) · [SDK 3](../plugins/native-sdk.md)

## 接入与撤回

1. 首次运行时 AI 关闭。要使用外部助手，在 **设置 → AI 接入** 单独选择 Codex、Claude Code、OpenCode 或 Pi。安装操作会配置所选客户端的 MCP 和两个 Skill。Pi 需要能读取其 `mcp.json` 的兼容适配器。播放器不会安装助手或适配器。
2. 打开总开关即可使用播放控制、设置、历史、本地媒体、字幕、抽帧、录制、导出和已启用插件，无需逐个授权或添加目录。客户端可能将内容发送到云端。无痕媒体和队列保持隐藏。保持播放器运行，首次注册后如客户端尚未发现 OpenPlayer，可重新连接 MCP。
3. 让助手安装插件时，使用 `plugin_catalog` 查看官方目录、插件中心已添加的源或本地 `.opplugin` 包。确认来源、版本和权限后，助手可通过 `plugin_install` 安装。3.1默认启用新安装的插件。只想安装时可告诉助手“安装后保持停用”，让它传入 `"enable": false` 并核对返回的 `enabled` 值。已安装的插件不会被覆盖。启用后配套指南会同步到已接入的助手。编写插件可使用 `openplayer-plugin-dev` 的离线 SDK 资料。
4. 关闭总开关会停止播放器的本地控制服务。客户端可保持连接，此时工具清单为空。移除客户端注册及受管 Skill 请使用相应的移除操作。已保存的本地任务独立运行，可在播放计划页取消。

## 3.2 起的连接与升级

客户端通过标准输入输出连接 `openplayer-mcp`。每次发现和调用工具都由当前播放器核心鉴权和处理。播放器重启、插件启停或无痕访问状态变化时，桥接程序会发送 `notifications/tools/list_changed`。支持该通知的客户端可以重新请求 `tools/list`。若客户端缓存了旧清单，可手动刷新。中断的操作不会自动重放。

Windows 常规升级保留已校验且版本兼容的桥接程序和连接。首次从旧版迁移、桥接程序本身更新或文件损坏时，安装器可能需要断开本安装目录下的连接。届时若客户端没有自动恢复，重新连接 OpenPlayer MCP 即可。

## 三个试用场景

**定时播放。** 无需开启 AI。打开本地文件，在 **设置 → 播放计划** 命名并保存当前队列。填入分钟数后选择定时播放或定时停止，在预览中核对时间再保存。播完退出使用集数。指定时刻启动已关闭的播放器需要单独注册系统任务，电脑仍需开机且用户已登录。

**跨插件播放墙。** 安装 IPTV 和多路播放墙，确认两者已启用，再配置频道源。参考[完整计划](../../crates/openplayer-automation/README.md)替换四个频道名。MCP 用 `automation` 预览和提交，在“高级 · 导入多步计划”手工导入时只粘贴 `args` 内的对象。保存后运行，核对四个画面和声音。停用播放墙后任务应在该步暂停。重新启用插件后再继续。执行结果不确定时先核实，避免重复导出。需要助手的步骤会等待外部结果。

**剧集整理。** 单独安装媒体库插件并确认已启用。在资源浏览器的文件夹菜单打开媒体库，先预览一集。向助手指定待整理目录。让助手估算字幕量并先给出一集带时间依据的标题和摘要，确认后再分批写入。已手工编辑的条目应保留。缺少字幕时可选择本地识别服务。抽帧默认返回内存中的 JPEG，可限定时间、尺寸、裁剪、质量及字节预算。

## 开发验证

在 Windows 恢复固定版本 libmpv，准备 FFmpeg、ffprobe 和独立插件仓库的十个本地包。两个脚本使用临时资料目录和测试媒体。

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
