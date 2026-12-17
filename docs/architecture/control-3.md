# Local control in OpenPlayer 3.0

[中文](control-3.zh-CN.md) · [Acceptance plan](roadmap-3.0.md) · [SDK 3](../plugins/native-sdk.md)

## Connect and revoke

1. AI access starts disabled. In **Settings → AI access**, register Codex, Claude Code, OpenCode or Pi individually. Registration writes MCP settings and two Skills. Pi requires an adapter that reads its `mcp.json`. Obtain the client and adapter separately.
2. Enable local control and grant only the required folders and scopes. Restart the client and keep OpenPlayer running. Ask the assistant to pause if playing and verify the result. Refresh state after changing media. Keep the stdio companion beside the desktop executable.
3. Before sharing subtitles, images or audio/video, check whether the client sends them to a cloud service. Folder access alone does not grant text, frames, export or recording. Private media and queues are hidden.
4. Install and enable plugins in the plugin center. Grant each separately for assistant access. The `openplayer` index links authorized plugin guides. Check tool discovery after revocation or deactivation. The `openplayer-plugin-dev` Skill includes offline SDK material. Updates synchronize managed registrations and guides. Review conflicts before repairing edited files.
5. Disable access to end the session. Use Remove for the corresponding registration and managed Skills. Cancel saved local tasks separately under Automation.

## Three scenarios

**Schedule playback.** Add a local folder without turning on AI. Open local files and save the current queue under **Settings → Automation**. Enter minutes for delayed play or stop, or an episode count for exit. Review before saving. Launching a closed player at a particular time requires a separate OS registration and an active user session. This does not wake the computer.

**Compose a wall.** Install IPTV and the multi-stream wall, configure a subscription and grant access. Replace the four channel names in the [workflow example](../../crates/openplayer-automation/README.md). Use `automation` for preview and save. For manual import paste just the inner `args` object. Verify four tiles and the selected audio source. Disable the wall, run again and check the failed step. Restore access and resume. Check uncertain effects before continuing to avoid repeating exports. Assistant steps wait for an external result.

**Organize episodes.** Install the separate library plugin and preview one episode through the browser folder menu. Grant the test folder, library and required content. Ask for a subtitle size estimate and a timestamped sample title and summary before approving a batch. Keep manual edits. Missing text can use a separately authorized local transcription provider. In-memory JPEG sampling supports time, size, crop, quality and byte limits.

## Windows verification

Restore pinned libmpv and prepare FFmpeg, ffprobe and the ten sibling plugin archives. The scripts use temporary profiles and test media.

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
