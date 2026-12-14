# SDK 2.2 video providers and shared controls

[API 2 guide](native-sdk.md) · [Rust ABI](../../crates/openplayer-plugin-sdk/src/native.rs) · [Control schema](../../crates/openplayer-plugin-sdk/src/controls.rs) · [Example source](https://github.com/AreChen/openplayer-plugins/tree/main/native/gpu/example)

## Choose an execution model

Use the existing Wasm view API for ordinary extensions. A DLL is appropriate for a trusted Windows x64 provider that needs direct D3D12 access. DLLs execute in the player's process with the user's account permissions. Manifest permissions limit host actions. They cannot sandbox native code or recover from a driver crash.

The player checks the package during discovery without loading it. Under **Settings → Plugins**, review the source and choose **Trust and enable DLL** for an external package. Approval covers the normalized manifest and exact module bytes. Changing either requires approval again. The host loads a digest-verified private copy when starting the effect. Loaded modules remain resident until exit. Restart to release all modules. Vendor runtimes are supplied separately.

## Build and check a filter

Use Rust MSVC on Windows x64. From OpenPlayer's root with a sibling checkout of the official plugins, run the following in PowerShell. Choose a fresh output directory for each package.

```powershell
$gpu = "../openplayer-plugins/native/gpu"
& "$gpu/build.ps1" -Player .
cargo run --locked -p openplayer-plugin -- package "$gpu/example" target/pass-package
cargo run --locked -p openplayer-plugin -- check target/pass-package/example.pass.opplugin.json
& ./tools/benchmarks/windows-effects.ps1 -Media C:/test/clip.mp4 -Cases native -Example "$gpu/target/packages"
```

Only build or run tests on trusted source. The isolated probe automatically enables the reference example. The CLI's **check** only inspects package structure, PE headers and the entry name. Actual export, ABI and device checks happen on activation. Copy the matching `.opplugin.json` and `.dll` into the player's plugins directory, then rescan. The example returns a reference to the input texture and should leave the image unchanged.

## Host and provider contract

- Declare `apiVersion: 2`, `runtime: "native"`, one permission and one matching `openPanel` action. Use `neuralRendering` for the filter stage or `frameGeneration` for interpolation. The host supports one active provider per stage. The official packages use `storage/video-runtimes/dlssnr` and `storage/video-runtimes/xefg`. Other providers receive their own directory named after their plugin ID.
- Implement `native::Provider` and invoke `export_video_provider!` to export `openplayer_video_v2`. The versioned C layout starts with size and ABI. The host queries `DESCRIBE`, creates a session with a borrowed device and queue, and submits operations serially. The SDK checks ABI and format. A session must be safe to retire on another thread.
- Handle `RESIZE` and invalidate history on reset. Record filter work on the supplied command list during `PROCESS`. Borrow inputs only for this call and transfer exactly one owned COM reference as output. Return RGBA8 at the requested dimensions. The host controls resource lifetime, synchronization and presentation. See the [frame generation adapter](../../crates/openplayer-video-effects/src/xefg/abi.rs) for swap chain wrapping, markers, tags and status. Never retain pointers into the call.
- The host applies settings after retiring the preceding input. Declare at most 16 ordered `videoSettings` with unique IDs, localized labels, optional tooltips and a widget. An optional `zhOptions` mirrors the English choices. Read `CONFIGURE` slots in declaration order. Switches use 0 or 1, choices use zero-based indices, colors use packed RGB, and signed values use their 32-bit representation. Section and read-only slots are zero. Keep the manifest and module together.
- Return an error with a short diagnostic when work cannot continue. The host can retire an effect and keep regular playback. The Rust shim catches unwinding panics. Access violations and aborts can still terminate the player.

## API 2 view controls

For a compact panel or a floating overlay, set the view's `placement` to `quickPanel` or `overlay` and `minimumHostVersion` to `2.2.0`. Existing `panel` and `sidebar` placements still work.

Wasm views can return `Component::Control`. Switch, Slider, NumberInput, Select, SegmentedControl, ColorPicker and DevicePicker report their ID in the click event and their string values in `ViewRequest.fields`. Sliders commit on release. Status and Progress display read-only state. Group and Collapsible start sections that extend to the next section. Tooltips use the control's optional text. Provide localized labels for the current request. Declare a minimum host of 2.2.0 when using the new controls.

Existing API 2 manifests can omit `videoSettings`. Rust authors constructing a new `PluginManifest` with a struct literal must supply `video_settings: vec![]` and `icon_path: None` if unused. Existing compiled Wasm guests continue to use the original entry points.
