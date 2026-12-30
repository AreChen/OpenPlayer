# Linux playback measurements for 4.1.0

These measurements cover the default software renderer. The [Vulkan and DMA-BUF experiment](linux-vulkan-4.1.0.md) compares the same texture reuse build with two hardware paths and reports graphics memory separately.

## Test setup

Bazzite 45 (Kinoite), KDE Wayland, Ryzen Z1 Extreme, Mesa 26.3.2, PipeWire 1.6.12 and a 1920 × 1080 display. The source was generated H.264 at 60 fps with a silent AAC track, about 114 Mbit/s at 3840 × 2160. Both builds used the same mpv 0.42.0, FFmpeg 9.1 and VA-API copy-back. The 4K tests measure downscaling to 1080p. Results are for one machine and short clips.

### Playback worker

The baseline was `0fcdb42` with only the measurement harness added. The candidate adds bounded local demux history, adaptive downscaling and PipeWire Pulse timing. Both access modes use a child process. The sandbox runs real bubblewrap. The test requests frames directly, skipping GPUI texture upload and the compositor.

Three rounds for 4K and two for 1080p alternated the run order. Each run lasted about nine seconds. FPS and p95 inter-frame gaps exclude the first second. FPS counts delivered buffers, including redraws. mpv's drop counter includes startup. CPU sums the process tree, with one busy logical CPU at 100%. PSS is the sum of proportional resident memory across those processes, sampled every 480 ms from 1.6 seconds after launch, with the final sample near 8.4 seconds. Tables show medians.

| Input and mode | FPS | p95 gap (ms) | mpv drops by run | CPU | Final PSS (MiB) | mpv demux cache (MiB) |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 4K60 baseline, sandbox | 51.24 | 26.90 | 77, 77, 72 | 129.1% | 341.6 | 138.67 |
| 4K60 candidate, sandbox | 60.08 | 20.66 | 1, 1, 0 | 103.9% | 234.5 | 18.14 |
| 4K60 candidate, full access | 60.00 | 20.83 | 0, 1, 1 | 103.8% | 233.0 | 16.54 |
| 1080p60 baseline, sandbox | 55.36 | 31.07 | 37, 41 | 74.65% | 153.85 | 36.13 |
| 1080p60 candidate, sandbox | 60.08 | 19.73 | 0, 0 | 80.45% | 129.25 | 6.85 |

The 1080p runs delivered more frames and used more total CPU. One additional HEVC 10-bit 4K30 run delivered 29.92 fps with one drop. A 1080p30 AV1 10-bit run delivered 29.99 fps with zero drops. Both retained Lanczos.

### What changed

- Local playback stops donating spare forward cache capacity to played packets. The requested recording preroll stays at 4 MiB and the active recording override is unchanged. Median 4K forward bytes stayed close (17.02 versus 16.79 MiB). Cache bytes and PSS are different measurements and should not be added.
- At UHD pixel counts and 50 fps or higher, the main worker uses bicubic luma and bilinear chroma when shrinking both axes. This [policy](../../apps/desktop/native/src/player/isolation/scaler.rs) is shared with macOS. The Linux control thread consumes the latest size alongside existing mpv events. Median time in draw and transfer fell from 18.12 to 11.42 ms in the combined change. No frame size or color precision setting changed. On a single paused test pattern at 1.0 s, RGB PSNR against Lanczos was 40.73 dB at 1920 × 1080, 41.45 dB at 1280 × 720 and 42.61 dB at 1441 × 811. At 1080p about 2.76% of channel values differed by more than four levels. These figures describe this pattern only.
- With the faster scaler and no audio track, the sandbox reached 60.01 fps with zero drops. With silent AAC it still showed long gaps. Selecting Pulse in full access reproduced the gaps. On a positively identified PipeWire Pulse server, the sandbox now uses server timing through [mpv's Pulse option](https://github.com/mpv-player/mpv/blob/v0.42.0/DOCS/man/ao.rst#L163-L184). This preserves native PulseAudio defaults and keeps PipeWire sockets and the desktop session bus outside the sandbox. Long-term audio sync, Bluetooth and native PulseAudio hardware were not measured.

### Packaged application

Two alternating Wayland runs per AppImage used temporary profiles and the same 4K60 clip in a window. The baseline was a local 4.0.0 build using the same media runtime. CPU and final PSS include the parent and descendants. Sampling ran from 2.3 to about 9.5 seconds. The Wayland trace counts buffer attachments, including UI redraws. It cannot measure unique visible frames.

| AppImage | CPU | Final PSS by run (MiB) | Buffer attachments/s |
| --- | ---: | --- | ---: |
| 4.0.0 | 125.2% | 409.4, 409.7 | 55.7 |
| 4.1.0 candidate | 100.2% | 285.7, 297.3 | 60.2 |

On XWayland the candidate played in a window, resized to 851 × 499 and 990 × 590 and exited cleanly via `WM_DELETE_WINDOW`. Image samples showed changes at both sizes but some consecutive samples repeated. This is a functional check only. Native Xorg, HDR, physical UHD displays and sustained playback remain unmeasured.

### Linux texture reuse follow-up

This comparison isolates the presentation change after `1bac590`. Both builds use the same bubblewrap policy, media libraries, decoder settings and software scaler. Run the baseline and the installed candidate twice each in ABBA order per clip with fresh profiles. Use generated 18-second H.264 testsrc2 clips (x264 ultrafast, CRF 23 for HD and 24 for UHD, silent stereo AAC). Measure windowed Wayland playback without protocol tracing, using the same sampling interval as the packaged application above. Each column gives the two-run mean. PSS excludes GPU allocations and the host is already included in the tree.

| Input | Presentation | Host PSS at end (MiB) | Tree PSS at end (MiB) | Tree CPU |
| --- | --- | ---: | ---: | ---: |
| 1080p60 | Image per frame | 85.25 | 190.85 | 67.25% |
| 1080p60 | Reused texture | 79.90 | 186.30 | 66.00% |
| 2160p60 | Image per frame | 85.50 | 291.00 | 97.50% |
| 2160p60 | Reused texture | 79.35 | 283.50 | 96.45% |

Total CPU varied between runs. The consistent improvement was host memory. In separate traced runs the candidate attached buffers about 60 times per second. A 720 × 236 crop of generated SMPTE bars matched the baseline byte for byte at both 851 × 499 and 990 × 590 on XWayland. Both windows closed cleanly. An experimental limit of five extra decoder frames did not consistently reduce VA-API memory on this device, so the Windows decoder setting stays specific to D3D11.

The Linux main and mini views reuse a GPUI wgpu texture until its dimensions change. Creation or update failure selects image presentation for that renderer, starting with the current frame. The upload still needs a private BGRA copy from the isolated worker. The Metal backend uses a different staging path and keeps image presentation.

### Reproduction

Use a locally generated clip longer than ten seconds and the same media libraries in both the parent and the worker. For a portable test binary, place the AppImage's `usr/lib` at `lib` next to the executable. Run each case as a fresh process. `direct` provides an in-process reference using mpv's default scaler without the worker's adaptation.

```sh
OPENPLAYER_TEST_BWRAP=1 OPENPLAYER_BENCH_MODE=sandbox \
OPENPLAYER_CLIP_SOURCE=/absolute/path/to/generated.mp4 OPENPLAYER_BENCH_WIDTH=1920 \
cargo test --release --locked -p openplayer-desktop --lib measure_linux_playback -- --ignored --nocapture --test-threads=1
```
