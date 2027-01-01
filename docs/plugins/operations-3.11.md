# Host operations in SDK 3.11

**Development preview for OpenPlayer 4.4.0.** This contract uses manifest API 3, SDK 3.11.0 and operation version `1.0.0`. A package keeps its own version. Target hosts are Windows x64, Mac Apple Silicon and Linux x64. The player checks media, platform and runtime availability for each request.

## Try a small package

The [Study notes manifest](../../crates/openplayer-plugin-sdk/examples/host-operations-v3.opplugin.json) and [assistant guide](../../crates/openplayer-plugin-sdk/examples/skills/study-notes/SKILL.md) form a package without a binary. Place both in the same package tree, retaining the guide's relative path, then follow the [installation guide](native-sdk.md#build-and-install-a-plugin). Inspect the requested permissions and enable the package. Open a non-private video.

An assistant also needs the user's AI control opt-in. Call `plugin_list` to see the supported contracts in `hostOperations`. Look for the enabled provider's tool in `plugins`. To change subtitle size, use `plugin_call` with these arguments.

```json
{"plugin":"example.study.notes","tool":"resize-text","input":{"scale":1.25}}
```

To save a frame using the player's chosen destination, use the package's `remember` tool.

```json
{"plugin":"example.study.notes","tool":"remember","input":{"subtitles":true}}
```

A successful save returns `{"ok":true,"status":"succeeded"}`. A stream or service start may return `{"status":"accepted"}`. The operation was submitted and may still fail later. The schema describes the successful payload before the host adds `status`.

## Declare an operation

Set `minimumHostVersion` to `4.4.0` or later. Pick an action in the same manifest. Reference it from a tool with a unique local ID, descriptions, explicit permissions, closed schemas and at least one valid example. Declare the same permissions in the package. Add one entry in `provides` linking the tool to a reserved capability.

```json
{"capability":"openplayer.host.capture.screenshot","version":"1.0.0","tool":"remember"}
```

The SDK's [HostOperation](../../crates/openplayer-plugin-sdk/src/tools/operations.rs) supplies `provider(tool)`, `permissions()`, `input_schema()`, `output_schema()` and `validate_input()`. Tools may omit optional input fields but must retain the remaining types, bounds, required fields and the full output schema. Both payloads have a 256 KiB encoded limit. Each tool can bind one host operation. Unknown names and versions under `openplayer.host.` are rejected.

All names below use the `openplayer.host.` prefix. The action's own grant is required in addition to the listed grants. For instance, opening a stream via a view requires `nativeView` as well as `openStream`.

| Operation | Action | Tool permissions | Input and result |
| --- | --- | --- | --- |
| `typography.scale` | Subtitle style panel | `subtitleStyle` | Set `scale` from 0.25 to 4. Returns `ok`. |
| `capture.screenshot` | Screenshot or capture panel | `capture` | Optional `source` and `subtitles`. Returns `ok` after publication. |
| `capture.start` | Capture panel | `capture` | Same options, plus optional `maxFps` from 1 to 240. Uses the configured encoder. |
| `capture.stop` | Stop recording or capture panel | `capture` | Empty input. Only the owning plugin can stop recording. |
| `segment.export` | Wasm view | `nativeView`, `playbackRead`, `export` | [VideoExport options](../../crates/openplayer-plugin-sdk/src/export.rs). Returns `ok` and `jobId`. |
| `segment.queue` | Wasm view | Same as export | Query `jobId`, optionally `pause`, `resume`, `cancel`, `retry` or move to `first` using `action`. Returns the owned job's ID, state and progress. |
| `iptv.search` | Wasm view | `nativeView`, `network`, `storage` | Search the saved subscription by `query`. Optional `limit` from 1 to 64. Returns `streams`. |
| `iptv.search-many` | Wasm view | Same as search | Resolve 1–16 `queries` in order. No partial result if a channel is missing. |
| `stream.open` | Stream dialog or Wasm view | `openStream` | Open an HTTP(S) `url` or permitted stream reference. |
| `wall.open` | Wasm view | `nativeView`, `videoSessions`, `openStream` | Open 1–16 `streams` and select a zero-based `audioIndex`. |
| `wall.focus` | Wasm view | `nativeView`, `videoSessions` | Change `audioIndex` in this package's active wall. |
| `subtitles.recognize` | Subtitle service | `service`, `playbackRead`, `mediaInfo`, `audioRead`, `subtitleWrite` | Empty input. Requires a configured speech runtime, model and audio track. |
| `subtitles.translate` | Subtitle service | `service`, `network`, `subtitleRead`, `subtitleWrite` | Set `language`, within 64 UTF-8 bytes. The running service also requires the package's `playbackRead` permission. |
| `subtitles.segments` | Subtitle service | `service`, `subtitleRead` | Empty input. Reads an external subtitle track or this service's cues. Up to 512 segments. |
| `subtitles.export` | Subtitle service | `service`, `subtitleRead`, `export` | Empty input. Export this service's non-private cues as SRT to Downloads. |

Screenshots and recordings accept `automatic`, `original` or `enhanced`. Enhanced frames require a supported active effect on Windows. A request cannot supply an output path or service credentials. Network access and [service executables](services.md) have their own boundaries, separate from local media isolation. Package approval does not guarantee a codec, hardware encoder, model or provider is available.

## Local view buttons

Enable the SDK's `host-operations` Cargo feature to construct `ViewCommand::InvokeTool`. A Wasm view and its package must both declare a minimum of 4.4.0 or newer and request `nativeView`. On a click, a view can return this command for a declared operation in its own package.

```json
{"type":"invokeTool","request":{"tool":"study-size","input":{"scale":1.25}}}
```

A local view can declare `"ai":{"supported":false}` and omit the assistant guide. Linking a host operation does not enable AI access. Send one command per click and save preferences separately. The host reports JSON in `ViewEvent::Completed.text`, or sends `Failed` or `Cancelled` to the still-active view. Opening another view or stream can replace the initiating session. The local call expires after five seconds. [Local capability calls](native-sdk.md#local-capability-calls-in-32) remain limited to eligible read-only Wasm providers.

The [Reading size guest](../../crates/openplayer-plugin-sdk/examples/study-button/guest.rs) and its [manifest](../../crates/openplayer-plugin-sdk/examples/study-button/study.opplugin.json) demonstrate this pattern with `nativeView` and `subtitleStyle` only. The 125% and 100% buttons set the subtitle scale without a guide, AI, storage or network. From the repository root, with the Rust `wasm32-unknown-unknown` target installed, build and exercise both buttons in a temporary registry.

```sh
rtk proxy cargo build --locked --release --target wasm32-unknown-unknown -p openplayer-plugin-sdk --features host-operations --example study_button
rtk proxy cargo test --locked -p openplayer-plugin-runtime --test host_operations compiled_study_button_round_trip -- --ignored
```

The test reads `target/wasm32-unknown-unknown/release/examples/study_button.wasm`. Set `OPENPLAYER_STUDY_WASM` to the file's path if using a custom target directory. For manual testing, put a copy named `study.wasm` beside `study.opplugin.json` in a separate local plugin folder. Enable Reading size and open its view during non-private playback. Setting 100% changes the scale to 1.0, even if the previous setting was different.

An assistant can instead call `capability_call` with `capability`, `input` and optionally `provider`. An explicit `caller` must declare a matching `requires` version range. Both packages must have active grants. Choose a provider explicitly when more than one qualifies and no preference exists.

## Data boundaries and compatibility

- The host checks the installed package approval, action, tool grants, request, playback generation and current privacy state before dispatch. Private playback blocks these operations. Cancellation, replacement or revoked authorization invalidates pending delivery. Screenshots and subtitle exports are staged before final authorization. Already accepted jobs follow the owner's existing lifecycle.
- Subscription search reads the approved package's saved `url`. Results contain opaque stream references. A local view may redeem its own references. Assistant and scheduled workflows can chain eligible providers with a fresh source approval check. The host never returns subscription URLs from search.
- Existing API 2 behavior is unchanged. [The compatibility adapter](../../crates/openplayer-plugin-runtime/src/tools/legacy.rs) recognizes the seven pre-4.4 API 3 packages by their old manifest contracts. It checks action, declared capability version, schemas and permissions. Existing assistant names and the older synchronous segment export result remain usable. New packages use explicit declarations.
- A package that needs this contract must set its minimum host so older players can skip it. For optional support, keep a separate compatible package or use discovery before calling an available provider. A matching name or guide alone cannot grant access.

## Verification scope

Windows development checks cover the [SDK schemas](../../crates/openplayer-plugin-sdk/tests/host_operations.rs), [registry approval and the Study notes fixture](../../crates/openplayer-plugin-runtime/tests/host_operations.rs), and the seven published v3.8.0 manifests alongside independent package and tool IDs. The [compatibility fixture](../../crates/openplayer-plugin-runtime/src/tools/legacy/tests.rs) reads manifest JSON only. Set `OPENPLAYER_OPERATION_CATALOG` to a directory containing the seven v3.8.0 `*.opplugin.json` assets to repeat it.

```sh
rtk proxy cargo test --locked -p openplayer-plugin-sdk --features host-operations --test host_operations
rtk proxy cargo test --locked -p openplayer-plugin-runtime --test host_operations
rtk proxy cargo test --locked -p openplayer-plugin-runtime --lib tools::legacy -- --include-ignored
```

A separate Windows test exercised the [Study notes example](#try-a-small-package) with the 4.4.0 release build, a disposable profile and the local control bridge. The only declared permissions were `subtitleStyle` and `capture`.

1. With no video open, the host refused `remember`. A string in the numeric `scale` field failed validation.
2. With a generated 1920×1080 video paused on a subtitle, `resize-text` persisted a scale of 1.25. Two calls to `remember` with subtitles on and off produced full-resolution PNGs. Pixel differences were confined to the subtitle area.
3. With the example disabled, the next session advertised neither tool. Replaying both calls with the old package and tool names failed. No new files appeared and the saved scale remained 1.25.

This checks the desktop bridge, including the disabled state after restart. Live service calls, revocation during a job, recording, network subscriptions and the two other operating systems need separate end-to-end coverage.
