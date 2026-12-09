# Rust plugin SDK 2

Native plugins are available starting with OpenPlayer 2.0.1. Open **Settings → Plugins** to run an action or change which plugins are enabled. [Release notes](../releases/v2.0.1.md)

| Bundled plugin | Actions |
| --- | --- |
| Network Stream | Open the player's stream URL dialog and play a network source. |
| Capture Tools | Save a PNG of the current video under Pictures/OpenPlayer. |
| Subtitle Typography | Decrease, reset or increase subtitle size while playing. A Rust guest chooses the next of three sizes from the current subtitle scale. |
| XeFG (development) | Open the player's CUDA XeMFG settings on Windows x64. |
| DLSS NR (development) | Open the player's neural rendering settings on Windows x64. |

## Build and install a plugin

The [official plugin workspace](https://github.com/AreChen/openplayer-plugins/tree/main/native) contains the package generator, the source of the subtitle guest and its build commands. The [SDK crate](../../crates/openplayer-plugin-sdk) defines the package format and guest entry point.

1. Give the package a unique ID and declare its localized name, actions and required permissions in a `PluginManifest`. Generate the `.opplugin.json` file with the SDK. An action can directly invoke a typed player command.
2. For behavior that depends on playback state, build a Rust `cdylib` for `wasm32-unknown-unknown`. Export a callback using `openplayer_plugin_sdk::export_plugin!`. It receives the chosen action index and a snapshot containing loaded/paused state, position, duration and subtitle scale. Return the index of the declared command to invoke, or `None` to skip it.
3. In **Settings → Plugins**, open the plugins folder. Copy `your-plugin.opplugin.json` and, for a programmable plugin, its matching `your-plugin.wasm` into this folder. Choose **Rescan plugins**. Review the listed permissions and enable your plugin. The bundled plugins are enabled on first use. OpenPlayer asks you to enable an external package again after its manifest or code changes.

The native host executes guest code with Wasmi. It limits memory and execution fuel. The player handles the declared stream, screenshot, subtitle, frame generation and neural rendering settings commands. [Package and permission definitions](../../crates/openplayer-plugin-sdk/src/manifest.rs)

## Playback bar controls

Add `playbackControl` to a manifest to offer a control in the player's playback bar. Subtitle Typography lists its three actions in the order they appear in the control panel.

```json
{
  "playbackControl": {
    "icon": "subtitles",
    "actions": ["smaller", "reset", "larger"]
  }
}
```

`actions` must list at least one declared action ID, with each ID appearing once. `icon` accepts `plugin`, `frames`, `sparkles`, `subtitles`, `camera` or `stream` and defaults to `plugin`. `defaultVisible` defaults to `false`.

Users show or hide each control in **Settings → Plugins**. OpenPlayer saves their choice in the current profile and uses it in place of the manifest default. Controls are available for enabled plugins on supported platforms. XeFG and DLSS NR start visible on Windows x64. Subtitle Typography and Capture Tools start hidden until the user shows them.

A native control with a single `openFrameGeneration` or `openNeuralRendering` action can open the same built-in parameter panel from the playback bar. A general control presents the listed actions and invokes them through the same permission checks and Wasm routing as **Settings → Plugins**.

Both Windows video effects have a **Compute GPU** control. Devices are listed by NVIDIA hardware UUID and matched to the current Windows adapter. The PCI address distinguishes cards with the same name. Each effect saves its own selection in the current profile. Automatic selection keeps the effects on one adapter when possible. Different explicit selections exchange frames through D3D12 shared buffers and GPU fences. [D3D12 cross-adapter sharing](https://learn.microsoft.com/en-us/windows/win32/direct3d12/shared-heaps#sharing-heaps-across-adapters)

## CUDA XeMFG frame generation on Windows x64

The `frameGeneration` permission authorizes the `openFrameGeneration` action. The action takes no arguments and opens the player's GPUI settings panel. The host controls activation, media frames, graphics devices and DLL loading. The official catalog emits the `xefg.opplugin.json` manifest. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the XeFG button on the playback bar and open its runtime folder. The same controls are available under **Settings → Plugins → Open XeFG settings…**. The folder is `storage/video-runtimes/xefg` under the current profile.
2. Copy `libxess_fg.dll` and `libxell.dll` from your existing CUDA XeMFG runtime into that folder. OpenPlayer verifies the byte lengths and SHA-256 hashes of the pair listed below. [Runtime verification](../../apps/desktop/native/src/player/video/frame_generation.rs)
3. Play a seekable local SDR video with a known frame rate and choose **2×**, **4×** or **6×**. The target is the rate entering frame generation multiplied by the selected factor. A 30 fps input with 4× selected targets 120 fps. If NR is limited to 15 fps, the same multiplier targets 60 fps. The panel shows the screen refresh separately. Switching multipliers drains submitted frames and reuses the active swap chain. A late input can still be presented as a base frame, and interpolation resumes when timely inputs return. If a graphics queue stalls, playback continues and the panel reports the failing stage.

| Runtime file | Bytes | SHA-256 |
| --- | ---: | --- |
| `libxess_fg.dll` | 6,684,160 | `2ae29529f926036708e5908dc5a902f4db05578ae860c4958e39600659a8e415` |
| `libxell.dll` | 415,368 | `d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7` |

The player shares libmpv's D3D11 video frames with D3D12 on the same adapter and uses GPUI for the controls. With frame generation enabled, the working image fits within 1280 × 720 in landscape or 720 × 1280 in portrait. The compositor scales the result to the current viewport. A window capture of a 720p10 clip on an RTX 3080 Ti and a 60 Hz display measured 10.1 moving frames per second with the effect off, 20.0 at 2×, 40.1 at 4× and 59.6 at 6×. Pixel samples confirmed intermediate positions between source frames. [Player regression checks](../architecture/regression-checks.md#cuda-xemfg-and-dlss-nr-on-windows-x64)

## DLSS NR on Windows x64

The official catalog emits `dlssnr.opplugin.json` with package ID `dev.openplayer.dlssnr`. The `neuralRendering` permission authorizes the zero-argument `openNeuralRendering` action, which opens the player's GPUI settings panel. The player controls GPU eligibility, runtime validation and activation. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the DLSS NR button on the playback bar or open the same controls under **Settings → Plugins**. Copy the compatible `nvngx_dlssnr.dll` into the profile's `storage/video-runtimes/dlssnr` directory. OpenPlayer uses the Standard preset for the original runtime and automatically chooses Small (preset 2) for the verified RTX 30 optimized runtime. [Runtime verifier](../../apps/desktop/native/src/player/video/nr/abi.rs)
2. Open a seekable local SDR video with a known frame rate and choose **On**. Select **Standard**, **Natural** or **Cinema** style. Adjust **Strength**, **Texture detail** and **Local tone**, or enable **Automatic skin mask** to tune **Skin detail**. The settings accept 0–100% and persist in the profile. Pause and choose **Show original** or **Show enhanced** to compare the same decoded frame.
3. Set the NR frame rate limit to 10, 15, 20, 24, 30 fps or the source rate. The default is 15 fps. The player advances libmpv at the current media speed and holds the last enhanced picture between admitted frames. It skips the GPU render and NR evaluation for excluded frames. Enable XeFG to interpolate between the admitted NR frames.

| DLSS NR runtime | SHA-256 |
| --- | --- |
| Standard | `e67dee209320cdafe0e93e45675d7aa34323a53acc57a72b2e40a181581c989a` |
| RTX 30 optimized | `749daadb43f11b2fc0bf39d92a67809978f27b9e96150b631d50fc8d1ec9e3ca` |

The Windows implementation calls NGX API `0x15`, feature ID `18` from Rust. Rendering and presentation share GPU resources on the playback adapter. A paused RTX 3080 Ti test measured changes in 6,644 of the 20,566 sampled pixels after enabling NR at the same timestamp and output size.

For old packages and their JavaScript API, see the [SDK 1.6 reference](README.md).
