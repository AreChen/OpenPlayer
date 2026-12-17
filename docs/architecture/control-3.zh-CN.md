# OpenPlayer 3.0 本地控制

[English](control-3.md) · [本地验收计划](roadmap-3.0.zh-CN.md) · [SDK 3](../plugins/native-sdk.md)

## 接入与撤回

1. 首次运行时 AI 关闭。要使用外部助手，在 **设置 → AI 接入** 单独选择 Codex、Claude Code、OpenCode 或 Pi。安装操作会配置所选客户端的 MCP 和两个 Skill。Pi 需要能读取其 `mcp.json` 的兼容适配器。播放器不会安装助手或适配器。
2. 打开本机控制开关，按需添加目录和授权。重启客户端，保持播放器处于运行状态。先问“当前是否在播放？如果正在播放，请暂停并复查”。换片后应重新读取状态。MCP 通过本机标准输入输出连接播放器，启动程序和播放器需放在同一目录。
3. 授权字幕、画面或音视频前，确认客户端是否将内容发送至云端。添加目录并不自动开放字幕、抽帧、导出或录制。无痕媒体和队列保持隐藏。
4. 插件中心负责安装和启用插件。在 AI 接入页另行授权插件，授权后配套指南加入 `openplayer` 索引。停用或撤权后重新检查工具列表。开发插件时使用 `openplayer-plugin-dev`，其中包含离线 SDK 资料。升级会同步已受管的配置和指南。遇到手工改动请先检查冲突再修复。
5. 关闭控制开关可停止本机会话。要移除客户端注册及受管 Skill，使用对应客户端的移除操作。已保存的本地任务独立运行，如需停止，请在自动化页取消。

## 三个试用场景

**定时播放。** 在 AI 接入中添加本地视频目录，无需开启 AI。打开本地文件，在 **设置 → 自动化** 命名并保存当前队列。填入分钟数后选择定时播放或定时停止，在预览中核对时间再保存。播完退出使用集数。指定时刻启动已关闭的播放器需要单独注册系统任务，电脑仍需开机且用户已登录。

**跨插件播放墙。** 安装 IPTV 和多路播放墙，配置频道源并授权。参考[完整计划](../../crates/openplayer-automation/README.md)替换四个频道名。MCP 用 `automation` 预览和提交，手工导入时只粘贴 `args` 内的对象。保存后运行，核对四个画面和声音。停用播放墙后任务应在该步暂停。恢复插件和授权后再继续。执行结果不确定时先核实，避免重复导出。需要助手的步骤会等待外部结果。

**剧集整理。** 单独安装并启用媒体库插件。在资源浏览器的文件夹菜单打开媒体库，先预览一集。对助手只授权测试目录、媒体库和所需内容。让助手估算字幕量并先给出一集带时间依据的标题和摘要，确认后再分批写入。已手工编辑的条目应保留。缺少字幕时可另行授权本地识别服务。抽帧默认返回内存中的 JPEG，可限定时间、尺寸、裁剪、质量及字节预算。

## 开发验证

在 Windows 恢复固定版本 libmpv，准备 FFmpeg、ffprobe 和独立插件仓库的十个本地包。两个脚本使用临时资料目录和测试媒体。

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
