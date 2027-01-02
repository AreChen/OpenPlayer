# Local control in OpenPlayer 4.x

[中文](control-3.zh-CN.md) · [Regression checks](regression-checks.md) · [SDK 3](../plugins/native-sdk.md)

## Connect and revoke

1. AI access starts disabled. In **Settings → AI access**, register Codex, Claude Code, OpenCode or Pi individually. Registration writes MCP settings and two Skills. Pi requires an adapter that reads its `mcp.json`. Obtain the client and adapter separately.
2. Turn on AI access to allow playback, settings, history, local media, subtitles, frame reads, recording, exports and enabled plugins. No additional folder or plugin grants are required. External clients may send content to cloud services. Private media and queues stay hidden. Your assistant can open the player when closed. Reconnect OpenPlayer MCP if the client misses a bridge upgrade.
3. Inspect official or configured catalogs or a local `.opplugin` with `plugin_catalog`. Check source, version and permissions before requesting `plugin_install`. `plugin_install` enables new plugins by default. To install without enabling, ask your assistant to pass `"enable": false`. Check the returned `enabled` value. Existing packages cannot be overwritten. Guides sync on activation. Use `openplayer-plugin-dev` for offline SDK material.
4. Turning off access stops the desktop control service. Connected clients see an empty tool list. Use Remove for the corresponding registration and managed Skills. Cancel saved local tasks separately under Plans.

## Connections and upgrades

When AI access is enabled, the MCP bridge advertises core tools even while the player is closed. Discovery never opens a window. The bridge sends `notifications/tools/list_changed` for live changes. Clients that cache discovery can use `plugin_list` and `plugin_call` for the target instance.

Regular Windows installations use Explorer to open an independent player. Playback can continue after the assistant exits. On reconnect, list windows first. Each live control session keeps its `instanceId` until the window closes or AI access is disabled. A separate launch request ID matches the window to the request that opened it.

1. Use `player_instances` to list controllable windows with their titles, loading and playback state, and position. Private windows are omitted.
2. Call `player_launch` with `{}` to start the player or reuse a single instance. Use `{"newInstance":true}` to open another independent player. Wait up to 20 seconds for `ready: true` and retain the returned `instanceId`.
3. Pass `instanceId` as a top-level tool argument. Multiple instances require an explicit choice. Expired IDs are rejected. Read `mediaGeneration` using `player_state` on that instance before calling `playback` with `pause`, `play` or `stop`.
4. Use `player_close` to exit the target instance. Optionally include `mediaGeneration` to guard against a changed video. Active recordings, recording finalization and pending exports block closure. A `closed: true` reply confirms the control session has exited. Preferences, history and installed plugins remain shared within the profile.

### Desktop preferences

On 4.5.1 and later the running desktop advertises `player_settings`. Refresh tool discovery after launch. Pass the chosen `instanceId` alone for the supported settings, with `key` for one description, or with both `key` and `value` to change one setting. Read it again to verify. Example inputs below omit the instance ID.

- `{"key":"seekMedium","value":{"unit":"frames","amount":12}}` changes one jump. Use seconds or frames independently for seekShort, seekMedium and seekLong.
- `{"key":"wheelSensitivity","value":125}` changes both wheel and touchpad sensitivity. Use any whole percentage within the returned limits. Use `shortcut.seekMediumForward` with an unused chord such as `Ctrl+ArrowRight`. Conflicts are rejected.
- `browserAppend` shows a dedicated Add to playlist button in the media browser footer. When off, use the arrow next to Open selected. The main playback bar is unaffected. Disabling `restoreQueue` also clears the saved startup list.
- On 4.5.2+, `showFilename` shows the local video filename with the playback controls by default. Set `filenamePosition` to `topLeft`, `aboveTimeline` (default) or `inBar`. Set `filenameSize` to an integer from 10 to 22 logical pixels (default 12) for all three positions. Hiding the filename keeps both settings.

The shared preference rows supply defaults and constraints. This tool excludes private playback, sandbox policy, credentials, device identifiers, system registration and plugin data. Theme and plugin operations keep their own tools. The original `setting_set` still handles playback values.

### Performance monitor

Starting in 4.5.0, read the background opacity from `player_state.monitorOpacity`. Use `setting_set` with `{"key":"monitorOpacity","value":0.85}` to restore the default. Only the monitor background changes. The text, playback bar and other panels keep their opacity.

`player_monitor` controls the same overlay as **Ctrl+Shift+P** on Windows, macOS and Linux. Pass the chosen `instanceId` and `"visible":true` to show it or `"visible":false` to hide it. Repeating a request is safe. Omit `visible` to query `enabled` and `visible`. The video wall and expanded plugin workspaces temporarily hide an enabled monitor. `player_state.monitorVisible` reports the effective visibility.

`player_diagnostics` reads `videoBitrateBps` and `audioBitrateBps` without opening the overlay. These are recent packet rates from libmpv in bits per second. Video updates depend on keyframe spacing. Unavailable measurements return `null` and display as **—**. The overlay adds presentation and decoder drops together. MCP reports them separately as `droppedFrames` and `decoderDroppedFrames`. Windows also shows D3D11 output and presentation data when available.

Upgrades within a profile refresh managed MCP registrations and Skills. Enabling AI access in the regular desktop also checks for clients registered by an OpenPlayer test profile under the same user data directory. A transfer requires a matching receipt, command, configuration paths and Skill hashes. It updates plugin guides for the current profile and preserves disabled clients and unrelated settings. Deleted registrations stay deleted. Edited commands and Skills are left untouched.

The bundled [MCP bridge](../../crates/openplayer-control/Cargo.toml) lists `player_monitor` even while the desktop is closed. With older bridges, start the desktop and refresh the tool list first.

Routine Windows upgrades preserve verified, compatible bridge binaries and their connections. Migration from legacy builds, bridge updates and repairs can disconnect clients using that installation. Reconnect OpenPlayer MCP if your client does not reconnect automatically.

## Three scenarios

**Schedule playback.** AI access can remain off. Open local files and save the current queue under **Settings → Plans**. Enter minutes for delayed play or stop, or an episode count for exit. Review before saving. Launching a closed player at a particular time requires a separate OS registration and an active user session. This does not wake the computer.

**Compose a wall.** Install IPTV and the multi-stream wall, check that both are enabled and configure a subscription. Replace the four channel names in the [workflow example](../../crates/openplayer-automation/README.md). Use `automation` for preview and save. Under Advanced, paste just the inner `args` object. Verify four tiles and the selected audio source. Disable the wall, run again and check the failed step. Restore access and resume. Check uncertain effects before continuing to avoid repeating exports. Assistant steps wait for an external result.

**Organize episodes.** Install the separate library plugin and preview one episode through the browser folder menu. Specify the folder to process. Ask for a subtitle size estimate and a timestamped sample title and summary before approving a batch. Keep manual edits. Missing text can use a separately authorized local transcription provider. In-memory JPEG sampling supports time, size, crop, quality and byte limits.

## Windows verification

Restore pinned libmpv and prepare FFmpeg, ffprobe and the ten sibling plugin archives. The scripts use temporary profiles and test media. For the control test, put the current packages in `../openplayer-plugins/native/target/packages-v3` or pass their directory with `--packages`. The test starts the desktop from two MCP clients, checks that only one window opens and verifies control after one client exits.

~~~powershell
cargo build --locked --release -p openplayer-desktop --bin openplayer-desktop --example prepare_plugin_fixture -p openplayer-control --bin openplayer-mcp
python -B apps/desktop/scripts/test-control.py --plugins
python -B apps/desktop/scripts/test-automation.py
~~~
