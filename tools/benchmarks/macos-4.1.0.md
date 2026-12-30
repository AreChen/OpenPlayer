# Apple Silicon playback for 4.1.0

## GPU release candidate

On Apple Silicon the primary local worker uses VideoToolbox and libmpv's
offscreen OpenGL renderer. Three private IOSurfaces carry frames up to
1920 × 1080. The host verifies the worker PID before sending rights, chooses
the size, and reads the completed image with Metal for the existing GPUI
image path. Larger viewports use worker readback at the requested size.
Plugin viewports keep the software renderer. Use
`OPENPLAYER_MACOS_VIDEO=software` to compare with the same binary and policy.

The M3 Ultra ran the same 0.42.0 app with a 1920 × 1080, 60 Hz display.
CPU represents eight seconds of process-tree usage (one core = 100%).
Footprint is the median of nine sums for host and worker. Shared allocations
may count twice. Separate ten-second ScreenCaptureKit samples measured
frame-number changes in the player window, including compositor and capture
effects. The first 4K run had substantial jitter. Neither sample establishes
a sustained presentation rate or a decoder drop count.

| Input | Renderer | CPU | Footprint, MiB | Visible changes/s | p95 interval, ms |
| --- | --- | --- | --- | --- | --- |
| 4K60 | Software | 109.18% | 765 | 59.86 | 17.89 |
| 4K60 | GPU | 42.05 / 41.96% | 1716 / 1719 | 49.36 / 59.91 | 33.97 / 18.38 |
| 1080p60 | Software | 93.91% | 658 | 59.92 | 17.81 |
| 1080p60 | GPU | 41.73 / 40.54% | 1579 / 1580 | 58.33 / 60.02 | 18.81 / 18.07 |

Both libmpv 0.41 and 0.42 completed native VideoToolbox playback, subtitle
screenshots, recording, paused resizing through 1921 × 1081, and seek tests.
An invalid worker PID resulted in software rendering in the same worker.
An injected Metal copy failure retired the pool and kept worker readback.
The tests used SDR. High-DPI, HDR and prolonged playback still need coverage.

## Software scaler baseline

Same M3 Ultra Mac Studio and display as the [4.0.0 baseline](macos-4.0.0.md):
macOS 27.3.1, 1920x1080 at 1x and 60 Hz. **4K is the input, not the screen.**
Compared a release build of `0fcdb42` to the app copied from the local arm64
DMG built on `2877de0` with the macOS scaler change. Both used mpv 0.42.0_1,
VideoToolbox-copy, separate temporary profiles and generated clips only.

## Playback

Use a 42 s H.264 testsrc2 clip (8-bit yuv420p, h264_videotoolbox, GOP 2 s,
48 kHz stereo AAC silence). Input rates for 1080p30/60 and 2160p30/60 were
8/14 and 28/48 Mb/s respectively. For cadence, overlay a black strip through
the middle, height two units (unit = width/32), with a white sync box at x=2
units and 12 white boxes at x=4+2i units when frame number bit i is set.
Each box is one unit wide. Launch with the clip, wait 3 s, press Enter for
full screen and allow about 1 s to settle.

| Build / access | Input | Output | CPU host / worker | Footprint host / worker (MiB) | Changes/s | p50 / p95 ms | mpv drops |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Base sandbox | 4K60 | Full | 9 / 106 | 556 / 232 | 35.63 | 33.02 / 34.84 | 262 |
| Candidate sandbox | 4K60 | Full | 14 / 98 | 564 / 193 | 59.97 | 16.67 / 17.86 | 0 |
| Candidate full access | 4K60 | Full | 14 / 99 | 563 / 206 | 58.40 | 16.65 / 17.98 | 0 |
| Candidate sandbox | 4K60 | 1280x720 | 8 / 68 | 520 / 175 | - | - | 0 |
| Candidate sandbox | 1080p60 | Full | 14 / 81 | 564 / 90 | - | - | 0 |
| Candidate sandbox | 4K30 | Full | 7 / 81 | 564 / 180 | - | - | 0 |

CPU is percent of one core from user + system time; footprint is median
`ri_phys_footprint` from proc_pid_rusage over about 10 s (30 s windowed).
Read the player monitor's cumulative drops after sampling, including startup
and transition. Separately sample just the window at 640x360 with
ScreenCaptureKit at 60 Hz for about 10 s, counting changes in the low six
counter bits and intervals by sample timestamp. Capture can itself miss
frames. This is not scanout timing; single runs do not establish a difference
between access modes.

Windowed worker footprint ranged from 171 to 179 MiB over 30 s. The candidate
also includes the demuxer buffer change in `2877de0`; do not attribute the
memory difference to scaling alone. Six warm sandbox launches with 1080p30
had median window / visible video times of 323 / 602 ms (4.0.0: 320 / 643 ms).

## Isolating the cost

Temporary release instrumentation on the base, 4K60 to 1080p, first eight
samples discarded. Median milliseconds over 4 s (Lanczos) or 5 s (bicublin).
Render includes mpv software rendering and libswscale, **not** just the filter.
Packing is separate. Socket reads and writes overlap; do not add them.

| Filter | Path | Render | Pack BGRA | Read | Write | Drops |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Lanczos | Sandbox | 26.04 | 0.15 | 0.82 | 0.78 | 78 |
| Lanczos | Full access | 25.93 | 0.15 | 0.82 | 0.78 | 77 |
| Lanczos | In-process probe | 25.59 | 0.14 | - | - | 77 |
| Bicublin | Sandbox | 14.93 | 0.15 | 0.78 | 0.74 | 0 |
| Bicublin | Full access | 15.01 | 0.15 | 0.74 | 0.70 | 0 |
| Bicublin | In-process probe | 14.45 | - | - | - | 0 |

Decoder drops were zero. Removing IPC in the probe did not recover the
16.67 ms budget. Bicubic took 17.93 ms and fast Lanczos took 17.36 ms.
Keep the existing transport, permissions, output dimensions and precision
(`sws-fast=no`). No in-process playback path was added.

## Quality and regression checks

Only the main local playback worker switches to bicublin (cubic luma, linear
chroma) at >= 3840x2160 pixels by area, >= 50 fps and both output dimensions
strictly smaller than the post-filter frame. Reevaluate on track and viewport
changes. Compare paused frames after an exact seek to 1 s against Lanczos
in a separate sandbox probe, excluding alpha for channel error and PSNR:

| Input to output | Mean absolute error / 255 | Max error | PSNR |
| --- | ---: | ---: | ---: |
| 4K60 to 1920x1080 | 0.369 | 74 | 40.55 dB |
| 4K60 to 1673x961 | 0.325 | 68 | 42.12 dB |

Saturated edges can differ visibly. Equal-size 1080p60 and 4K60 frames and
4K30 to 1080p matched byte for byte. The worker regression test also covers
one-axis resizing and switching tracks. In the packaged app, checked paused
seek from 2 to 12 s with changing external SRT cues, including Chinese,
two native fullscreen round trips, restored window geometry and clean exit.

These are short local comparisons, not release thresholds. No Intel, Retina,
physical 4K output, HDR/10-bit, sustained playback, continuous resize,
plugin performance, texture upload timing or whole-system energy measurements.

## IOSurface and Metal experiment

In a separate copy of `1bac590`, the Mac test used the same M3 Ultra and
4K60 input at 1080p fullscreen. It kept the playback worker inside Seatbelt.
The host allocated private IOSurfaces and transferred access to a verified
worker via a one-time Mach port. The worker used libmpv's offscreen OpenGL
renderer and VideoToolbox without decoder copy. A Metal texture in the host
sampled the resulting surface. The direct presentation prototype also
removed the host readback before GPUI.

| Test path | Host + worker CPU (one core = 100%) | Worker footprint (MiB) |
| --- | ---: | ---: |
| Existing software output | 108.16% | 200.78 |
| IOSurface with Metal sampling and readback | 39.10% | 851 |
| IOSurface with direct Metal presentation | 35.41% | 854.45 |
| Direct Metal with bilinear chroma | 35.22% | 751.44 |

The direct prototype reached about 60 visible changes per second in one
run. With bilinear chroma and no continuous screen capture, Metal completed
59.87 new surfaces/s at 4K60 input. This measures completion on the GPU.
In a separate captured run, visible changes fell to 47.58/s. The first
completed GPU work showed about 458 MiB in graphics accounting. The separate surface-copy
microbenchmark measured 216–220 µs using Metal and 230–235 µs via MoltenVK.
It does not compare two full playback pipelines. macOS footprint accounts
for memory differently from [Linux PSS and DRM](linux-vulkan-4.1.0.md).

The intermediate path produced 3840 × 2160 captures with and without subtitles
and a 6.03-second H.264/AAC recording. These checks did not establish plugin
coverage for the direct presentation prototype. The table captures an earlier comparison. The final candidate keeps GPUI image presentation and uses the adaptive scaler on software fallback.

### Comparing active graphics memory on the same Mac

Mac Studio M3 Ultra, macOS 27.3.1, 1920 × 1080 full screen at 60 Hz, 1×.
Both synthetic H.264 clips ran at 60 fps with a silent AAC track. The
4K input was downscaled to 1080p. OpenPlayer used 1bac590 and libmpv 0.42.
The prototype kept Seatbelt, used direct VideoToolbox decode, bilinear
chroma, four IOSurfaces and host Metal sampling. Standalone mpv 0.41 used
`--no-config` and gpu-next with macvk/MoltenVK. Its default used software
decode. The two other runs selected VideoToolbox with and without copy.
These are product comparisons. Versions, filters, UI and process models vary.

| Path | 4K CPU | 4K footprint (MiB) | 1080p CPU | 1080p footprint (MiB) |
| --- | ---: | ---: | ---: | ---: |
| OpenPlayer default | 110.45% | 765.93 | 91.72% | 662.13 |
| OpenPlayer direct prototype | 41.00% | 1305.07 | 34.05% | 1158.67 |
| mpv default | 73.26% | 1892.05 | 39.15% | 1247.50 |
| mpv VideoToolbox-copy | 47.85% | 1478.28 | 39.76% | 1138.39 |
| mpv VideoToolbox | 37.16% | 1399.36 | 35.07% | 1115.24 |

The table uses the first run per case. CPU counts a logical core as 100%.
After 4.4 s of warmup, nine samples spanned about eight seconds without
screen capture. Footprint is the median sum of `ri_phys_footprint` across
the process tree. Shared pages can appear more than once. WindowServer,
system media services and other driver processes are outside the tree.
Do not add the graphics category to this value or compare it directly to
Linux PSS. Separate window captures saw 52.29 then 59.91 visible changes/s
for the 4K prototype, and 51.02 then 59.46 for the 1080p default. Capture
can miss changes and cannot measure physical scanout.

Independent 16 × 16 clear tests without mpv, GPUI or video decoding
showed about 456 MiB of graphics accounting after the first completed
draw with either Metal or OpenGL. A second queue in the same process
added about 5 MiB. Two continuously drawing processes each showed about
456 MiB. With the Metal queue still alive, stopping submission for about
one second reduced the reading to 5.94 MiB. This does not establish how
many physical pages are unique. In a separate 4K prototype run the worker
footprint fell from 744 to 251 MiB after five seconds paused, then rose
to 757 MiB on resume.

No native 4K display, HDR or long playback was tested in this comparison.

### Can the Mac use the Linux Vulkan renderer?

The shared candidate is mpv's offscreen renderer with a libplacebo Vulkan
device. Linux uses a private extension to the [libmpv render interface](https://github.com/mpv-player/mpv/blob/v0.42.0/include/mpv/render.h).
The macvk window backend alone does not provide this interface. A Mac port
would keep VideoToolbox and use [mpv's Metal texture mapping](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/hwdec/hwdec_vt_pl.m)
for decoder output. It would need to import host-owned private IOSurfaces
into the worker, signal completion, then sample them in GPUI's Metal pass.
Each slot must stay unavailable for reuse until the host has finished reading.

On the same M3 Ultra, MoltenVK 1.4.1 returned 131 device extensions for
Vulkan 1.1 and 1.4.334. The device exposed four graphics/compute/transfer
queue families. None supported video decode. Vulkan Video H.264/HEVC,
DMA-BUF, external-memory FD and DRM modifiers were absent. Device creation
with `VK_EXT_external_memory_metal` and [`VK_EXT_metal_objects`](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_metal_objects.html)
succeeded. This checks capabilities only. It does not test cross-process
IOSurface import, synchronization or a sandboxed OpenPlayer Vulkan port.

An independent offscreen 16 × 16 BGRA8 clear submitted one render pass
every 16 ms and waited for the queue each time. With and without enabling
the Metal extensions, graphics accounting went from 0.08 to 776.42 MiB
on the first submission, stayed there through 120 draws and fell to
6.02 MiB after 1.8 s idle with the device still alive. This is a small
driver activity test. Do not extrapolate it to unique memory, expected
player footprint or a constant penalty for Vulkan.

An additional paired check used the installed standalone mpv 0.41.0
with `--no-config --gpu-api=vulkan --gpu-context=macvk --hwdec=videotoolbox`.
The only change between runs was the video output. The input was the same
silent 4K60 H.264 test at 1080p fullscreen. Both logs confirmed MoltenVK
and `videotoolbox[nv12]`. At each of nine samples over about eight seconds,
both `hwdec-current` and `hwdec-interop` were `videotoolbox`. The frame drop,
decoder drop and delayed VO counters remained zero in both cases.

| Output | CPU (one core = 100%) | Median footprint (MiB) | Last graphics sample (MiB) |
| --- | ---: | ---: | ---: |
| `--vo=gpu` | 41.16% | 1462.89 | 1092.03 |
| `--vo=gpu-next` | 44.30% | 1420.45 | 1065.72 |

The classic GPU output uses the same renderer family as the Linux
experiment. This supports testing a shared renderer with platform-specific
surfaces. One run per output without screen capture establishes neither
presentation cadence nor a performance ranking. These figures also use
different mpv versions and rendering options from the OpenPlayer prototype.

### Sandboxed OpenPlayer prototypes on the M3 Ultra

We then ran both designs in separate copies of `1bac590`, with mpv 0.42.0,
FFmpeg 9.1, libplacebo 7.387 and GPUI Fast 0.1.24. A 42-second silent
H.264 4K60 clip played fullscreen on a physical 1920 × 1080 display at
60 Hz. Each cell lists both runs. CPU is the process tree over about eight
seconds starting 4.4 seconds after launch. Footprint sums both processes
at each of nine samples and takes the median. Shared allocations can
count twice. Graphics is a separate dirty memory sample and overlaps
footprint. WindowServer is excluded. Changes/s comes from a separate
ScreenCaptureKit pass reading frame numbers for about ten seconds.

| Presentation | CPU (one core = 100%) | Footprint (MiB) | Graphics (MiB) | Visible changes/s |
| --- | ---: | ---: | ---: | ---: |
| Default | 107.81 / 107.42 | 755 / 766 | 469 / 469 | 59.86 / 55.08 |
| Host Metal sampling, worker software output | 93.95 / 95.96 | 734 / 719 | 461 / 461 | 59.94 / 59.99 |
| Offscreen Vulkan via MoltenVK | 36.66 / 36.40 | 1651 / 1647 | 1383 / 1384 | 59.90 / 57.53 |
| Earlier CGL prototype | 13.68 / 36.02 | 1304 / 1307 | 1068 / 1068 | 53.77 / 55.38 |

Both new prototypes kept the Seatbelt worker. Reading its executable and
binding a socket remained denied. The host checked the worker PID before
granting private IOSurface access over a Mach port.

- **One drawing process.** VideoToolbox-copy and the existing software
  scaler wrote BGR0 directly to an IOSurface. Only the host presented
  with Metal. Worker graphics were about 0.02 MiB. mpv reported no drops
  in either timing run. With limited-range BT.709 SDR bars, mean absolute
  RGB8 difference against the default at fullscreen was 0.0001, maximum 2.
  Paused subtitle seeking, two fullscreen cycles, 4K screenshots with and
  without subtitles and a 6.031-second H.264/AAC MKV including preroll
  worked. A separate capture run ended with one dropped frame.
- **Vulkan.** The Linux renderer's `gl_video` and `ra_create_pl` could
  be reused. VideoToolbox provided native textures. The worker imported
  Metal textures with `PL_HANDLE_MTL_TEX`, waited with `pl_gpu_finish`
  and handed the surface to GPUI for direct sampling. The port needed
  neither DMA-BUF nor an explicit pixel readback. mpv reported 8 and 7
  drops. The same color test gave a mean difference of 0.5637 and a
  maximum of 116. Subtitle and recording checks were not repeated here.

Neither of these two alternatives was selected. The host-only drawing prototype needs a GPUI
Apple change for BGRA sampling and retention until GPU completion. Its
four fixed slots are capped at 1080p. Before adoption it needs dynamic
resizing, validation of worker replies, recovery on failure and coverage
for mini mode, plugin viewports, screen recording, Retina and long runs.
The Vulkan prototype carries a much higher memory cost and needs work on
color and frame pacing.
