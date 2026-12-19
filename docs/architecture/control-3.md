# Local control in OpenPlayer 3.0

[中文](control-3.zh-CN.md) · [Acceptance plan](roadmap-3.0.md) · [SDK 3](../plugins/native-sdk.md)

## Connect and revoke

1. AI access starts disabled. In **Settings → AI access**, register Codex, Claude Code, OpenCode or Pi individually. Registration writes MCP settings and two Skills. Pi requires an adapter that reads its `mcp.json`. Obtain the client and adapter separately.
2. Turn on AI access to allow playback, settings, history, local media, subtitles, frame reads, recording, exports and enabled plugins. No additional folder or plugin grants are required. External clients may send content to cloud services. Private media and queues stay hidden. Keep OpenPlayer running. Reconnect MCP if the client misses the initial registration.
3. Inspect official or configured catalogs or a local `.opplugin` with `plugin_catalog`. Check source, version and permissions before requesting `plugin_install`. In OpenPlayer 3.1, `plugin_install` enables new plugins by default. To install without enabling, ask your assistant to pass `"enable": false`. Check the returned `enabled` value. Existing packages cannot be overwritten. Guides sync on activation. Use `openplayer-plugin-dev` for offline SDK material.
4. Turning off access stops the desktop control service. Connected clients see an empty tool list. Use Remove for the corresponding registration and managed Skills. Cancel saved local tasks separately under Plans.

## Connections and upgrades since 3.2

The client keeps a stdio connection to `openplayer-mcp`. Each discovery request and tool call goes to the current desktop for authorization and execution. The bridge sends `notifications/tools/list_changed` when the desktop restarts, plugins change or privacy settings affect access. Clients can request `tools/list` again. Refresh manually if the client caches the list. Interrupted calls are never replayed automatically.

Routine Windows upgrades preserve verified, compatible bridge binaries and their connections. Migration from legacy builds, bridge updates and repairs can disconnect clients using that installation. Reconnect OpenPlayer MCP if your client does not reconnect automatically.

## Three scenarios

**Schedule playback.** AI access can remain off. Open local files and save the current queue under **Settings → Plans**. Enter minutes for delayed play or stop, or an episode count for exit. Review before saving. Launching a closed player at a particular time requires a separate OS registration and an active user session. This does not wake the computer.

**Compose a wall.** Install IPTV and the multi-stream wall, check that both are enabled and configure a subscription. Replace the four channel names in the [workflow example](../../crates/openplayer-automation/README.md). Use `automation` for preview and save. Under Advanced, paste just the inner `args` object. Verify four tiles and the selected audio source. Disable the wall, run again and check the failed step. Restore access and resume. Check uncertain effects before continuing to avoid repeating exports. Assistant steps wait for an external result.

**Organize episodes.** Install the separate library plugin and preview one episode through the browser folder menu. Specify the folder to process. Ask for a subtitle size estimate and a timestamped sample title and summary before approving a batch. Keep manual edits. Missing text can use a separately authorized local transcription provider. In-memory JPEG sampling supports time, size, crop, quality and byte limits.

## Windows verification

Restore pinned libmpv and prepare FFmpeg, ffprobe and the ten sibling plugin archives. The scripts use temporary profiles and test media.

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
