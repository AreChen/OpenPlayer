# Vulkan rendering on Windows

This opt-in build adds **Settings → Playback → Use Vulkan rendering**. Restart after changing it. The switch is visible only when the loaded libmpv exports the OpenPlayer Vulkan entry point. D3D11 remains the default. Local video in the playback worker can use Vulkan. Online playback, preview thumbnails and plugin viewports keep their current paths.

| Stage | Responsibility |
| --- | --- |
| Device selection | The host chooses the playback adapter. The [worker](../../crates/openplayer-renderer/src/win32.rs) requests the matching DXGI LUID, gets the Vulkan UUID and verifies the LUID again after opening the device. This works with identical card names and different device enumeration orders. |
| Decoding | With hardware decoding on, [mpv](../../crates/openplayer-backend-mpv/src/decode.rs) tries compatible hardware on the selected adapter. NVDEC can map a matching device directly. D3D11VA uses a copied frame, with priority for HEVC. Software decoding still works with Vulkan rendering. |
| Rendering | The [offscreen backend](../../apps/desktop/scripts/vulkan/win32.c) uses libplacebo and mpv to render into an imported texture. The broker grants an NT handle when creating or replacing the texture. The worker never needs a window. |
| Presentation | The host keeps D3D11 and DirectComposition for the swap chain and GPUI controls. The effects worker can consume the same keyed texture for NR or frame generation. The host does not read the rendered frame back to the CPU for ordinary playback. |

**Try Vulkan Video decoding** is independent. With the Vulkan renderer it makes Vulkan Video eligible after the mapped and platform decoders. Enabling it does not guarantee a particular decoder. We observed drivers that report a supported profile but fail when submitting or seeking. A successful FFmpeg conversion alone cannot verify the playback path.

## Negotiation and isolation

The broker starts a playback worker under the selected [isolation mode](windows-isolation.md). It tests 32×32 BGRA8 and RGB10A2 surfaces before handing over any media. The worker verifies image import, device capabilities, queue access and [keyed mutex](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_win32_keyed_mutex.html) handoff. The host checks that both draws completed and the textures can be consumed. Initialization failure starts a fresh D3D11 worker under the same policy. This startup fallback cannot guarantee recovery from a driver crash during playback.

The dedicated render thread services libmpv updates even while a synchronous control call is waiting for a screenshot. Requests are bounded. The broker sends the actual presentation device LUID at startup and the dimensions and format with each new texture. The worker imports the NT handle directly, avoiding a second D3D11 device for texture inspection. A copied decoder can still own its own device. Each grant is imported once, even when Windows reuses a numeric handle value. The worker acquires key 0 and releases key 1. The consumer returns key 0. No worker-provided NT handle is imported into the broker.

The [shared code](../../apps/desktop/scripts/vulkan/offscreen.h) and [registration patch](../../apps/desktop/scripts/vulkan/mpv-vulkan.patch) target the pinned mpv source. They are private to these builds. See the [Linux path](linux-vulkan.md) for the equivalent DMA-BUF and shared-memory transport.

## Build the optional package

Use Linux or WSL with Docker, curl, tar and patch for the cross-build. The script verifies source hashes and runs the pinned compiler image offline. The compiler can take several minutes. Run in the repository root.

```bash
bash apps/desktop/scripts/build-windows-vulkan.sh target/windows-vulkan
```

Use Windows PowerShell 7 with the [regular packaging tools](../windows-gpui.md) for the remaining steps. Keep the DLL, import library, LGPL notice and digest manifest together. Use a trusted build directory. The manifest detects mixed files and is not a publisher signature.

```powershell
./apps/desktop/scripts/build-windows.ps1 -VulkanRuntime target/windows-vulkan
```

The complete installer and its matching update are in `target/release/bundle/nsis-vulkan`. Use the complete installer when changing runtime. The standard release directory and pinned dependency remain separate. A standard update can restore the standard runtime.

## Verify

See the [local cross-platform checks and Windows measurements](../../tools/benchmarks/vulkan-renderer.md) for tested paths and limitations.

Press **Ctrl+Shift+P** during playback. The renderer row shows the active path (`Vulkan → DXGI` or `D3D11 → DXGI`), including the result of any fallback. The decoder row shows the independent `hwdec-current` value.

For a single launch use `OPENPLAYER_WINDOWS_RENDERER=vulkan` or `d3d11`. Unset the variable to follow the saved preference. The startup message `Vulkan renderer ready (shared DXGI texture)` confirms that the target passed the probe.

Use locally generated silent samples. The integration tests invoke FFmpeg and require the relevant encoders and decoder support. Run the following from a fresh PowerShell session.

```powershell
$runtime = & ./apps/desktop/scripts/resolve-windows-vulkan.ps1 target/windows-vulkan
$env:OPENPLAYER_MPV_DIR = $runtime
$env:PATH = "$runtime;$env:PATH"
cargo test --locked -p openplayer-desktop --lib isolated_vulkan_render_ -- --ignored --nocapture --test-threads=1
cargo test --locked -p openplayer-desktop --lib isolated_dxgi_ -- --ignored --nocapture --test-threads=1
```

The tests cover actual draw results at three sizes, seeks, screenshots and recording. To exercise startup fallback, run `isolated_unsupported_renderer_retains_isolation` with the standard DLL. For a controlled comparison, run the [effects probe](../../tools/benchmarks/windows-effects.ps1) twice with the same generated clip, playback adapter and runtime.

```powershell
foreach ($renderer in 'd3d11','vulkan') {
    ./tools/benchmarks/windows-effects.ps1 -VulkanRuntime target/windows-vulkan -Renderer $renderer -PlaybackGpu 0 -PackageProfile -Media .\silent.mp4 -Cases plain,nr15fg2 -RenderTimings
}
```
