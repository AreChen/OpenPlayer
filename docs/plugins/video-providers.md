# SDK 3.3 video providers and shared controls

[API 2 guide](native-sdk.md) · [Rust ABI](../../crates/openplayer-plugin-sdk/src/native.rs) · [Control schema](../../crates/openplayer-plugin-sdk/src/controls.rs) · [Example source](https://github.com/AreChen/openplayer-plugins/tree/main/native/gpu/example)

## Choose an execution model

Use the Wasm view API for ordinary extensions. A DLL is appropriate for a trusted Windows x64 provider that needs direct D3D12 access. In OpenPlayer 4.0, the desktop loads the provider inside an [effects process](../architecture/windows-isolation.md) that runs in an AppContainer by default. Only the user can opt into full access in the Windows player settings. Neither mode grants a new plugin permission. A combined neural rendering and interpolation session shares one process. The driver and the GPU remain shared system resources. Only enable providers you trust. Earlier hosts can load DLLs directly in the player.

The player checks the package during discovery without loading it. Under **Settings → Plugins**, review the source and choose **Trust and enable DLL** for an external package. Approval covers the normalized manifest and exact module bytes. Changing either requires approval again. Capability discovery and active sessions each validate the staged module in a worker. Keep runtime libraries in the dedicated runtime directory. Providers cannot assume access to the user's home, network, player window, GPUI state or process globals from a previous session. Vendor runtimes are supplied separately.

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

- Declare API 3 with a minimum host of 3.3.0 for new providers or API 2 for existing providers, `runtime: "native"`, one permission and one matching `openPanel` action. Use `neuralRendering` for the filter stage or `frameGeneration` for interpolation. The host supports one active provider per stage. The official packages use `storage/video-runtimes/dlssnr` and `storage/video-runtimes/xefg`. Other providers receive their own directory named after their plugin ID.
- Implement `native::Provider` and invoke `export_video_provider!` to export `openplayer_video_v2`. The versioned C layout starts with size and ABI. The host queries `DESCRIBE`, creates a session with a borrowed device and queue, and submits operations serially. The SDK checks ABI and format. A session must be safe to retire on another thread.
- Handle `RESIZE` and invalidate history on reset. Record filter work on the supplied command list during `PROCESS`. Borrow inputs only for this call and transfer exactly one owned COM reference as output. Return RGBA8 at the requested dimensions. The host controls resource lifetime, synchronization and presentation. See the [frame generation adapter](../../crates/openplayer-video-effects/src/xefg/abi.rs) for swap chain wrapping, markers, tags and status. Never retain pointers into the call.
- The host applies settings after retiring the preceding input. Declare at most 16 ordered `videoSettings` with unique IDs, localized labels, optional tooltips and a widget. An optional `zhOptions` mirrors the English choices. Read `CONFIGURE` slots in declaration order. Switches use 0 or 1, choices use zero-based indices, colors use packed RGB, and signed values use their 32-bit representation. Section and read-only slots are zero. Keep the manifest and module together.
- On API 3 with `minimumHostVersion` of at least `3.9.0`, add [`settingsUi.fields`](native-sdk.md#settings-presentation-in-sdk-39) for localized help and optional styling. For example, a `select` named `quality` can use `{"id":"quality","choices":[{"value":"1","description":{"en":"Higher detail"},"icon":"sparkles"}]}` to annotate its second option. The provider still receives index 1 in the original slot.
- Return an error with a short diagnostic when work cannot continue. The host can retire an effect and keep regular playback. The Rust shim catches unwinding panics. Access violations and aborts can still terminate the player.

## Interpolation providers in 3.3

Use the same frameGeneration permission and native panel for both delivery modes. Declare `frameGenerationFactors` as an ascending list of unique integers between 2 and 6. The first entry is the default for automation. Advertise the same factors on the DLL using bit n for n×. For example, a texture provider can implement these constants on `native::Provider`.

~~~rust
const STAGE: u32 = native::INTERPOLATOR;
const DELIVERY: i32 = native::TEXTURE_SEQUENCE;
const FACTORS: u32 = (1 << 2) | (1 << 3) | (1 << 4);
~~~

The export and Call layout remain unchanged. Existing API 2 packages that omit factors use 2×, 4× and 6×. Delivery zero selects the swap-chain adapter. Providers wrapping a swap chain continue to receive WRAP_SWAP_CHAIN, MULTIPLIER, ENABLE, pacing, markers, resource tags and STATUS. The texture path avoids motion and depth guide allocation.

1. When using automatic selection for standalone interpolation, the host calls ADAPTER before CREATE. The default implementation returns the source LUID. A provider can select a compatible DXGI adapter. Use the same LUID for all external-memory imports.
2. CREATE runs during background initialization. Retain device and queue references and initialize resources using width, height, value (factor) and settings. Expensive pipeline creation belongs here.
3. INTERPOLATE consumes the current RGBA8 back buffer through input. Queue reads on the supplied D3D12 queue. The buffer enters and leaves in PRESENT state. The host supplies the frame number, source interval in milliseconds, extent, factor, settings and reset flag. Rebuild resources on extent or settings changes. Seed history after reset and return one original. Otherwise set value to one for a skipped interval or the full output count including the original.
4. COPY_FRAME receives a zero-based index through value and a borrowed destination back buffer through input. Copy the corresponding intermediate texture or the final original. Finish in PRESENT state. The host may skip late intermediate indices, always requests the last index, and calls Present itself. No borrowed pointer may outlive a call. Keep GPU resources alive until their last fence completes.
5. The host allows one outstanding batch. A dedicated worker handles presentation and timing, including waiting for each deadline. DESTROY must drain any remaining GPU work. Return short diagnostics on error so the player can resume ordinary playback.

For optional AI control, declare tools named `status` and `set` on the same action with the same permission and a packaged Skill. The host validates the optional integer factor against the manifest. Status does not switch providers. Availability indicates eligibility for activation. Driver and runtime checks complete when the provider starts.

See [LSFG4](https://github.com/AreChen/openplayer-plugins/tree/main/native/gpu/lsfg4) for the texture contract and [XeMFG](https://github.com/AreChen/openplayer-plugins/tree/main/native/gpu/xefg) for swap-chain delivery.

## Coexisting providers since 3.3.1

Expose a single playback control action opening the corresponding native panel
(`frameGeneration` or `neuralRendering`) to participate in the shared toolbar
entry. Controls with other actions keep their own menu. Grouping uses the panel
kind, never a provider ID or icon. Only enabled plugins appear in the selector.

Opening a provider loads its form without loading a new GPU runtime. Settings
belong to the provider. GPU selection is shared within a group, as is the
interpolation output resolution. Selecting a multiplier or enabling a filter
requests a switch. Interpolation and filtering may run together, with one
provider per group. The host validates the replacement before changing the
render request and retains the previous verified request until first output.
If startup fails, the host attempts to restore it without keeping two GPU
sessions alive. Closing the panel has no effect on processing.

The plugin tools `status` and `set` address their own provider. Disabling an
inactive provider has no effect on another plugin. `player_diagnostics` reports
the current provider, state and interpolation factor. A request accepted for
initialization does not mean frames are already being generated.

## Enhanced capture on Windows

The SDK 3.4 native trait exposes `Provider::OUTPUTS`. Combine
`native::output::{SCREENSHOT, RECORDING, OFFLINE}` or set the mask to zero
for playback only. The dispatcher writes the mask and `output::DECLARED`
into `DESCRIBE.enabled` without changing the call layout. Other operations
keep their existing semantics. Older providers without this marker follow
the delivery mode. Filters and texture sequences default to all three uses.
A swap chain cannot grant access to generated textures through a flag.
The host checks every active stage before starting capture and rechecks
offline support in the worker.

For offline export, the host creates fresh sessions on a worker device.
It sends SDR frames with their presentation timestamps through the filter
and then the interpolator. Each batch is read completely before the next
input. There is no playback deadline or playback frame rate cap. The
first source frame seeds interpolation and a discontinuity resets it.
See [video export](native-sdk.md) for source and encoder options.

The host reads an SDR RGBA8 texture just before presentation. NR uses the
filtered back buffer. A texture sequence provider must submit each
`COPY_FRAME` to the supplied direct queue, with the last index containing
the new source frame and preceding indices containing generated frames.
Indices that missed their presentation deadlines are skipped. The provider
returns its destination in the common/present state. A proxy swap chain
exposing only statistics has no enhanced capture capability.

When active, each recording consumer has three reusable readback slots.
The host submits copies without waiting for the encoder. A worker waits on
the copy fence before reading the row-aligned buffer. With no consumer, the
host allocates no readback slots and submits no video copies for capture.
The player composites the separate caption layer on request. Window controls
are outside the capture path. See [capture commands](native-sdk.md#capture-commands).

## API 2 view controls

For a compact panel or a floating overlay, set the view's `placement` to `quickPanel` or `overlay` and `minimumHostVersion` to `2.2.0`. Existing `panel` and `sidebar` placements still work.

Wasm views can return `Component::Control`. Switch, Slider, NumberInput, Select, SegmentedControl, ColorPicker and DevicePicker report their ID in the click event and their string values in `ViewRequest.fields`. Sliders commit on release. Status and Progress display read-only state. Group and Collapsible start sections that extend to the next section. Tooltips use the control's optional text. Provide localized labels for the current request. Declare a minimum host of 2.2.0 when using the new controls.

Existing API 2 manifests can omit `videoSettings`. Rust authors constructing a new `PluginManifest` with a struct literal must supply `video_settings: vec![]` and `icon_path: None` if unused. Existing compiled Wasm guests continue to use the original entry points.
