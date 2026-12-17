# Rust plugin SDK 3

SDK 3.0.0 supports both API 2 and API 3 packages. This guide describes the local 3.x development build. Existing Wasm exports, service framing and native video ABI remain unchanged. API 2 packages have no AI tool access. When updating Rust source that constructs a manifest or view response with a struct literal, supply the new fields or append `..Default::default()`. `API_VERSION` remains 2 for legacy guests. Select `API_VERSION_3` explicitly.

## API 3 manifests and tools

Start with the [capture example](../../crates/openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json) and its [bundled guide](../../crates/openplayer-plugin-sdk/examples/skills/smart-capture/SKILL.md). For a new Wasm project run `openplayer-plugin new example.stream example-stream --ai`. Omit `--ai` to create a plugin with AI support disabled.

Every API 3 manifest declares `"apiVersion": 3`, a stable 3.x `minimumHostVersion` such as `"3.0.0"` and an explicit boolean in `ai.supported`. The loader compares the largest of the package and action minimums using semantic version precedence. The following declaration keeps a local capability available without exposing a plugin guide to an assistant.

~~~json
{
  "ai": { "supported": false },
  "requires": [{ "capability": "example.frame.save", "version": "^1.0" }]
}
~~~

For `"supported": true`, supply a relative `ai.skill` such as `SKILL.md` or `skills/example/SKILL.md` and at least one tool. The guide must be a single nonempty UTF-8 Markdown file up to 64 KiB. Use forward slashes and portable directory names. Links through the filesystem, parent components, script attachments and undeclared ZIP entries are rejected. Installation, activation and permission to share content with an assistant are separate decisions. A guide never authorizes access. The host must withdraw tools and guides on disable, revocation or uninstall.

The [tool contract](../../crates/openplayer-plugin-sdk/src/tools.rs) supports up to 32 entries each in `tools`, `provides` and `requires`. Use lowercase IDs with dot-separated segments starting with a letter. Digits and hyphens are allowed after the initial letter. A tool has a unique `id`, a declared `action` ID, bilingual `description`, `permissions`, `inputSchema`, `outputSchema` and 1–8 examples with `input` and `output`. Include the action permission and any other permissions needed by that tool. Every permission must appear in the package manifest.

Both schemas are closed JSON objects. Supply `type: "object"`, `properties` and `additionalProperties: false`. List mandatory fields in `required`. Field types include `boolean`, `number`, `integer`, `string` (optional `enum` and `maxLength`), `array` (required `items`, optional `maxItems`) and nested closed objects. The [validator](../../crates/openplayer-plugin-sdk/src/tool_schema.rs) limits depth to eight levels below the root, properties to 64 per object, strings to 65,536 characters, arrays to 512 items and each encoded input or output to 256 KiB. It rejects unknown keywords and references.

Each provider declares a `capability`, interface `version` and local `tool`. A consumer declares the same capability and a Cargo-style version requirement. Pass a `CapabilityRequest` with the capability, input and optional one-time provider ID. The host supplies the chosen provider and both active package approvals to `PluginRegistry::resolve_capability`. This checks the requirement and input before creating a `ToolRequest`. A changed provider, stale approval or mismatched version stops resolution. The caller must check grants, media scope, cancellation and deadlines before dispatch and delivery. Never substitute a remote provider after a local failure.

`resolve_tool` checks the action selector and rejects redirects. It resolves an action without executing it. For a Wasm view, `dispatch_tool_view` accepts an approved `ViewEvent::Tool { request }` targeting that action. Only the tool's permissions apply. Return `ViewResponse.result` with a `ToolResult` tagged by `status`. Use `accepted` for a pending host command, `succeeded` with schema-validated `output`, `cancelled`, or `failed` with a short `message`. A successful tool response can save state with `storage`. The ordinary view dispatch path rejects tool events.

## Native pages and media

The [page model](../../crates/openplayer-plugin-sdk/src/pages.rs) represents a virtual list or grid with 1–16 columns. The host reduces the number of columns in narrow sidebars. Return a single `Component::Page { page }` with `nativeView`. Supply the page ID, title, layout, zero-based offset, total count and up to 256 visible items. Each item has a unique click ID across the view, title and optional detail, image handle and child page ID. An item sends its child page ID in `ViewEvent::Click` if provided, otherwise its own ID. Use ordinary buttons for back, previous and next, and return the requested window. A `PageRequest` specifies the exact window to validate.

| Permission | Scope |
|---|---|
| `mediaList` and `browserSelection` | List an authorized folder with `ListMedia { folder, offset, limit }`. The limit is 1–256. The initial browser folder event can request exactly its selected folder. The host returns JSON `MediaList { items, total }` in `Completed.text`. Request playback with `PlayMedia { id }` using a host-issued ID. |
| `playbackRead` | Read authorized playback progress. A media item carries `id`, `name`, `positionMs` and `durationMs`. |
| `frameRead` | Request read access to frame content within a host-authorized scope. Saving screenshots or recording still requires `capture`. |
| `storage` | A view can save 16 KiB of preferences. With `mediaList` the limit is 512 KiB and a completed listing can save its data. |

For a library view declare `nativeView`, `storage`, `mediaList` and `browserSelection`. Register a `browserFolder` contribution so the user can select a directory and open the view there. A manual scan is limited to the selected directory. Set the image handle to a returned media ID and declare `frameRead` for automatic grid thumbnails. The [host](../../apps/desktop/native/src/player/player_view/plugins/views/library.rs) keeps the plugin's bounded data and its private ID-to-path mapping together in a separate redb file per plugin ID. Existing API 2 preferences use the original store. When uninstalling a library, choose whether to keep its data or remove that database.

External library calls require AI access and an enabled plugin. Local media paths are checked for unsupported types, nonlocal prefixes and parent traversal. Background scans check cancellation and the original session before saving. Private sessions and residual private queues block assistant requests.

Use `plugin_catalog` to inspect the official catalog, a configured `source` or a local `path`. Call `plugin_install` with the returned `id`, optional pinned `version` and the same source or path. New packages start disabled unless the user requests `enable: true`. This direct operation cannot run inside a saved plan and does not replace existing packages. Check the `installed` array in `plugin_list` before retrying.

The Windows x64 integration test uses an independently built Wasm library and temporary files. It verifies scanning a preview, saving, querying, editing, resolving a play request and rejecting a revoked directory. Set `OPENPLAYER_TEST_LIBRARY` to the packaged media library and run `cargo test --locked -p openplayer-desktop --lib -- views::library:: --include-ignored`. Verify native rendering, actual playback and device-specific actions on each target separately.

## Installation and discovery

OpenPlayer 2.0.1 introduced native plugins. This guide covers the API in the current player source. Expand a row in **Settings → Plugins** to see its description, source, permissions and actions. [Release notes](../releases/v2.0.1.md)

Since 2.3.0 the desktop ships the SDK host and no plugin packages. Open **Settings → Plugins → Discover** to fetch compatible stable releases from [the official repository](https://github.com/AreChen/openplayer-plugins/releases). Install individual packages, review their permissions and enable them. On upgrade, reinstall the former bundled tools you use. Saved preferences and runtime directories remain in place. Inspector belongs to the CLI examples and test suite.

Discover requests the latest stable release's `catalog-v3.json`. A missing index or an index without compatible entries permits fallback to `catalog-v2.json`. When both are absent, the player checks individual release manifests. An invalid digest or identity fails validation. Each index schema matches its manifest API. The player checks source, stable tag, manifest hash, unique ID and asset metadata. For AI-enabled packages the entry includes `skill` with `name`, byte `size` and `sha256:`-prefixed `digest`. The release guide asset for `example.opplugin.json` is `example.SKILL.md`. Installation verifies module and guide bytes before writing them. Keep the ZIP's internal guide at the declared relative path. See the [catalog parser](../../crates/openplayer-plugin-runtime/src/updates/catalog/index.rs).

For an update, the plugin ID, owner, repository and manifest filename must match. The plugin version must be newer and match its stable release tag. The installed package is checked again before applying the update. A changed guide, manifest or executable invalidates the prior approval. Rollback restores the previous package and its guide. Search tags never grant permissions.

| Optional plugin | Actions |
| --- | --- |
| [Segment Export](https://github.com/AreChen/openplayer-plugins/tree/main/native/segment-export) | Mark a local video range and export H.264 to MP4 or MKV. |
| [IPTV](https://github.com/AreChen/openplayer-plugins/tree/main/native/iptv) | Load a direct M3U URL, search groups and channels, then click the current channel to cycle sources. |
| Network Stream | Open the player's stream URL dialog and play a network source. |
| Capture Tools | Save PNG, JPEG or WebP screenshots and record the current media as MKV, MP4 or TS. The camera button opens the capture panel. |
| Subtitle Typography | Extend **Tracks & Subtitles** with font, size, scale, letter spacing, position, color, outline and shadow controls. A Rust guest also offers three quick scale presets in **Settings → Plugins**. |
| XeMFG | Open the player's CUDA XeMFG settings on Windows x64. |
| DLSS NR | Open the player's neural rendering settings on Windows x64. |

## Session and caption views in 2.4

Set `minimumHostVersion` to `2.4.0` on an API 2 Wasm view. The [typed commands](../../crates/openplayer-plugin-sdk/src/view.rs) and [session types](../../crates/openplayer-plugin-sdk/src/sessions.rs) use the existing view buffer and event exports. A sidebar can collapse without losing its active view. Drag its left edge to resize it. The host remembers width per plugin outside private sessions. Keep `state` ephemeral and use `save` only for non-sensitive preferences.

| Permission | Request | Behaviour |
|---|---|---|
| `nativeView`, `videoSessions` | `ViewCommand::Sessions` | Only a sidebar can own viewports. `PickFiles` opens a native picker and never shares paths with the guest. The limit is 16 active sources per view. |
| Also `openStream` | `SessionCommand::Add` | Accepts HTTP(S), RTSP(S) and RTMP(S) addresses. Use a space-separated list in the official wall. |
| `playbackRead`, `playbackSeek` | `Seek` | Seek the current media in milliseconds within its duration. |
| `subtitleRead` | `Transcript` | Returns a JSON array of `TranscriptLine` in `Completed.text` for local video. Select an external SRT/VTT or use current live cues. |

`Layout` with 0 (automatic) or 1–4 columns can run on open. `Configure` may also run on open with the same columns, plus the booleans `gapless`, `statistics` and `subscribe`. Other commands require a click. For example, a click can return the following command.

```json
{"type":"sessions","command":{"op":"add","urls":["https://example.org/live.m3u8"]}}
```

Use `Subscribe` to receive `ViewEvent::Sessions` with IDs, states, selected audio, position, dimensions, source FPS, video bitrate and buffered milliseconds. A regular snapshot is coalesced to at most once per second. Changes to membership or ordering may trigger an immediate refresh. Treat unavailable metadata as zero. No filenames, URLs, headers or keys are included. Use IDs only for the current view. A null ID on Focus mutes all, on Zoom restores the grid, and on Pause, Seek or Close applies to the group. Group seeking skips streams. Swap takes two IDs. Retry restarts a single source. Statistics toggles native labels.

The 2.4 view protocol adds three optional components.

- `Tabs { items, active }` pins a single row of two to five localized tabs above the scroll area. Each item is a pair of click ID and label. The active index is zero-based. Return the next tab and its body in response to the click.
- `TextBlock { id, text }` displays up to 16 KiB of text with line breaks and a native copy button. Only the user can initiate a copy.
- `SessionRow { id, session, detail }` requires `videoSessions`. Pass a current session ID and localized status. The host renders the audio indicator, display name, resolution and time, and returns only the click ID. Guest code must handle a session closing before a click arrives.

Closing a view, disabling its plugin or entering or leaving private playback ends its sessions.

## Build and install a plugin

Use the [Rust CLI](../../tools/plugin-cli/README.md) to create a project, build it, run guest tests, validate a package and generate release checksums.

The [official plugin workspace](https://github.com/AreChen/openplayer-plugins/tree/main/native) contains the package generator, the source of the subtitle guest and its build commands. The [SDK crate](../../crates/openplayer-plugin-sdk) defines the package format and guest entry point.

1. Give the package a unique ID and declare its localized name, actions and required permissions in a `PluginManifest`. Generate the `.opplugin.json` file with the SDK. An action can directly invoke a typed player command.
2. For behavior that depends on playback state, build a Rust `cdylib` for `wasm32-unknown-unknown`. Export a callback using `openplayer_plugin_sdk::export_plugin!`. It receives the chosen action index and a snapshot containing loaded/paused state, position, duration and subtitle scale. Return the index of the declared command to invoke, or `None` to skip it.
3. In **Settings → Plugins**, open the plugins folder. Keep `your-plugin.opplugin.json` and its matching `your-plugin.wasm` (if required) together in this folder or one direct subfolder such as `plugins/ins/`. OpenPlayer scans the root first and skips deeper directories.
4. Choose **Rescan plugins**. Review the listed permissions and enable your plugin. OpenPlayer asks you to enable an external package again after its manifest or code changes.

The native host executes guest code with Wasmi. It limits memory and execution fuel. OpenPlayer validates each action against the package's permissions and handles native commands on behalf of the plugin. [Package and permission definitions](../../crates/openplayer-plugin-sdk/src/manifest.rs)

## SDK 2.3

For local distribution, create a ZIP with the `.opplugin` extension. Put `plugin.opplugin.json` and the declared module (`plugin.wasm`, `plugin.dll` or `plugin.exe`) at its root. A manifest-only package needs just the JSON. Drop one archive into the player to review and install. The host reads up to 18 MiB of archive data, applies the existing per-module limits and does not extract arbitrary paths. Upgrades must match the existing repository and have a newer stable version. Check the source before enabling. Local packages do not authenticate the author. Windows native and service modules require Windows x64. Wasm remains portable.

[AI Subtitles](services.md) is an optional Windows x64 plugin. The player installer contains no translation worker, speech engine or model.

The [Service runtime](services.md) adds a Windows x64 process with bounded JSON messages. Use the plugin center for discovery, installation, updates and rollback. API 2 Wasm views and native video providers keep their existing contracts.

## SDK 2.2

See [video providers and shared controls](video-providers.md) for the Win64 DLL contract, trust model, developer example and the controls available to API 2 views.

### Launch surfaces

The [Inspector manifest](../../tools/plugin-cli/examples/inspector/manifest.json) and [Rust guest](../../tools/plugin-cli/examples/inspector/src/lib.rs) demonstrate a single action available from multiple surfaces. Use a unique entry per slot in `panelContributions`. Each entry lists its declared action IDs in display order. Older hosts reject new slots, so retain prior API 2 packages for those users.

| Slot | Behavior |
| --- | --- |
| `titlebar` | A button in windowed mode. The tooltip includes the plugin name and localized action. |
| `playerMenu` | A player context menu item. A configured shortcut appears at the right. |
| `browserMedia`, `browserFolder` | A context menu item for playable files or folders. Requires the `browserSelection` permission and a Wasm view requiring 2.2.0 or later. |
| `shortcuts` | An unbound row in Settings → Shortcuts. The user picks the chord. Binding IDs use the plugin ID and action ID. Disabling the plugin removes the entry and stops dispatch. |
| `tracks` | Existing track panel contributions remain supported. |

When invoked through the browser, the initial event is `ViewEvent::BrowserOpen { path, folder }` instead of `Open`. The guest receives the selected path once. There is no filesystem handle or directory listing. The runtime checks the resolved action and matching selection slot, even when the Wasm selector redirects a call. The initial event cannot request a job or save a preference. Respect the sensitivity of paths. Keep the value in temporary view state only when necessary.

Use `placement: "window"` and `minimumHostVersion: "2.2.0"` for an independent GPUI window. There is one active guest view per player. Opening another supersedes the previous session. Closing, disabling or rescanning releases the session and cancels its work. A window creation error falls back to the inline panel.

An optional manifest-level `iconPath` draws a theme-colored stroke on a 24 × 24 grid. Separate commands and coordinates with spaces. Use absolute M, L, H, V, Q, C and Z commands, repeat each command explicitly, and keep the path within 1024 bytes. The SDK accepts coordinates from 0 to 24. Markup, URLs and scripts are rejected.

Build from the player root. On Windows, the optional isolated probe automatically enables the locally built example in its own temporary profile.

```powershell
cargo run --locked -p openplayer-plugin -- package tools/plugin-cli/examples/inspector target/inspector
cargo run --locked -p openplayer-plugin -- check target/inspector/example.inspector.opplugin.json
./tools/benchmarks/windows-effects.ps1 -Cases extensions -Example target/inspector -Media C:/test/clip.mp4
```

## Native views in SDK 2.1

Use the [view protocol](../../crates/openplayer-plugin-sdk/src/view.rs) with the SDK's `manifest` feature. Keep `apiVersion` at 2 and export both `export_plugin!(invoke)` and `export_view!(render)`. The first selects an action as before. The second takes a `ViewRequest` and returns a `ViewResponse`. The [segment manifest](https://github.com/AreChen/openplayer-plugins/blob/main/native/segment-export/manifest.json) shows how to declare a button and its minimum player version.

```json
{
  "type": "openView",
  "view": {
    "minimumHostVersion": "2.1.0",
    "placement": "sidebar",
    "events": ["loaded", "ended"]
  }
}
```

Use `panel` for a centered form or `sidebar` for a list. GPUI renders labels, text inputs, buttons and rows in order. Give every input, button and row its own lowercase ID. Each click includes the latest field values. A view may render up to 128 components including eight inputs. Return the next transient state with every response. The host supplies the selected action, language and most recent permitted preference.

| Permission | Available behavior |
| --- | --- |
| `nativeView` | Open a Wasm view. Render locally translated strings using `request.chinese`. |
| `playbackRead` | Read loaded, paused, position and duration. Subscribe the open view to `loaded`, `play`, `pause`, `seek`, `tracksChanged` or `ended`. |
| `network` | Request `FetchText` from an existing HTTP(S) input on click. Direct responses only, UTF-8 up to 512 KiB. |
| `openStream` | Request `PlayStream` with an HTTP(S) URL on click. |
| `export` and `playbackRead` | Request `Export` with start and end milliseconds and a recording format. The player validates the current local video and selects the output path. |
| `storage` | Save up to 16 KiB on click. Preferences belong to the approved package. Explicit settings persist during private playback. Never store playback history or media paths in settings. |

The host checks commands after each call. Only clicks can submit a command or save data. A job returns a completion, failure or cancellation event. The panel shows progress and the cancel button. Closing the view, disabling the plugin or rescanning the registry drops subscriptions and cancels outstanding work. A new Wasm instance handles each event, with no imports, up to 24 MiB memory, 100 million fuel units and 2 MiB per JSON message. Keep state under 512 KiB and the Wasm file within 1 MiB. The original selector keeps its smaller budget. A manifest without views keeps its SDK 2.0 behavior.

Run `openplayer-plugin test PROJECT` to execute Rust tests and exercise the exported functions with idle and loaded states. On Windows the [isolated playback probe](../../tools/benchmarks/windows-effects.ps1) also accepts `-Cases plugins` with a local video longer than 10 seconds. It exports a clip and loads a loopback M3U into the GPUI sidebar.

### Verify the official guests

The [2.1.0 plugin release](https://github.com/AreChen/openplayer-plugins/releases/tag/v2.1.0) supplies the two manifests, their matching modules and `SHA256SUMS`. The first player build embedded Wasm compiled on Windows. The standalone packages were built on Linux from the same guest sources. Rust includes build paths in diagnostic strings. Use the release assets for byte comparisons with the updated catalog on main.

To reproduce the standalone files, use the plugin repository at `v2.1.0` on Linux with its pinned toolchain. Run these commands from `native/` with the default Cargo home.

```sh
export RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/home/runner/.cargo"
cargo build --locked --release --target wasm32-unknown-unknown -p iptv -p segment-export
sha256sum target/wasm32-unknown-unknown/release/{iptv,segment_export}.wasm
```

## Repository metadata and updates

A manifest can declare an `author` string, a bilingual `description` and a public GitHub `repository`. Expand its row in **Settings → Plugins** to see this metadata and check for an update.

```json
{
  "author": "OpenPlayer contributors",
  "description": { "en": "Save video frames.", "zhCn": "保存视频画面。" },
  "repository": {
    "owner": "AreChen",
    "name": "openplayer-plugins",
    "manifest": "capture-tools.opplugin.json"
  }
}
```

Upload the named manifest to a stable GitHub Release with a tag matching the manifest's version, such as `v2.0.0`. Upload the matching `.wasm` asset if the package uses a guest. OpenPlayer checks the package ID, repository, release version, asset sizes and SHA-256 when GitHub or a release checksum provides it. Installing a release stores a single validated replacement in the profile and the new version requires approval in **Settings → Plugins**. [GitHub Releases API](https://docs.github.com/en/rest/releases/releases)

## Playback bar controls

Add `playbackControl` to a manifest to offer a control in the player's playback bar. When the control lists multiple actions, the player presents them in the declared order.

```json
{
  "playbackControl": {
    "icon": "camera",
    "actions": ["open-capture"],
    "defaultVisible": true
  }
}
```

`actions` must list at least one declared action ID, with each ID appearing once. `icon` accepts `plugin`, `frames`, `sparkles`, `subtitles`, `typography`, `camera` or `stream` and defaults to `plugin`. `defaultVisible` defaults to `false`.

Users manage player and plugin buttons together in **Settings → Playback bar**. OpenPlayer saves their choices in the current profile and moves enabled buttons that do not fit into **More playback controls**. Plugin controls are available for enabled plugins on supported platforms. The Capture Tools button starts visible. XeFG and DLSS NR start visible on Windows x64. Subtitle Typography offers an optional shortcut to its track panel.

## Native panel contributions

`openPanel` requests a host-rendered panel. It uses the same command and permission whether invoked from the playback bar, a panel contribution or **Settings → Plugins**. The single-action controls of Capture Tools, XeFG and DLSS NR use it to open their settings.

| `panel` | Permission | Surface |
| --- | --- | --- |
| `capture` | `capture` | Screenshot, recording and destination settings |
| `subtitleStyle` | `subtitleStyle` | Typography section in **Tracks & Subtitles** |
| `frameGeneration` | `frameGeneration` | XeFG settings on Windows x64 |
| `neuralRendering` | `neuralRendering` | DLSS NR settings on Windows x64 |

Add `panelContributions` to expose declared actions within a native panel. Use `slot: "tracks"` for **Tracks & Subtitles**. Each plugin can contribute one ordered action list per slot. Contributions use the same icon names and action ID rules as the playback bar. The host owns the layout, theme and action invocation.

```json
{
  "apiVersion": 2,
  "id": "com.example.subtitle.panel",
  "version": "1.0.0",
  "name": { "en": "Subtitle Style", "zhCn": "字幕样式" },
  "permissions": ["subtitleStyle"],
  "actions": [
    {
      "id": "edit-style",
      "label": { "en": "Edit subtitle style", "zhCn": "编辑字幕样式" },
      "command": { "type": "openPanel", "panel": "subtitleStyle" }
    }
  ],
  "panelContributions": [
    { "slot": "tracks", "icon": "typography", "actions": ["edit-style"] }
  ]
}
```

## Capture commands

All capture commands require the `capture` permission. The capture panel defaults to the system Downloads folder. The user can choose a different folder for screenshots and recordings.

| Command `type` | Arguments and behavior |
| --- | --- |
| `captureScreenshot` | Saves a PNG of the current video frame. |
| `captureScreenshotAs` | Saves the frame with `format` set to `png`, `jpg` or `webp`. |
| `startRecording` | Records the current media with `format` set to `mkv`, `mp4` or `ts`. |
| `startRecordingEncoded` | Selects a container and an `encoding` with `codec` set to `original`, `h264` or `hevc` and `acceleration` set to `automatic`, `hardware` or `software`. |
| `stopRecording` | Finishes the active recording and saves it. |

Original mode remuxes the current media's encoded streams. Seekable sources save the buffered interval between the start and stop positions when that full range is available, with cuts aligned to keyframes. Longer recordings keep the continuously written file if the start has left the cache. This file can include packets already buffered ahead of the playback position. Live sources use incoming packets. The selected container must support the source codecs. MKV is the default. [mpv recording and cache commands](https://mpv.io/manual/master/#options-stream-record)

H.264 and HEVC encode the recorded clip in the background after stop. Automatic mode tries hardware before software. Hardware mode uses a supported platform encoder, such as NVENC on Windows. The available encoders depend on libmpv, the graphics driver and any installed FFmpeg. OpenPlayer reports the encoder used and retains the original clip if encoding fails. [NVIDIA hardware encoding](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/ffmpeg-with-nvidia-gpu/index.html)

## Declarative settings

This API 2 extension requires a host that understands the optional `settings` array. Upgrade the host first. Older packages can omit the array. A package can declare up to 32 ordered fields. Each has a unique ID, localized label, string default and typed widget. A field can use `when` to depend on an earlier toggle with the same binding.

```json
{
  "settings": [
    {
      "id": "custom",
      "label": { "en": "Customize", "zhCn": "自定义" },
      "default": "false",
      "widget": { "kind": "toggle" }
    },
    {
      "id": "gain",
      "label": { "en": "Gain", "zhCn": "增益" },
      "when": "custom",
      "default": "0",
      "widget": { "kind": "decimal", "min": -12, "max": 12, "step": 0.1, "unit": "dB" }
    }
  ]
}
```

| Binding | Permission and behavior |
| --- | --- |
| `preference` (default) | Requires `storage` and a service or native view. The plugin detail panel edits values. Read them as `settings.gain` in service options or Wasm view fields. Values are scoped to the plugin ID and checked against the current schema. |
| `subtitleStyle` | Requires `subtitleStyle`. Use a property name from the table below as the ID. The tracks panel reads the current shared style and revalidates each change. |
| `suggestions` | Caption services provide localized choices for `source`, `target`, `mode` and `dual`. Speech mode requires `audioRead`. |
| `presentation` | A service with `subtitleWrite` can expose one toggle for alternate cue text. See [service protocol](services.md). |

Widgets include `toggle`, `decimal`, `font` (searchable native family grid with independent scrolling and typed names), `color` (optional array of up to eight hex `presets`), and `choices` (up to 32 `items` with a string `value` and localized `label`). A decimal step controls the buttons. Manual input accepts values within the declared limits. The host resolves bindings and permissions again when committing a change. Store secrets only through a dedicated credential flow. Preferences are ordinary, unencrypted settings.

## Subtitle style commands

All style commands require the `subtitleStyle` permission. Use `setSubtitleStyle` with a typed `setting` containing `property` and `value`, for example `{"type":"setSubtitleStyle","setting":{"property":"fontSize","value":42}}`.

| `property` | Value |
| --- | --- |
| `font` | Nonempty system font family name up to 128 bytes |
| `fontSize` | Base font size from 12 to 96 |
| `scale` | Size multiplier from 0.25 to 4 |
| `letterSpacing` | Extra spacing between characters from −10 to 10 |
| `lineSpacing` | Additional space between explicit lines, −80 to 80. Negative values tighten the lines while preserving their order |
| `background` | Enable the shared text background (off by default) |
| `backgroundColor` | Fill color as `#RRGGBB` |
| `backgroundOpacity` | 0–100%, where 100 is opaque |
| `backgroundPadding` | Inset around the text, 0–64 |
| `backgroundRadius` | Corner radius, 0–80, limited by the box dimensions |
| `position` | Vertical position from 0 to 100% |
| `textColor` | Hex color as `#RRGGBB` |
| `outline` | Outline thickness from 0 to 12 |
| `shadow` | Shadow offset from 0 to 12 |
| `assOverride` | Legacy API 2 boolean. The 3.0 host accepts it for compatibility and ignores it. Omit it from new forms. |

For ASS and SSA, send only the property the user edited. The player keeps the original script and changes only the selected style attributes. Explicit selections such as white or zero shadow are remembered even when they match the editor defaults. Inline tags still take precedence. Scale, position and line spacing use native playback controls. Enabling a background uses a rectangular libass box. Padding and corner radius apply to plain text and generated captions. Reset clears the saved edits and restores the script styles.

`resetSubtitleStyle` restores the defaults. Existing `setSubtitleScale` commands accept a numeric `scale` from 0.25 to 4. Bitmap subtitles retain their encoded appearance. The host measures the shared text block with libass when drawing a background. Explicit line breaks include the boundary between the source and translated text. The AI caption panel can replace Unicode punctuation with spaces at display and export time. It keeps the original cues for translation and does not alter music symbols.

## Compute GPU controls

Both Windows video effects have a **Compute GPU** control. Devices are listed by NVIDIA hardware UUID and matched to the current Windows adapter. The PCI address distinguishes cards with the same name. Each effect saves its own selection in the current profile. Automatic selection keeps the effects on one adapter when possible. Different explicit selections exchange frames through D3D12 shared buffers and GPU fences. [D3D12 cross-adapter sharing](https://learn.microsoft.com/en-us/windows/win32/direct3d12/shared-heaps#sharing-heaps-across-adapters)

## CUDA XeMFG frame generation on Windows x64

The `frameGeneration` permission authorizes `openPanel` with `panel: "frameGeneration"`. Existing packages can continue using `openFrameGeneration`. The host controls activation, media frames, graphics devices and DLL loading. The official catalog emits the `xefg.opplugin.json` manifest. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the XeFG button on the playback bar and open its runtime folder. The same controls are available under **Settings → Plugins → Open XeFG settings…**. The folder is `storage/video-runtimes/xefg` under the current profile.
2. Copy `libxess_fg.dll` and `libxell.dll` from your existing CUDA XeMFG runtime into that folder. The XeMFG provider verifies the byte lengths and SHA-256 hashes of the pair listed below. [Runtime verification](https://github.com/AreChen/openplayer-plugins/blob/main/native/gpu/xefg/src/runtime.rs)
3. Play a seekable local 8-bit SDR video with a known frame rate and choose **2×**, **4×** or **6×**. The target is the rate entering frame generation multiplied by the selected factor. A 30 fps input with 4× selected targets 120 fps. If NR is limited to 15 fps, the same multiplier targets 60 fps. The panel shows the screen refresh separately. Switching multipliers drains submitted frames and reuses the active swap chain. A late input can still be presented as a base frame, and interpolation resumes when timely inputs return. If a graphics queue stalls, playback continues and the panel reports the failing stage.
4. Under **Processing resolution**, choose **Original**, **1080p** or **720p**. Original is the default and uses the playback area's physical pixel size. The other options fit the picture within 1920 × 1080 or 1280 × 720 in landscape and swap the limits in portrait. This setting also applies to DLSS NR when both effects are active. OpenPlayer remembers the selection.

| Runtime file | Bytes | SHA-256 |
| --- | ---: | --- |
| `libxess_fg.dll` | 6,684,160 | `2ae29529f926036708e5908dc5a902f4db05578ae860c4958e39600659a8e415` |
| `libxell.dll` | 415,368 | `d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7` |

The player shares libmpv's D3D11 video frames with D3D12 on the same adapter and uses GPUI for the controls. The compositor scales capped output to the current viewport. A window capture of a 720p10 clip on an RTX 3080 Ti and a 60 Hz display measured 10.1 moving frames per second with the effect off, 20.0 at 2×, 40.1 at 4× and 59.6 at 6×. Pixel samples confirmed intermediate positions between source frames. [Player regression checks](../architecture/regression-checks.md#cuda-xemfg-and-dlss-nr-on-windows-x64)

## DLSS NR on Windows x64

The official catalog emits `dlssnr.opplugin.json` with package ID `dev.openplayer.dlssnr`. The `neuralRendering` permission authorizes `openPanel` with `panel: "neuralRendering"`. Existing packages can continue using `openNeuralRendering`. The player controls GPU eligibility and activation. The provider validates the runtime. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the DLSS NR button on the playback bar or open the same controls under **Settings → Plugins**. Copy the compatible `nvngx_dlssnr.dll` into the profile's `storage/video-runtimes/dlssnr` directory. OpenPlayer uses the Standard preset for the original runtime and automatically chooses Small (preset 2) for the verified RTX 30 optimized runtime. [Runtime verifier](https://github.com/AreChen/openplayer-plugins/blob/main/native/gpu/dlssnr/src/nr/abi.rs)
2. Open a seekable local 8-bit SDR video with a known frame rate and choose **On**. Select **Standard**, **Natural** or **Cinema** style. Adjust **Strength**, **Texture detail** and **Local tone**, or enable **Automatic skin mask** to tune **Skin detail**. The settings accept 0–100% and persist in the profile. Pause and choose **Show original** or **Show enhanced** to compare the same decoded frame.
3. Set the NR frame rate limit to 10, 15, 20, 24, 30 fps or the source rate. The default is 15 fps. The player advances libmpv at the current media speed and holds the last enhanced picture between admitted frames. It skips the GPU render and NR evaluation for excluded frames. Enable XeFG to interpolate between the admitted NR frames.

| DLSS NR runtime | SHA-256 |
| --- | --- |
| Standard | `e67dee209320cdafe0e93e45675d7aa34323a53acc57a72b2e40a181581c989a` |
| RTX 30 optimized | `749daadb43f11b2fc0bf39d92a67809978f27b9e96150b631d50fc8d1ec9e3ca` |

The Windows implementation calls NGX API `0x15`, feature ID `18` from Rust. Rendering and presentation share GPU resources on the playback adapter. A paused RTX 3080 Ti test measured changes in 6,644 of the 20,566 sampled pixels after enabling NR at the same timestamp and output size.

For old packages and their JavaScript API, see the [SDK 1.6 reference](README.md).
