# Vulkan renderer measurements

These are local development measurements on top of `8a06e97`. The packages keep the 4.2.0 version number. The published 4.2.0 packages predate this work.

## What the switches control

[Windows](../../docs/architecture/windows-vulkan.md) can render local files with Vulkan in the optional build. D3D11 remains the default and owns the presentation window. The [Linux AppImage](../../docs/architecture/linux-vulkan.md) tries Vulkan automatically. On both platforms, enabling hardware decoding and requesting Vulkan Video are separate decisions. Check the renderer and decoder rows in **Ctrl+Shift+P** to see what was actually used.

## Windows

The Windows test PC has two RTX 3080 Ti cards and a UHD 770. The adapter indices below identify this test setup only. Selection uses the actual device identity and capabilities. Both renderers used the same experimental libmpv runtime and sandboxed workers for performance measurements. Tests of the standard runtime are identified separately.

### Ordinary playback

A generated 1920×1080, 30 fps H.264 clip with silent AAC played in a 1280×720 window. Each sample below is the last monitor reading from a short run. GPU counters are reported separately. Shared allocations can overlap system memory, so adding these columns would overstate usage.

| Adapter | Renderer | Decoder | Host private MiB | Worker private MiB | GPU dedicated MiB | GPU shared MiB | Submitted fps |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| 0 · RTX 3080 Ti | D3D11 | D3D11VA | 31.0 | 76.3 | 223.4 | 14.6 | 30.0 |
| 0 · RTX 3080 Ti | Vulkan | NVDEC | 32.0 | 332.8 | 575.0 | 176.7 | 30.0 |
| 1 · UHD 770 | D3D11 | D3D11VA | 61.1 | 254.5 | 64.3 | 231.4 | 30.0 |
| 1 · UHD 770 | Vulkan | D3D11VA-copy | 59.9 | 293.7 | 64.4 | 245.9 | 30.0 |
| 2 · RTX 3080 Ti | D3D11 | D3D11VA | 35.1 | 79.0 | 245.2 | 39.5 | 30.0 |
| 2 · RTX 3080 Ti | Vulkan | NVDEC | 34.9 | 313.1 | 597.1 | 198.7 | 30.0 |

All six runs reported one dropped frame at the first reading and no further increase. Decoder drops stayed at zero. The table shows frames submitted by the player. Monitor refresh and frames seen by a viewer can differ.

A separate A/B check isolated the cost of opening a second D3D11 device just to inspect the granted target. The broker now passes the adapter LUID and texture dimensions and format to Vulkan. The worker imports the handle directly. In two measured runs per configuration, final private worker memory changed as follows.

| Adapter | With duplicate device, MiB | Direct import, MiB |
| --- | ---: | ---: |
| 0 · RTX 3080 Ti | 319.9, 319.9 | 313.0, 313.3 |
| 1 · UHD 770 | 311.2, 304.7 | 293.0, 295.7 |
| 2 · RTX 3080 Ti | 320.1, 319.2 | 313.2, 312.9 |

One additional Intel run returned no memory counters and was repeated. The first NVIDIA sample in the ordinary playback table was higher than the repeat runs. Direct import consistently saved about 11 MiB of dedicated GPU memory per NVIDIA run. Vulkan still used more memory than D3D11 on this machine, which is why the Windows switch remains opt-in.

### Frame processing

Adapter 0 played the same clip in four runs, in Vulkan, D3D11, D3D11, Vulkan order. Each run measured ordinary playback and then NR at 15 fps with XeMFG 2×. Each value below is the median of five one-second windows of frame-processing measurements. The p95 column is the median of those windows' p95 values. Processing time includes synchronization and can vary with the decoder and GPU load.

| Mode | Renderer | Per-frame median, ms (two runs) | Per-frame p95, ms (two runs) |
| --- | --- | ---: | ---: |
| Ordinary | D3D11 | 0.55, 0.56 | 0.79, 0.80 |
| Ordinary | Vulkan | 1.48, 1.26 | 2.42, 2.25 |
| NR + XeMFG | D3D11 | 1.05, 1.19 | 1.68, 1.67 |
| NR + XeMFG | Vulkan | 1.65, 1.70 | 2.59, 2.52 |

The renderer reported no blocked, late or skipped submissions during these windows. All four six-second NR + XeMFG samples produced 90 source frames and 90 additional frames. This measures work completed by the player. It does not directly measure what reached the display.

### Packaged application

The [Windows benchmark](windows.ps1) launched the executable and DLL extracted from the full installer. A temporary copy of the script captured stderr to verify the active renderer. All six launches used fresh temporary profiles, the same local clip, automatic adapter selection (RTX 3080 Ti), and frame and stage logging. The order was D3D11, Vulkan, Vulkan, D3D11, D3D11, Vulkan. The host PC ran Windows build 26300 with an i9-13900K. The table shows medians across three runs per renderer. Each run used three seconds of settling time and a four-second sample.

| Renderer | First source present, ms | Private working set, MiB | CPU, one core = 100% | Frame interval p95, ms |
| --- | ---: | ---: | ---: | ---: |
| D3D11 | 765 | 104.4 | 6.98% | 35.14 |
| Vulkan | 1,267 | 337.8 | 8.95% | 35.23 |

The first present runs from application entry until the first source-frame presentation call returns. Intervals include settling. CPU and private working set cover the application and its workers. The Vulkan renderer kept pace after startup but used more memory and took longer to start on this PC. With three short trials per renderer, driver warm-up and background activity can affect the results.

### Compatibility checks

* Both renderers drew resized frames on all three physical adapters. With Vulkan, software decoding, H.264, HEVC Main 10 and AV1 fixtures exercised 640×360, 320×180 and 960×540 outputs, seeks, screenshots and recording. The two identical card names did not require a name-based override.
* On both NVIDIA cards, separate forced Vulkan Video tests passed for H.264 and AV1. On the Intel device a forced H.264 driver path failed on a seek and AV1 was unavailable. Standard Vulkan **rendering** on that device worked with D3D11VA-copy. Decoder priority follows the same rules on every adapter. None of these results establishes support for a whole vendor.
* With the saved Vulkan preference and no environment override, the packaged executable selected Vulkan and completed the resize sequence. A second copy with standard libmpv selected D3D11, completed the seek sequence and retained the preference. In a separate test, forcing an unsupported backend retried D3D11 in a fresh worker under the same isolation policy.
* A generated 10-bit SDR ramp retained 1,014 distinct levels. Brightness adjustment, resizing and switching between 8-bit and 10-bit output passed. This is not a physical HDR display test.
* After three fullscreen round trips per setting, six-second samples produced 60 + 60 frames for NR 10 fps with XeMFG 2× and 90 + 270 for NR 15 fps with XeMFG 4×. Separate subtitle checks cover NR, XeMFG and their combination. The clean video input stayed free of subtitles. Display and clearing were checked after composition. These runs do not cover every third-party effect.

During an earlier run overlapping builds and tests, the preview timeout check exceeded three seconds and an isolated H.264 recording test returned `Raw(-20)` at teardown. The cause was not established. The unchanged preview test then passed three times and three H.264 sweeps completed across all adapters. Both Windows workspace suites passed separately (567 passed, 60 ignored per runtime). The hardware checks listed above ran separately.

## Linux

Bazzite on AMD graphics ran the AppImage in a temporary Wayland session with a virtual KWin output. Playback of a generated 1080p60 clip used both DMA-BUF slots. Separate worker tests exercised H.264 and HEVC Main 10, screenshots, recording, seeks, portrait targets and resizing up to 3840×2160. Automatic selection used VA-API. Requesting Vulkan Video exercised the Vulkan decoder.

An X11 virtual display without compatible sharing kept Vulkan rendering via shared memory. Selecting an unavailable GPU UUID fell back to software rendering with copied hardware decoding. The Debian package used system libmpv and the software renderer. These checks cover the fallback paths and one physical Linux GPU. NVIDIA and Intel still need direct Linux playback checks.

## Apple Silicon

The shared-code regression ran on an M3 Ultra with the existing VideoToolbox and IOSurface/Metal path. The isolated 4K60 test delivered 458 Metal frames, with zero reported drops before recording and two by the end of recording. Subtitle screenshots, MKV capture and recovery from an injected copy failure passed. This check used the test binary and a private libmpv 0.42 runtime. The Mac renderer is unchanged.

## Reproduce on Windows

Follow the [optional runtime build](../../docs/architecture/windows-vulkan.md#build-the-optional-package). Use a generated silent fixture on a local disk. Run separately with each adapter shown in settings. The NR and XeMFG cases require compatible local runtimes. The probe copies the test executable to a temporary directory as `openplayer-effects-bench.exe` and uses an isolated profile.

```powershell
ffmpeg -n -v error -f lavfi -i testsrc2=size=1920x1080:rate=30 -f lavfi -i anullsrc=r=48000:cl=stereo -t 80 -c:v libx264 -pix_fmt yuv420p -c:a aac target/silent-1080.mp4
$common = @{
    Media = 'target/silent-1080.mp4'
    PackageProfile = $true
    PlaybackGpu = 0
    VulkanRuntime = 'target/windows-vulkan'
}
foreach ($renderer in 'd3d11','vulkan') {
    ./tools/benchmarks/windows-effects.ps1 @common -Renderer $renderer -Cases presentation250
    ./tools/benchmarks/windows-effects.ps1 @common -Renderer $renderer -Cases plain,nr15fg2 -RenderTimings
}
```

Timings are written to `roaming/render-stages.jsonl` in the run directory printed by the script. Compare like-for-like runs on the same machine. These figures do not set release thresholds.
