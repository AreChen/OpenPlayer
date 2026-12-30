# Apple Silicon software scaling for 4.1.0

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
