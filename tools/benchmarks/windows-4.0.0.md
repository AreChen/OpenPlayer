# Windows 4.0.0 test build and 3.10.5

This run compares the Windows [local media sandbox](../../docs/architecture/windows-isolation.md) to 3.10.5 on the same PC. Playback cadence stayed close on both test videos. The new build used more private memory during playback. These observations do not set a release threshold.

## Playback in the initial test build

This comparison predates the change to wait briefly for a video frame before showing the window on direct launch. A responsive window can now appear later even when the first frame arrives sooner. Use the source-frame timings to compare decoder and presentation latency.

Windows 10.0.26300, Core i9-13900K, two GeForce RTX 3080 Ti cards, NVIDIA driver 32.0.16.2147. Both x64 release builds used the same libmpv DLL with SHA-256 `94fb87247732c59915cd59808bc582e843a71c22214b7b6c1e5563aa8149cef4`. The baseline was built from the player code at v3.10.5. The 4.0.0 executable and its DLL were unpacked from the full NSIS installer and compared with the build outputs.

Each cell is the median of five launches per version, alternating the launch order each round. All 30 runs used fresh test profiles. [windows.ps1](windows.ps1) waited three seconds after the first responsive window and sampled for five seconds at 250 ms intervals. The 60 fps H.264 sources were 23-second silent FFmpeg test patterns. Effects were off. As in the existing benchmark, dimensions refer to the input video. Windows can scale the output to the available desktop.

| Input | Version | Responsive window | First source frame | Frame interval p95 | p99 | CPU | Private memory |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 3.10.5 | 352 ms | — | — | — | 0.000% | 18.78 MiB |
| Idle | 4.0.0 | 347 ms | — | — | — | 0.000% | 19.59 MiB |
| 1080p60 | 3.10.5 | 359 ms | 550.3 ms | 17.59 ms | 18.02 ms | 0.253% | 88.36 MiB |
| 1080p60 | 4.0.0 | 363 ms | 542.0 ms | 17.58 ms | 17.90 ms | 0.282% | 101.71 MiB |
| 2160p60 | 3.10.5 | 326 ms | 540.2 ms | 17.66 ms | 17.96 ms | 0.311% | 199.54 MiB |
| 2160p60 | 4.0.0 | 327 ms | 539.6 ms | 17.60 ms | 17.92 ms | 0.331% | 229.83 MiB |

CPU and private resident memory include the host and its direct player workers. No worker was active at idle and one playback worker was active with video. These figures exclude VRAM. An additional 13.36 MiB at 1080p and 30.29 MiB at 2160p are differences of unrounded medians. At 2160p the individual memory readings ranged from 164.73 to 207.09 MiB on 3.10.5 and from 217.28 to 290.35 MiB on 4.0.0. The upper reading occurred on the first 4.0.0 2160p launch. All five readings were retained.

Frame timings measure the return from source-frame Present, including warm-up. Physical scanout and generated frames are separate. For example, the 1080p first-frame readings ranged from 514 to 737 ms on 3.10.5 and 513 to 579 ms on 4.0.0. Small differences within that spread cannot establish a speedup.

## Direct launch and single-video repeat

This follow-up compares the initial and revised 4.0.0 Windows builds on the same machine with effects off. The revised build starts the local worker while resolving files, delays showing the window until a frame arrives (with a 500 ms fallback after window creation), and lets mpv loop a seekable local video. It refreshes color information when video parameters change and checks the loop counter after playback restarts.

The table shows the largest interval between source-frame presents within 320 ms of each of the first three expected loop boundaries. Times are relative to the first present. Each range covers all three boundaries in each run. These short runs use generated silent clips and fresh profiles.

| Input | Initial build | Revised build | Runs, initial / revised |
| --- | ---: | ---: | ---: |
| Solid MP4, 30 fps | 77–160 ms | 49–50 ms | 3 / 2 |
| Solid WebM, 30 fps | 112–139 ms | 54–63 ms | 1 / 1 |
| WebM, 23.976 fps, five black frames at the start | 101–130 ms | 49–51 ms | 1 / 2 |

For a separate visibility check, we sampled a pixel inside the test window. The green channel of the solid MP4 first exceeded 64 at 264–298 ms after the first visible sample in the initial build. In both revised runs the first sample was already green, 641 and 720 ms after process launch. No sampled black interval appeared on repeat for either solid clip. The five-frame intro remained visible on every repeat. Launch time still varied, with the first visible sample of the intro clip at 1,240 and 650 ms in the revised build. The pixel check can miss a flash between samples.

## Neural rendering and frame generation

The release-mode test executable ran the installed DLSS NR 2.2.0, XeMFG 2.2.0 and LSFG4 3.3.0 providers in disposable test profiles. Only generated media was used. The following pairs show source frames and additional frames reported by the provider in a six-second sample.

| Source | NR cap | Provider | Factor | 3.10.5 | 4.0.0 |
| --- | ---: | --- | ---: | ---: | ---: |
| 720p30 | 15 fps | XeMFG | 2× | 90 + 90 | 90 + 90 |
| 720p30 | 15 fps | XeMFG | 4× | 90 + 270 | 91 + 273 |
| 720p30 | 15 fps | XeMFG | 6× | 89 + 445 | 90 + 450 |
| 720p30 | 10 fps | XeMFG | 2× | 60 + 60 | 61 + 61 |
| 720p30 | 15 fps | LSFG4 | 2× | 90 + 90 | 90 + 90 |
| 720p30 | 15 fps | LSFG4 | 3× | 90 + 180 | 90 + 180 |
| 720p30 | 15 fps | LSFG4 | 4× | 90 + 270 | 90 + 270 |
| 1080p60 | 15 fps | XeMFG | 2× | 91 + 89 | 91 + 91 |
| 1080p60 | 15 fps | XeMFG | 4× | 90 + 270 | 90 + 270 |
| 1080p60 | 15 fps | LSFG4 | 2× | 90 + 90 | 90 + 90 |
| 1080p60 | 15 fps | LSFG4 | 4× | 90 + 270 | 90 + 270 |
| 2160p60 | 10 fps | XeMFG | 2× | 60 + 60 | 61 + 61 |
| 2160p60 | 10 fps | LSFG4 | 2× | 60 + 60 | 60 + 60 |

The 4.0.0 720p and 1080p runs also checked six regions of the visible test pattern on three occasions per mode. All passed. The 2160p test used a 3840 × 2160 viewport and checked provider counters only. These checks help detect a blank or occluded surface even when counters are advancing. They do not measure physical refresh rate or the visual accuracy of interpolation.

Additional 4.0.0 checks on 720p30:

- Split GPUs with NR on GPU 1 and interpolation on GPU 0. XeMFG at 15 fps and 2× reported 90 + 90. LSFG4 at 15 fps and 3× reported 90 + 180. Both worked at 10 fps and 2×.
- After 28 rapid changes per provider, each returned to 60 + 60 at 10 fps and 2×. Both completed two loop transitions and returned to 90 + 90 at 15 fps and 2×. LSFG4 also reported 90 + 180 after a seek at 3×.
- The LSFG4 test kept subtitles out of the input to the effects pipeline, checked the subtitle layer and its removal, and verified restoration on pause and resume. Enhanced PNG, H.264/AAC recording and offline enhanced export produced readable outputs. Enhanced capture requires a provider that exposes output frames.
- The plugin CLI accepted seven installed packages. Beyond the three providers exercised here these were AI subtitles 2.3.2, capture tools 2.2.0, subtitle typography 2.0.0 and rounded theme 3.7.0. Manifest validation alone does not establish runtime compatibility of every plugin feature.

## Browser previews

Three runs of `measure_cover_loading` per version used five different test videos, including the 4K source. The benchmark also checks the returned images. Medians in milliseconds:

| Workload | 3.10.5 | 4.0.0 |
| --- | ---: | ---: |
| First five covers, forced serial | 578.10 | 812.25 |
| Parallel generation | 401.63 | 431.96 |
| Session cache | 0.38 | 0.35 |
| Empty disk cache | 391.46 | 424.10 |
| Populated disk cache | 1.66 | 1.81 |
| First hover frame | 31.74 | 51.85 |
| Five hover frames | 351.13 | 352.09 |

Serial delivery waits for each cover before requesting the next. It runs first in a fresh process and includes sandbox startup. The other modes can reuse workers. The parallel and cold-cache medians increased by about 30–33 ms per five covers. Hover times are the medians of 15 requests per version. All tests used local storage and a warm OS file cache. The browser does not scan an entire video before opening it.

## Process lifetime

A separate release-mode test played and stopped a local 720p video 60 times in the same host. It then opened and closed the media browser 32 times. The observer sampled child process IDs alongside the in-process memory probe.

| Checkpoint | Host private working set | Host handles | Live workers at rest |
| --- | ---: | ---: | ---: |
| 30 stops, 22 s rest | 21.91 MiB | 627 | 0 |
| 60 stops, 22 s rest | 22.84 MiB | 623 | 0 |
| 32 browser cycles, 8 s rest | 32.71 MiB | 653 | 0 |

The last observation showed zero live workers after 63 distinct worker IDs. Opening the browser populated caches and retained additional host memory at the final sample. The finite run checks process teardown and does not rule out long-term growth.

## Package

The main executable grew from 32,330,752 to 32,812,032 bytes (+470 KiB, about 1.49%). The four worker roles use the same executable. The complete 4.0.0 x64 installer was 53,450,669 bytes (50.97 MiB). The 9,237,037-byte in-major update requires a matching installation. Use the full installer to test a move from 3.x.

These are local Windows measurements. The Linux checks use the existing Linux playback path. macOS and other GPU or driver combinations were not benchmarked here.
