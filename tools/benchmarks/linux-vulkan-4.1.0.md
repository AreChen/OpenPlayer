# Linux Vulkan and DMA-BUF for 4.1.0

## Which path to try

On single-render-node AMD systems with Mesa RADV, the x86-64 AppImage automatically tries VA-API decoding and Vulkan scaling, color conversion and subtitle composition for local video. The two GPU paths share the same presentation code. In the [updated fullscreen measurements](#graphics-memory-on-a-shared-memory-apu), switching the decoder to Vulkan Video saved 2.2 percentage points of one CPU core and used about 106 MiB more of the GPU's reserved memory pool.

| Environment value | Hardware decoder preference | Presentation |
| --- | --- | --- |
| Unset | Prefer VA-API on the supported AppImage and driver combination | Try Vulkan on that combination and use software elsewhere |
| `software` | Existing auto-copy selection | mpv software rendering, shared memory and a reusable GPUI texture |
| `vulkan` | VA-API, Vulkan Video, auto-copy | Vulkan rendering and DMA-BUF where available |
| `vulkan-video` | Vulkan Video, VA-API, auto-copy | Same Vulkan renderer |

These preferences apply to automatic hardware selection after the main local playback worker successfully negotiates the private render API. They respect the user's software decoder setting. Check the actual decoder for the codec and driver under test. Thumbnails, timeline previews, plugin viewports and network playback keep their existing paths. The deb uses system libmpv and stays on software rendering. Multi-GPU machines and other drivers can try Vulkan explicitly with `OPENPLAYER_LINUX_VIDEO=vulkan`. If the private API is missing the worker uses software rendering.

## Release candidate on Bazzite

The 4.1.0 AppImage was extracted locally and launched through AppRun on the Z1 Extreme. A private 1920 × 1080 KWin Wayland session presented a synthetic 3840 × 2160 H.264 test pattern at 60 fps with silent AAC. Each run toggled fullscreen and returned to a 1280 × 720 window. The same build and clip were used in reverse order on the second pass. Both paths ran under bubblewrap. The GPU runs reported both DMA-BUF slots. These are short local measurements. Window buffer submissions do not prove all source frames reached the display.

| Mode | CPU, one core = 100% | Process tree PSS, MiB | VRAM delta, MiB | Submissions/s | p95 interval, ms |
| --- | --- | --- | --- | --- | --- |
| Software renderer | 120.51 / 124.50 | 306.14 / 282.03 | 231.54 / 231.54 | 59.99 / 60.00 | 19.23 / 19.31 |
| Automatic | 21.43 / 17.92 | 207.84 / 208.30 | 344.98 / 338.06 | 59.93 / 60.01 | 17.53 / 20.80 |

VRAM is measured against the mean of idle samples before and after each run. On this APU it uses system RAM. Do not sum process PSS and graphics allocations. The Xvfb test had different drivers for the two devices. The player selected the memory fallback and produced four distinct video crops at each of 851 × 499 and 990 × 590 before clean shutdown.

## Reproduce

Start with the normal Linux build prerequisites and add CMake, `glslang-dev`, `glslang-tools`, Jinja2 and `patch`. The [runtime build](../../apps/desktop/scripts/build-media-runtime.sh) verifies Vulkan-Headers and Vulkan-Loader 1.4.337 for the build alongside the pinned mpv 0.42.0, FFmpeg 9.1 and libplacebo 7.387.0 sources. Keep separate caches for the software-only and Vulkan runtimes.

```sh
unset OPENPLAYER_APPIMAGE_RUNTIME
OPENPLAYER_BUILD_VULKAN=1 bash apps/desktop/scripts/build-linux.sh
bundle="$(cargo metadata --no-deps --format-version=1 | jq -r .target_directory)/release/bundle/appimage"
"$bundle/OpenPlayer_4.1.0_amd64.AppImage" /path/to/generated.mp4
```

The build produces both the AppImage and a deb. Use `OPENPLAYER_BUILD_VULKAN=0` to build a software-only AppImage. The packaging script rejects mismatched media runtime caches for both variants.

Use a working bubblewrap installation and a GPU driver with Vulkan external memory support. For comparisons, extract both AppImages with `--appimage-extract` into separate directories. From the repository root, in a Wayland session with FFmpeg, libx264 and Python 3 available, run

```sh
python3 tools/benchmarks/linux-video.py \
  /path/to/baseline/squashfs-root/usr/bin/openplayer-desktop \
  /path/to/candidate/squashfs-root/usr/bin/openplayer-desktop --rounds 3
```

The [benchmark](linux-video.py) generates local limited-range BT.709 H.264 clips with silent AAC. Each player gets a temporary profile. The order reverses on alternate rounds. It checks for the worker process and DMA-BUF diagnostics, warms up for 1.9 seconds and samples for about 5.3 seconds. A separate motion test checks for stuck or repeated output.

For windowed AMDGPU tests, append `--amdgpu-card /sys/class/drm/card1`, selecting the card associated with the player's render node. The optional `system_mib` values include idle, playback and post-exit medians. Positive VRAM and GTT deltas mean more memory in use. A negative MemAvailable delta means less memory available. Keep the desktop idle and check the before/after readings for interference.

On the Bazzite test machine, the separate **OpenPlayer 4.1 Vulkan (Test)** launcher sets `vulkan`. Its **Try Vulkan Video decoding** desktop action selects `vulkan-video`. The launcher prefers the Fedora host's matching VA libraries for the full-access comparison. The sandbox already selects them via a read-only mount. Neither the system driver nor the user's normal application launcher needs modification. The standalone AppImage accepts both environment settings and checks the GPU automatically if neither is set.

## What crosses the sandbox boundary

[libmpv 0.42](https://github.com/mpv-player/mpv/blob/v0.42.0/include/mpv/render.h) exposes OpenGL and software render APIs on Linux. The AppImage compiles a [private, versioned target](../../apps/desktop/scripts/linux/openplayer-vulkan.c) into the pinned libmpv. It reuses mpv's hardware interop, video filters and subtitle composition with an offscreen BGRA8 output. The worker needs no X11 or Wayland connection. The Vulkan path keeps the existing bubblewrap permissions.

1. The host checks device and driver UUIDs, buffer limits and external memory support. It creates up to two dedicated, zero-initialized, 64 KiB-aligned buffers on GPUI's device. A descriptor goes to the worker only for a new allocation. The host accepts no GPU handles from the worker.
2. The worker uses a [libplacebo transfer and export](https://github.com/haasn/libplacebo/blob/v7.387.0/src/include/libplacebo/gpu.h) to fill a slot. It waits for completion before acknowledging it. The host acquires ownership, samples into a reusable GPUI texture and releases ownership. Slot reuse waits off the UI thread. This avoids host pixel readback on the shared path. GPU transfers, synchronization and a presentation pass remain.
3. If the custom API is unavailable, the worker starts the existing software renderer. A device mismatch or failed DMA-BUF import selects a memory surface. Both fallbacks keep the selected isolation policy. A failed sandbox launch still leaves the file closed.
4. Advanced-control callbacks run independently of host drawing so that a paused screenshot can complete without another window paint. Capture keeps the existing staging directory and API 2 plugin commands.

## Bazzite measurements

Bazzite 45, KDE Wayland, Ryzen Z1 Extreme, Mesa 26.3.2. The 1920 × 1080 display ran at 120 Hz with 150% scale. The baseline was the local 4.1.0 texture reuse build on top of `1bac590`. The software control used the experimental package with GPU rendering disabled. All comparison runs used the default sandbox. One fully busy logical CPU counts as 100%.

PSS covers the host and its descendants. [Linux DRM fdinfo](https://docs.kernel.org/gpu/drm-usage-stats.html) is counted once per device and client ID, handling bytes, KiB and MiB separately. Two clients may account for the same buffer. Shared counts describe requested buffers and can differ from resident bytes. Do not add graphics residency to PSS or subtract the shared column to estimate physical memory.

### Graphics memory on a shared-memory APU

On this machine the [AMDGPU VRAM domain](https://docs.kernel.org/gpu/amdgpu/driver-core.html#memory-domains) is a 6 GiB reservation from physical RAM. GTT uses normal system memory accessible to the GPU. A 100 MiB increase in VRAM uses 100 MiB of that reservation. It does not imply another 100 MiB drop in Linux [MemAvailable](https://docs.kernel.org/filesystems/proc.html#meminfo). The latter depends on reclaimable caches and other processes. The two 1080p BGRA output slots use about 15.88 MiB in total at 64 KiB alignment. Counting both ends of a shared allocation can double that amount in client statistics.

The revised experiment calls [pl_gpu_flush](https://github.com/haasn/libplacebo/blob/v7.387.0/src/vulkan/gpu.c#L757-L765) after a completed transfer. Our offscreen renderer has no swapchain to advance [idle allocation reclamation](https://github.com/haasn/libplacebo/blob/v7.387.0/src/vulkan/malloc.c#L603-L630). The DMA-BUF completion check remains in place. After Vulkan initialization succeeds, the main local worker requests two hardware decode threads instead of mpv's four. This reduces the number of in-flight pictures. Codec reference limits, bit depth, filters, resolution, sandbox permissions and both output slots are unchanged. A separate trial reducing the Vulkan Video submission pool to two gave no clear further improvement and was discarded.

Fullscreen, synthetic H.264 at 60 fps, same 1080p output and sandbox as above. The earlier and revised experimental packages were tested in separate batches. Each batch alternated decoder order. Three runs per row except two for revised 1080p. The harness used Wayland protocol tracing to check output size, so CPU is comparable within this table only. Each system-wide delta uses the median during approximately four seconds of stable playback minus the mean of two idle medians, before launch and after exit. All memory figures are MiB. The columns overlap and should be read separately.

| Input | Build and renderer | CPU | PSS | DRM resident | VRAM Δ | GTT Δ | MemAvailable Δ |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2160p | Original software renderer | 120.51% | 313.17 | 272.57 | +236.68 | +33.26 | −279.68 |
| 2160p | Earlier experimental package, software | 121.98% | 327.41 | 273.88 | +236.34 | +32.57 | −261.74 |
| 2160p | Earlier VA-API + Vulkan | 27.00% | 261.00 | 445.90 | +400.27 | +20.30 | −193.89 |
| 2160p | Revised VA-API + Vulkan | 27.10% | 227.62 | 387.51 | +344.35 | +20.30 | −158.42 |
| 2160p | Earlier Vulkan Video | 24.79% | 260.28 | 566.64 | +527.16 | +14.53 | −173.64 |
| 2160p | Revised Vulkan Video | 24.90% | 228.13 | 491.43 | +449.95 | +19.30 | −147.36 |
| 1080p | Earlier experimental package, software | 81.14% | 213.59 | 178.98 | +153.94 | +21.68 | −138.22 |
| 1080p | Earlier VA-API + Vulkan | 23.52% | 210.01 | 255.44 | +212.27 | +24.55 | −128.31 |
| 1080p | Revised VA-API + Vulkan | 23.89% | 193.30 | 240.25 | +192.54 | +23.55 | −119.22 |
| 1080p | Earlier Vulkan Video | 23.98% | 210.09 | 281.70 | +247.17 | +15.45 | −125.27 |
| 1080p | Revised Vulkan Video | 22.81% | 193.24 | 261.00 | +221.66 | +14.99 | −104.94 |

In two alternating rounds, the 2160p60 VA-API path visited 12 different 16:9 window sizes (512–1136 logical pixels wide) and then went fullscreen. VRAM delta fell from 585.83 to 348.62 MiB. DRM client residency after returning to a window fell from 624.18 to 380.50 MiB. In a separate rebuild changing only the flush call, the same fullscreen VRAM metric fell from 585.36 to 368.74 MiB. This isolates the cost of retaining old render targets. It does not establish a long-term leak at a fixed size.

Separate revised worker probes at 1080p output sustained 60.07–60.08 callbacks/s on 2160p60 H.264 and 1080p60 10-bit HEVC with both hardware decoders. The 2160p VA-API run dropped one frame during startup. All four reported zero further mpv drops in the eight-second measurement. This measures worker output, not panel scanout. Resolution changes for H.264 and HEVC passed, as did both decoder modes in the sandboxed subtitle, screenshot and recording check.

In a separate 2160p60 windowed check without Wayland tracing, VA-API + Vulkan went from 322.78 to 267.89 MiB VRAM delta and from 258.87 to 226.74 MiB PSS. CPU was 21.19% and 21.96%, respectively. Both revised GPU paths reported DMA-BUF presentation on native Wayland and on the X11 client through XWayland. These are single runs. A native Xorg session was not tested.

### Installed builds and returning to a small window

On the physical KDE session, a second two-round comparison used the same silent 4K60 source and 1080p fullscreen output. With VA-API decoding, the revised renderer reduced PSS from 260.94 to 228.76 MiB and the VRAM delta from 406.63 to 346.94 MiB. CPU was 27.56% and 27.23% of one core. The p95 interval between Wayland buffer attachments was 17.80 and 17.66 ms. After visiting twelve window sizes before fullscreen, the VRAM delta fell from 588.99 to 345.62 MiB. These runs preceded the slot shrink change below.

The host now gives excess capacity back when each shared slot sees a stable smaller request for two seconds. The request must use at most half its capacity and save at least 4 MiB. Growth is immediate. A failed optional allocation leaves the working slot in place. Shrinking runs on draw requests and does not wake the player while paused.

The last two-round package check used a separate KWin virtual 1920 × 1080 output. It compared the **standard AppImage** and both modes of the **installed experimental AppImage** on the same Z1 Extreme. The order reversed in round two. The hardware, media and sandbox were the same. Both GPU modes used two DMA-BUF slots and all six samples had a bubblewrap worker. Timings here include protocol tracing, and the virtual compositor uses different refresh and scaling settings from the physical display.

| 4K60 source → 1080p | CPU, one core = 100% | PSS (MiB) | VRAM Δ (MiB) | p95 Wayland attach interval (ms) |
| --- | ---: | ---: | ---: | ---: |
| Standard software output | 123.25% | 296.26 | +237.13 | 18.46 |
| VA-API + Vulkan | 22.36% | 225.17 | +338.80 | 17.76 |
| Vulkan Video + Vulkan | 18.44% | 224.13 | +446.50 | 17.34 |

For a larger resize test, a separate KWin Wayland session used a virtual 3840 × 2160 output on the same physical GPU. The player ran the silent 4K60 clip in its default sandbox, went fullscreen and returned to 640 × 360. The test sampled after 3.65 s of continued playback. In two alternating rounds, the median VRAM delta fell from 302.38 to 240.75 MiB. The two slots shrank by 61.5 MiB combined. The corresponding shared-client counters fell by 123 MiB because both processes reported the same memory. The virtual display checks resource use and resize behavior only.

### Earlier playback experiments

The following windowed, fullscreen and sustained tables record the earlier experiment before the memory changes.

### Windowed playback

Each row is a median of three alternating runs in a normally sized window (1440 × 810 target, subject to the space available on the desktop). The original 4.1.0 binary and the experimental AppImage used their respective bundled libraries. The software control gives a second comparison with identical candidate libraries.

| Source | Path | CPU | PSS (MiB) | DRM resident (MiB) | DRM shared (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| 1080p60 | Baseline | 75.88% | 179.38 | 145.81 | 18.09 |
| 1080p60 | Software control | 75.52% | 202.50 | 145.81 | 18.09 |
| 1080p60 | VA-API + Vulkan | 22.70% | 210.66 | 184.59 | 39.09 |
| 1080p60 | Vulkan Video | 21.96% | 210.19 | 212.71 | 39.09 |
| 2160p60 | Baseline | 112.35% | 274.58 | 239.40 | 18.09 |
| 2160p60 | Software control | 112.71% | 295.89 | 239.40 | 18.09 |
| 2160p60 | VA-API + Vulkan | 24.45% | 261.45 | 333.90 | 39.09 |
| 2160p60 | Vulkan Video | 22.60% | 261.10 | 454.54 | 39.09 |

VA-API plus Vulkan saved 70% of baseline CPU at 1080p60 and 78% at 2160p60. PSS rose by 31 MiB in the first case and fell by 13 MiB in the second. The extra DRM residency relative to baseline was about 39 and 95 MiB respectively. Power consumption was not measured.

### Sustained playback

A separate 2160p60 windowed run sampled each path every two seconds for 96 seconds after 2.5 seconds of warmup. The CPU column covers the entire measurement. The other columns show ranges over seconds 30–96.

| Path | CPU | PSS (MiB) | DRM resident (MiB) |
| --- | ---: | ---: | ---: |
| Baseline | 117.02% | 290.90–296.38 | 210.39–218.39 |
| VA-API + Vulkan | 30.93% | 266.86–266.96 | 335.51 |
| Vulkan Video | 27.68% | 266.90–268.46 | 494.99–498.93 |

Each GPU run allocated two shared slots and stayed on the shared path. VA-API's memory use was steady over the sampled interval. A single run of this length cannot rule out a slower leak.

### Vulkan Video session memory

[FFmpeg 9.1](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavcodec/vulkan_decode.c) asks for the device maximum coded extent. That reservation is expensive on this RADV device. The [4.1 experimental patch](https://github.com/AreChen/OpenPlayer/blob/v4.1.0/apps/desktop/scripts/linux/ffmpeg-vulkan-extent.patch) bounds the [Vulkan video session](https://docs.vulkan.org/refpages/latest/refpages/source/VkVideoSessionCreateInfoKHR.html) to the negotiated frame pool, rounded up to 64-pixel units within device limits. It checks picture dimensions at submission. Only RADV H.264 and HEVC sessions use this change. The original resolution, reference limits, decoder bit depth and output dimensions stay the same.

In a paired run with the same application and only the decoder library exchanged, 1080p60 DRM residency fell from 393–400 to 213 MiB. At 2160p60 it fell from 570 to 455–467 MiB. The table above uses the fully rebuilt AppImage.

Run the ignored [`vulkan_video_renegotiates_coded_size` test](../../apps/desktop/native/src/player/isolation/linux.rs) with `OPENPLAYER_TEST_BWRAP=1` and `OPENPLAYER_LINUX_VIDEO=vulkan-video`. It generates one MPEG-TS per encoder (x264 and 10-bit x265), alternating blue and red at 640 × 360, 1920 × 1080, 720 × 1280, 3840 × 2160 and 854 × 480. Each transition must produce a new color and keep the Vulkan decoder. The same test passed before and after bounding the session.

### Native Wayland fullscreen

The 2160p60 input filled a 1920 × 1080 buffer. Each of nine launches entered fullscreen three times and restored the window each time. KWin sizes and Wayland buffer dimensions were checked before sampling. The table gives medians over three launches per path. A Wayland buffer attachment can also be a UI repaint, so the attachment count is excluded from frame-rate results.

| Path | CPU | PSS (MiB) | DRM resident (MiB) | DRM shared (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 118.27% | 312.18 | 273.88 | 33.94 |
| VA-API + Vulkan | 22.69% | 263.46 | 447.31 | 65.69 |
| Vulkan Video | 20.94% | 263.18 | 570.58 | 65.69 |

In a separate XWayland test, the installed candidate ran through 34 rapid resizes per GPU mode. At 1120 × 630 after resizing, the visible counter changed 420 times with VA-API and 421 times with Vulkan Video over seven seconds. The counter advanced by one each time, including wraparound. The 95th percentile interval was 17.9 ms for both. This measures the test pattern inside the window. It does not measure physical scan-out timing.

In another 42-second XWayland run, each path looped a four-second 2160p60 counter ten times. The baseline and VA-API each showed 57.69 changes/s, and Vulkan Video showed 57.71. The longest sampled gap across a loop boundary was 25.1, 25.0 and 17.9 ms respectively. Sampling occasionally missed a number, including the first number of the loop. These results test continuity rather than exact frame delivery.

### First picture

Five alternating XWayland launches per path used the same 2160p60 test pattern. Times are medians from process start with warm caches. The visual check sampled the window for the expected red and green regions. This includes startup, decode and presentation.

| Path | Window (ms) | Visible picture (ms) |
| --- | ---: | ---: |
| Baseline | 334 | 558 |
| Software control | 351 | 594 |
| VA-API + Vulkan | 355 | 582 |
| Vulkan Video | 353 | 586 |

The CPU saving applies to ongoing playback. The first visible picture with VA-API and Vulkan took 24 ms longer than the baseline and 12 ms less than the same package with software rendering.

### Decoder and isolation checks

The [offscreen probe](../../apps/desktop/native/src/player/isolation/linux.rs) queried `hwdec-current` inside the playback worker. Its 1920 × 1080 output goes through shared system memory for inspection. Compare the probes to one another. The real window uses DMA-BUF and has different timing. The first second counts as startup and the next eight seconds as steady playback.

| 2160p60 AVC | Actual decoder | Frames/s | Startup drops | Subsequent drops |
| --- | --- | ---: | ---: | ---: |
| Sandbox, software rendering | `vaapi-copy` | 60.15 | 1 | 0 |
| Sandbox, Vulkan rendering | `vaapi` | 60.08 | 0 | 0 |
| Full access, Vulkan rendering | `vaapi` | 59.99 | 0 | 0 |
| Sandbox, Vulkan rendering | `vulkan` | 60.08 | 1 | 0 |
| Full access, Vulkan rendering | `vulkan` | 60.00 | 0 | 0 |

The sandboxed probe also decoded 2160p30 HEVC Main 10, 1080p30 AV1 10-bit, 1080p30 VP9 and 1080p60 AVC with 90° rotation metadata. Both decoder preferences produced their requested hardware decoder. Vulkan Video reported one startup drop on the rotated clip. All eight codec runs sustained the input rate after startup. The 10-bit fixtures were SDR. HDR, wide gamut, high-refresh inputs, different GPUs for rendering and display, and non-AMD drivers remain unverified.

For color, the GPU paths produced the same RGB pixels in the visible 2160p30 BT.709 bar pattern at window widths of 800, 851, 990 and 1152 pixels. Against the software path the mean absolute channel error ranged from 0.94 to 2.76 on a 0–255 scale. Individual channel differences reached 130 near sharp boundaries. This comparison covers scaling and conversion of a test pattern, not general image fidelity.

With the original libmpv in place of the test runtime, the player logged a software fallback and the visible counter advanced 420 times in seven seconds without skipping a number. With the experimental runtime, the Vulkan validation layer including synchronization validation reported no errors on the **host** during the resize runs. The isolated worker clears the layer settings on launch and was outside that check.

The paused resize and seek test also rejected a missing DMA-BUF slot and retried at the same size through a memory surface. Both GPU modes produced the expected paused picture without resuming the video.

## Recording and plugin regression checks

In a temporary profile with the published Capture Tools and Subtitle Typography 3.8.0 plugins enabled, each GPU path produced a 3840 × 2160 PNG and two original-stream MKV clips. The four clips (3.68–4.95 seconds) started on a keyframe, contained 3840 × 2160 H.264 and 48 kHz AAC and passed a decode check. No change to the plugin API or the installed user's preferences was required.

With Media Library 3.8.0 also enabled, the XWayland test opened the library from the browser's folder menu. It sampled the visible counter in the 312 × 176 mini-player, folded and reopened it, dragged it 260 pixels left and 48 pixels up, then returned to the 1120 × 630 main video. Both GPU modes showed 120–122 distinct, consecutive counter values in each two-second sample, including the first observation. Neither mode fell back to system memory.

The locally generated 4K60 fixture placed keyframes about 4.17 seconds apart. A short original-stream clip taken between keyframes could contain only non-key video packets on the software baseline and both GPU paths. [mpv's cache dump](https://mpv.io/manual/stable/#command-interface-dump-cache) can only include packets still available in the demuxer cache.

When the starting position is missing from the seekable cache, the Linux [writer](../../apps/desktop/native/src/player/capture/linux_remux.rs) can copy the original packets from the pinned input into a temporary file. It does this on demand after stopping, without increasing the playback cache. It reopens the original descriptor with an independent file position for each writer. The system FFmpeg runs in its own bubblewrap sandbox with the [fd protocol](https://ffmpeg.org/ffmpeg-protocols.html#fd) and the selected internal audio and video streams. No additional folder, GPU or audio device is mounted for that process. With [input seeking and stream copy](https://ffmpeg.org/ffmpeg.html#Main-options), the clip can include time from the preceding keyframe.

If remuxing or output validation fails, the writer checks the bounded mpv dump first and then the continuous recording. This also covers a missing or unsuitable `/usr/bin/ffmpeg`. The original short-clip limitation may remain in those fallbacks. Live streams, external audio tracks, album art and non-isolated playback do not opt into recovery. On Bazzite the additional regression tests verified both selected embedded subtitle tracks and an attachment in MKV, and checked that a cancelled recovery preserved the exact bounded dump.

The [long-GOP regression](../../apps/desktop/native/src/player/capture/tests/linux_recording.rs) replaces the source path, switches playback to another file and saves MKV, MP4 and TS concurrently. It checks the first packet for a keyframe, decodes video, checks selection of the second audio track at 48 kHz and verifies that the replacement file stayed untouched. The [capture test](../../apps/desktop/native/src/player/capture/tests/linux_vulkan.rs) exercises paused screenshots with and without subtitles, recording and seeking.

To rerun the hardware tests, place the experimental AppImage libraries in `lib` next to the Rust test binary or in the package's `usr/lib` next to `usr/bin`. Set the dynamic library path for the test process accordingly. Set `OPENPLAYER_TEST_BWRAP=1` and run the desktop library tests matching `sandboxed_` with `--ignored --test-threads=1` for each GPU mode. The recording check also needs system FFmpeg and ffprobe.
