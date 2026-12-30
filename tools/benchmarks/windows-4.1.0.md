# Windows 4.1.0 candidate and 4.0.0

## D3D11 memory investigation

The baseline for the memory changes is the [first 4.1.0 package](#first-410-package), which already contains the demuxer and recording optimizations. The updated build adds driver buffer reclamation, adjusts the hardware decoder pool and exposes per-process counters. The [exercises](README.md#decoder-memory-and-playback-exercises) use synthetic local media, the same DLL and fresh profiles with default isolation. All builds after 4.0.0 here identify as 4.1.0. Use file hashes to distinguish them.

### Findings

- On a 2560×1440 H.264 clip, a seek increased the first candidate's worker private working set from about 120 to 227 MiB. Shared GPU usage climbed from 36.91 to 140.54 MiB. In a separate page residency probe, the worker went from one to twenty large write-combined regions of 5.4375 MiB each. An unpadded 2560×1440 NV12 frame is 5.27 MiB. Those 19 additional regions account for 103.31 MiB. This is consistent with driver staging capacity. The counters overlap and cannot be added. A plateau after a seek alone does not establish a leak.
- The sandbox handoff uses a shared GPU texture. Its size changes with the target. It does not transmit a CPU copy of every source frame over IPC. D3D11 hardware decoding now reserves five extra frames above codec requirements. The worker requests a trim after a burst of seeks or new targets, with a separate idle notification for a paused player. The broker never trims the device used by NR or interpolation.
- A D3D11 render probe captured frames 4, 12, 24, 33, 41 and 59 from each of eight H.264, HEVC, VP9 and AV1 patterns including unusual dimensions and 10-bit material. The trim ran after frame 17. With five extra decoder frames, the timestamps and all 48 output hashes matched the original settings. A separate pixel comparison found 0 changes in 58,060,800 pixels. Two forced zero-copy trials each changed 36 of the 48 images at matching timestamps and 1,005,431 pixels. Pixel differences do not measure perceptual quality. Zero-copy remains at the pinned mpv default.

### Updated 4.1.0 package

The measurements in this section use the same machine and pinned library as the [first package](#method). Baselines are the installed 4.0.0 executable and the first 4.1.0 package. The new executable was extracted from the full installer. The full and lightweight packages contained identical player and MCP executables. The Zstd unpacker reproduced the original libmpv DLL from the full package. The lightweight update omits the DLL. These checks did not replace the installed application.

| Updated build | Bytes | SHA-256 |
| --- | ---: | --- |
| Windows x64 player | 33,133,568 | `49d487d305bc3c663512f70f6fec050d306d4bf5f0dd866f587b8099e1b7b302` |
| Full installer | 53,539,370 | `b18ecb54d6b60b0915b745b9208dc7e8bd4382ec52505f997ceb74718fb0607a` |
| Lightweight update | 9,325,722 | `76ed8843828f4d0429c9dab7801b5971d432a73941b9099928d8cc5517bb09fd` |

### Continuous playback

Each comparison ran four rounds with alternating launch order, two seconds of settling and five seconds of sampling. The old version for the first three rows is 4.0.0. The last three rows isolate the change from the earlier 4.1.0 package. System GPU counter collection was off during timing. CPU includes the host and media workers, with 100% representing one logical core. First source measures the return of the first source Present after program entry. It excludes OS process setup. P95 and p99 include startup and measure the interval between source frames.

| Baseline | Input | Private memory, MiB | CPU, one core | First source, ms | P95, ms | P99, ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 4.0.0 | Idle | 20.04 → 21.62 | 0.00% → 0.00% | — | — | — |
| 4.0.0 | 1080p60 | 138.43 → 122.54 | 11.20% → 8.55% | 630.64 → 612.14 | 17.93 → 18.06 | 18.99 → 19.00 |
| 4.0.0 | 2160p60 | 257.16 → 178.87 | 10.43% → 12.15% | 617.38 → 626.84 | 17.94 → 18.09 | 18.73 → 19.13 |
| First 4.1.0 | Idle | 20.31 → 20.09 | 0.00% → 0.16% | — | — | — |
| First 4.1.0 | 1080p60 | 122.27 → 118.67 | 9.34% → 10.26% | 601.20 → 608.97 | 18.09 → 17.95 | 19.37 → 18.75 |
| First 4.1.0 | 2160p60 | 202.23 → 178.49 | 11.52% → 10.74% | 608.59 → 611.48 | 18.06 → 17.89 | 18.83 → 18.82 |

These are medians on one desktop. In the 32 non-idle playback runs, one updated 1080p60 run had a 58.3 ms interval starting 155 ms after its first frame, before scheduled reclamation. All other intervals in these runs were under 50 ms. The idle working set of the same binary ranged from 19.98 to 23.42 MiB across the two sets.

A longer comparison of the installed 4.0.0 and the updated 4.1.0 extended the sampling period from five to eleven seconds in four new alternating rounds. The idle median was 22.51 → 23.32 MiB, with 2.48% of one logical core for each. During continuous 2160p60 playback the median dropped from 292.65 to 182.50 MiB and the last five samples from 316.5 to 185.1 MiB. First source was 614.49 → 615.70 ms, p95 was 18.01 → 17.91 ms and p99 was 18.68 → 18.74 ms. CPU was 12.77% → 13.90% of one logical core. The two players' CPU results overlap across trials. We did not see a consistent CPU saving.

A final continuous test used three alternating rounds per build, three seconds to settle and 35 seconds of observation with a 44-second synthetic 4K60 AVC file. The idle player used 22.71 → 22.86 MiB. The table shows medians of the per-run statistics.

| 4K60 playback | 4.0.0 | Updated 4.1.0 |
| --- | ---: | ---: |
| Host private memory, MiB | 26.41 | 27.07 |
| Playback worker private memory, MiB | 281.70 | 159.37 |
| Player total private memory, MiB | 308.20 | 186.57 |
| Final worker private memory, MiB | 300.07 | 160.61 |
| Final total private memory, MiB | 326.65 | 187.64 |
| Peak total private memory, MiB | 338.70 | 189.11 |
| CPU, one logical core | 11.96% | 10.31% |
| First source, ms | 623.72 | 614.67 |
| Source interval p95, ms | 17.85 | 17.80 |
| Source interval p99, ms | 18.51 | 18.42 |

The worker accounted for most of the reduction. Total private memory fell by 39.5% across the observation period and 42.6% at the end. The host increased by 0.66 MiB. The per-process columns and totals are computed independently. None of the 13,687 source intervals across the six runs exceeded 50 ms. The CPU difference changed direction in the shorter test above.

### Resuming and jumping

The first and updated 4.1.0 players ran three rounds with alternating launch order. The H.264 inputs were 1080p60, 1440p25 and 2160p60. Values below are the median of three final private working sets, each computed from the last five readings at 250 ms intervals. Peak is the median of sampled maxima. A player total includes its main process and direct media workers. Dedicated GPU memory and shared GPU counters are tracked separately.

| Action | Worker, MiB | Player total, MiB | Worker peak, MiB |
| --- | ---: | ---: | ---: |
| Resume 1080p60 | 158.4 → 95.0 | 185.9 → 122.3 | 162.2 → 95.2 |
| Resume 1440p25 | 228.6 → 109.0 | 253.9 → 133.6 | 228.8 → 109.0 |
| Resume 2160p60 | 349.4 → 157.5 | 376.1 → 183.3 | 352.5 → 158.1 |
| Pause and seek 1440p25 | 197.6 → 99.6 | 222.1 → 123.7 | 197.6 → 197.6 |
| Four seeks at 1440p25 | 233.0 → 106.7 | 257.9 → 131.0 | 233.0 → 230.1 |

Resume used two seconds of settling and five seconds of sampling. A 13-second paused run and 23-second seek run followed one second of settling. The paused runs all finished at 9.04 s. After four seeks the shared GPU counter fell from 143.4 to 17.9 MiB. Dedicated usage went from 396.0 to 390.3 MiB. The worker may still reach a similar peak while decoding toward a target. The main saving is how little sticks around afterward.

Six more paired 4K60 resumes, this time with six seconds of observation, produced 376.5 → 182.8 MiB of end-of-run total memory, 14.82% → 15.06% single-core CPU and 17.86 → 18.03 ms p95. The first source medians were 638.5 → 701.2 ms. Both builds had two clusters of starts around 0.5 s and 0.7 s. Five of the six paired launches were slightly faster on the new version and one was 182 ms slower. We cannot claim a faster start. The 30th source frame arrived in 1,182 → 1,216 ms at the median.

On this machine the performance monitor sampled about 32 MiB for the host and 73 MiB for the worker on a separate 720p30 color-bar probe. The two GPU fields showed 218.1 MiB dedicated and 13.8 MiB shared. The monitor was closed for the player executable comparisons.

### Recovery after manual seeks

Three paired launches per clip compared the official 4.0.0 player against the updated one. The 60 fps clips ran a forward seek at 2.75 seconds and a backward seek at 7.75 seconds, then ran until 12 seconds. The 25 fps clip added forward and backward seeks at 12.25 and 15.75 seconds and ended at 24 seconds. Time here starts when the window responds. Each test used 250 ms sampling and a primed Windows GPU counter provider. Memory is the end-of-run median as above. GPU readings are the last observation, summed across the player processes.

| Input | Worker, MiB | Player total, MiB | Worker peak, MiB | Shared GPU, MiB | Dedicated GPU, MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1080p60 | 187.9 → 94.7 | 215.1 → 122.1 | 188.0 → 161.3 | 85.8 → 19.0 | 275.9 → 272.7 |
| 1440p25 | 235.5 → 107.1 | 262.6 → 134.1 | 235.6 → 230.5 | 144.2 → 18.8 | 396.0 → 390.4 |
| 2160p60 | 446.3 → 154.7 | 473.7 → 182.6 | 446.4 → 346.9 | 229.8 → 37.1 | 676.8 → 664.4 |

During the two 2160p60 jumps, p95 was 18.00 → 18.05 ms and p99 was 28.26 → 30.79 ms across the whole exercise. The median number of gaps over 50 ms was four on each build. The interval spanning a manual seek can exceed a second while the decoder advances to a target. The 1440p25 result illustrates why a memory measurement during a seek will differ from one taken after playback settles.

For the 4.0.0 comparison the source interval spanning the 4K forward action was 1,088.6 → 1,080.6 ms at the median. The backward action took 705.0 → 726.1 ms by the same measure. In all six jumps on the updated build, the worker dropped at least 40 MiB below its post-action peak within 1.07–1.33 s after the interval spanning the jump. The longest interval ending between 260 and 1,950 ms after recovery was 18.7 → 22.8 ms. This window covers the driver's scheduled cleanup and keeps the initial seek delay separate.

A second comparison used only the earlier and updated 4.1.0 packages to separate driver reclamation from the older demuxer changes. Each input had three paired launches and two manual seeks. Tests pre-initialized the Windows GPU counter provider before starting the player. A cold-provider run delayed the first sample on one earlier test, which was discarded and repeated.

| Input | Worker, MiB | Player total, MiB | Worker peak, MiB | P95, ms |
| --- | ---: | ---: | ---: | ---: |
| AVC 1080p60 | 162.5 → 94.8 | 189.7 → 122.1 | 162.5 → 161.4 | 18.02 → 18.01 |
| AVC 2160p60 | 349.0 → 154.9 | 376.7 → 182.6 | 349.4 → 347.0 | 18.03 → 18.11 |
| AV1 10-bit 1080p30 | 133.3 → 81.4 | 160.9 → 108.5 | 133.4 → 127.4 | 35.20 → 35.04 |
| HEVC Main 10 2160p30 | 335.3 → 190.2 | 362.8 → 217.1 | 337.2 → 299.5 | 35.42 → 35.27 |

Both 10-bit inputs ran through the standard SDR 10-bit path. Neither clip carries HDR metadata.

Repeating the two-seek AVC exercise without system GPU counters for four more rounds gave 1,088.8 → 1,093.3 ms forward and 697.6 → 714.4 ms backward at 4K60. The longest interval in the 260–1,950 ms recovery window went from 18.7 to 19.7 ms. For the first forward seek in the counter-enabled group, both versions varied from roughly 1.1 to 1.3 seconds. The medians there were 1,101.1 → 1,292.4 ms. The delayed cleanup does not shorten a long decode to a target.

### Resizing and repeating

A separate 240-second 1440p25 test on each 4.1.0 build changed the window width to 1,170, 820, 1,990, 1,440, 2,112 and 1,170 pixels during the first 25 seconds. The probe sampled the worker separately from the host. Process and GPU measurements below overlap and must be read independently.

| Time from sampling start | Private worker, MiB | Shared GPU, MiB | Dedicated GPU, MiB | Local GPU residency, MiB |
| --- | ---: | ---: | ---: | ---: |
| 27.5 s | 126.0 → 107.8 | 31.6 → 15.0 | 404.7 → 301.8 | 404.7 → 301.8 |
| 120 s | 128.5 → 117.7 | 31.6 → 20.4 | 404.7 → 301.8 | 263.7 → 301.8 |
| 235 s | 129.0 → 117.9 | 31.0 → 20.0 | 404.7 → 301.8 | 263.5 → 258.0 |

The dedicated allocation counter fell by 103 MiB. The local residency counter fell later on both runs and differed by only 5.4 MiB at the final observation. The full-test median worker private working set changed from 128.5 to 117.7 MiB. Both runs passed 240 seconds of media time.

The shorter automated resize test used six changes between 2.0 and 4.5 seconds after window response. With GPU sampling enabled, the median final dedicated GPU counter for the player and its workers fell from 506.5 to 403.5 MiB in each of two sets of three rounds. Without GPU sampling, five rounds gave 146.4 → 129.8 MiB of total private working set at the end and 41.81 → 41.65 ms p95 source timing.

One updated launch in the initial counter test had a 752.6 ms gap starting 161 ms after the first frame. Another updated launch in the second set had a 171.9 ms gap at 163 ms. Both started before the first resize, the first in-run GPU sample and the 900 ms decoder settling interval. In ten launches without GPU sampling the longest interval was 81.9 ms. These observations do not establish the cause of the two startup stalls.

One 90-second run of a repeating 16-second 4K60 clip on each 4.1.0 build crossed five loop boundaries. The host and workers went from 209.4 to 184.3 MiB at the median. For seconds three through ten after each nominal boundary, the updated worker averaged 155.0, 157.7, 156.7, 156.9 and 156.3 MiB. Each run produced 5,450 source intervals. P99 went from 18.24 to 18.39 ms. The earlier build had two intervals just over 50 ms and the updated one had none. This exercise checks short repeats. It does not establish a bound for hours of playback or other drivers.

Across the full set of 170 non-idle application launches, 2 of 85 baseline launches and 5 of 85 updated launches had an interval over 100 ms starting within 750 ms of the first frame. The baselines include both 4.0.0 and the earlier 4.1.0. Of these seven intervals, four exceeded 130 ms. All four occurred in the 60 launches with GPU counters enabled, including one 4.0.0 launch. None exceeded 130 ms in the other 110 launches. These tests exercised different clips and actions, so the observation is a pointer for further investigation.

### GPU effects

The package-profile harness ran the native providers under default isolation on the two-RTX 3080 Ti system. The tests used fresh profiles, separate playback and effects workers and the actual vendor DLLs. DXGI output counts describe the presentation path and can exceed the monitor's refresh rate. The numbers below use six-second probes after the listed transitions. The harness and its built-in test code consume memory too. The memory rows compare the two 4.1.0 harnesses only.

- On 720p30 color bars, NR at 15 fps and XeMFG 2× submitted about 15 source and 15 generated frames per second. With LSFG4 4× it was about 15 plus 45. Each passed the three color checks. Both providers kept subtitle ink out of the enhanced source and cleared the overlay after the cue. Each rapid-switch probe completed 28 changes and finished at NR 10 fps with 2× interpolation.
- With NR at 15 fps, each provider passed four paired-order 2× loop probes with two seeks to the end and three fullscreen round trips per launch. All eight returned to about 30 fps with no blocked, retry, late or skipped entries in the measured windows. The average of the last 14 two-worker samples on each XeMFG run gave total private memory of 645.4 and 657.6 MiB on the earlier build, then 596.0 and 592.6 MiB on the updated one. The corresponding LSFG4 measurements were 501.4 and 498.8 MiB versus 454.6 and 518.2 MiB.
- A 3840×2160 60 fps AVC input played at a 1920×1080 target with NR at 15 fps. After three fullscreen round trips, XeMFG 2× produced 30 fps with total memory of 779.2 → 616.2 MiB. LSFG4 4× produced 60 fps at 573.0 → 537.7 MiB. There were no retries, blocked submissions, late or skipped frames in the measured windows. This was one launch per version and provider, with a 1080p target.
- The first attempt to enable enhancements on a 4K Main 10 input timed out waiting for them to activate on the earlier build. The dedicated high-depth probe on each version confirmed why. Both reported P010 with BT.1886 and retained ordinary playback. The current effect pipeline accepts 8-bit SDR. The test does not claim enhanced 10-bit or HDR output.
- Eight more alternating LSFG4 2× loop probes sampled each worker by role. In the final 14 samples per launch, the four earlier playback workers averaged 121.4–122.0 MiB and the four updated workers 74.5–75.1 MiB. The effects process varied from 330.1 to 388.7 MiB and 330.2 to 387.5 MiB respectively. The host moved from 44.4–44.9 to 48.0–49.7 MiB with the monitor active. Thus fluctuations in the effects process can hide the decoder saving in the player total. All eight runs returned to 30 fps with no blocked submissions, retries, late or skipped frames.

#### XeMFG 6× transition

Eight launches switched a 720p30 source from NR 10 fps with 2× interpolation to NR 15 fps with 6×, with two fullscreen round trips per mode. The probes waited another 900 ms after the last fullscreen cycle. In the first full reporting window, one of four earlier and three of four updated runs recorded retries. The highest count was 2 → 16, and one updated run skipped 12 inputs outside the normal NR cap. That run still submitted 91 source and 455 generated frames in six seconds. The remaining four windows in each run recorded no retries. All eight runs returned a median DXGI rate of 90–91 fps without late submissions. A separate updated probe saw nine retries and four skipped inputs with a longest gap of 77.14 ms between source submissions.

Without fullscreen, the first four launches showed retries on both versions after switching modes. In each first reporting window, the p95 time from the first busy response to a successful prepare was 67–69 ms. The two earlier runs submitted 89 source frames each. The updated pair submitted 89 and 90. Counts of busy responses, retries and skipped inputs are distinct from the number of source or generated frames submitted. With a 15 fps cap on a 30 fps input, some unused inputs would otherwise have been skipped for pacing.

A final set of eight launches tracked source submissions with the same switch and no fullscreen transitions. Both 4.1.0 builds submitted 88–89 source frames and 440–445 additional frames per six-second 6× case. The longest interval between source submissions ranged from 100.34 to 101.04 ms on the earlier build and 100.11 to 100.92 ms on the updated one. Every tracked source submission was enhanced. Each run's median DXGI rate was 89.9–91.0 fps. Both builds had transient backpressure in the first one to three reporting windows. All eight runs had zero late submissions and no blocked calls in the last two complete windows. This does not rule out visible stutter during a switch. The preceding 2× windows in all eight traces recorded no blocked, retry, skipped or late entries.

### Isolation and recording checks

- Windows access tests exercised playback, previews, exports and effects under AppContainer and in the full-access control group. Hardware decoding, shared textures, resize, seek and subtitle readback were tested with a restricted worker.
- Three 1280×720 H.264 NVENC recordings with silent AAC used NR capped at 15 fps. Two LSFG4 2× runs each wrote 119 frames including 60 generated frames in 3.934 s. The LSFG4 4× run wrote 233 including 175 generated frames in 3.868 s. The audio and video track durations matched in all three recordings. The last run stopped during an in-flight read and finalized normally.
- Two XeMFG proxy-output attempts correctly rejected recording. This checks the unsupported-output guard. The LSFG4 recording results do not apply to the proxy.

## First 4.1.0 package

The baseline is a copy of the installed 4.0.0 x64 player. The candidate was extracted from the 4.1.0 full NSIS package. Both used the same pinned libmpv DLL. The candidate executable matched the lightweight updater and the release build. The bundled Zstd unpacker reproduced the pinned DLL. No installation or live upgrade was performed.

| Artifact | 4.0.0 | 4.1.0 |
| --- | ---: | ---: |
| Player executable | 33,033,728 bytes | 33,099,776 bytes |
| Full package, local build | 53,511,061 bytes | 53,516,639 bytes |
| Lightweight update, local build | 9,297,419 bytes | 9,302,990 bytes |

### Method

Core i9-13900K, 32 logical processors, two GeForce RTX 3080 Ti cards, driver 32.0.16.2147, Windows build 26300, Rust 1.101.0. Four rounds alternated starting version and used fresh profiles. [windows-compare.ps1](windows-compare.ps1) measured idle startup and two 16-second H.264 60 fps test patterns with silent AAC and effects disabled. The monitor and extra stage tracing stayed off. Each launch settled for two seconds after the window responded and sampled for five seconds at 250 ms intervals. See the [reproduction commands](README.md#comparing-two-windows-packages) and pass `-Rounds 4 -SettleSeconds 2 -SampleSeconds 5`.

Each number is the median of four run results. CPU uses one full logical core as 100%. Private resident memory includes the host and direct media workers and excludes VRAM. Frame timings start at program entry and use source Present returns, so the first-frame number excludes OS process setup and does not measure scanout. Percentiles include startup. Input dimensions can differ from the fitted window.

### Playback

| Input | Version | Responsive window | First source frame | Interval p95 | Interval p99 | CPU, one core | Private memory |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Idle | 4.0.0 | 358.5 ms | — | — | — | 0.31% | 19.97 MiB |
| Idle | 4.1.0 | 341.0 ms | — | — | — | 0.00% | 19.93 MiB |
| 1080p60 | 4.0.0 | 668.5 ms | 607.7 ms | 18.11 ms | 19.01 ms | 11.38% | 134.45 MiB |
| 1080p60 | 4.1.0 | 670.0 ms | 611.2 ms | 17.90 ms | 18.57 ms | 11.05% | 121.67 MiB |
| 2160p60 | 4.0.0 | 675.5 ms | 616.1 ms | 18.00 ms | 18.93 ms | 12.44% | 259.69 MiB |
| 2160p60 | 4.1.0 | 673.0 ms | 613.0 ms | 17.92 ms | 18.73 ms | 15.39% | 202.68 MiB |

Median resident memory fell by 12.77 MiB at 1080p60 and 57.01 MiB at 2160p60. The 2160p host hovered around 24 MiB while the worker fell from 235.23 to 178.26 MiB. None of the 16 playback runs recorded a source interval over 50 ms. The first source frame moved by less than 4 ms in either direction. CPU varied more between launches. The 2160p result corresponds to a rise from 0.389% to 0.481% of the whole machine in these five-second samples.

#### Longer 2160p60 check

A separate eight-launch test alternated the two versions in the order A B B A B A A B, with A as 4.0.0. Each run used the same input, two seconds to settle and eleven seconds of CPU and memory measurements. The frame trace covers the full run. No source interval exceeded 50 ms.

| Version | CPU range, one core | Median, one core | Median, whole PC | Private memory | First source frame | Interval p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 4.0.0 | 12.48–15.87% | 14.47% | 0.453% | 292.69 MiB | 621.0 ms | 18.74 ms |
| 4.1.0 | 10.92–13.18% | 12.40% | 0.388% | 206.46 MiB | 613.8 ms | 18.66 ms |

The CPU ranges overlap and the direction changed between the five- and eleven-second measurements. These samples do not establish a consistent CPU change. Memory fell in both tests. The longer run saved 86.23 MiB (29.5%) at the median and includes more time for previously played data to accumulate.

A separate opt-in stage trace of the 2160p60 input used a 1920×1080 target. It recorded 59.73 source submissions per second over 7.07 seconds. The median of the per-window p95 submission times from update through Present was 0.536 ms, including 0.462 ms for draw and 0.095 ms for shared texture wait within draw. These elapsed times include IPC and exclude most of the asynchronous decoder and GPU execution.

### Isolated probes

These release-mode probes benchmark specific steps. Each in-process comparison changes one implementation at a time. The numbers do not predict an equal percentage improvement in total player performance.

| Step | Reference | Candidate |
| --- | ---: | ---: |
| Demuxer cache at 8 s, 2160p60 | 127.76 MiB | 16.16 MiB |
| Caption clock and active track, median of three 1,000-tick batches | 44.37 µs | 17.02 µs |
| Search 50,000 ASCII names, `fb` | 20.42 ms | 5.07 ms |
| Search 50,000 mixed names, `zm` | 30.73 ms | 16.69 ms |
| Check 20 non-favorites against 500 saved paths | 12.80 ms | 0.015 ms warm |
| Receive 1080p RGBA frame over a pipe, median | 1.756 ms | 0.953 ms |
| Receive 2160p RGBA frame over a pipe, median | 9.426 ms | 6.188 ms |
| Composite a cached caption layer at 1080p, median | 0.352 ms | 0.074 ms |
| Composite a cached caption layer at 2160p, median | 1.714 ms | 0.298 ms |

- The demuxer held the same 15,297,824 forward bytes and 1.003 seconds of read-ahead at the 8 s sample. Restricting borrowed history means a long backwards seek can read the file again. Cache accounting and process working set have different sampling times and definitions.
- The 500-entry favorite index took 0.411 ms on the first lookup. The search probe measures matching only. Filesystem traversal and painting are separate costs.
- On an isolated synthetic cover, pixels reached the receiver at a median 5.70 ms. Decoder teardown and cache completion took the total to 11.36 ms. With three silent H.264 inputs, parallel extraction took 539 ms. Loading all three from the session cache took 0.26 ms and the warm disk cache took 0.88 ms. The 4K hover probe still needed 328 ms for its first frame before UI delays. Four idle preview workers fell to one at 1.5 s and zero at 5.5 s.
- The pipe probe excludes GPU readback, encoding and file output. The caption comparison uses a fixed sparse overlay and native-size YUV420P recording. Resizing and screenshots retain opaque compositing.
- Hardware decoding via D3D11VA, pause/seek, render target changes, WASAPI, subtitle readback, MP4/MKV clip export, pause/resume/cancel and the H.264, HEVC, AV1, GIF and WebP export probes passed.

### Enhanced playback and recording

The [effects probe](README.md#windows-effects) used the package compiler profile, the installed GPU runtimes in disposable profiles, and silent 1280×720 30 fps video. Each steady phase lasted six seconds. The table uses five complete timing windows per case and excludes effect initialization and transitions. The final column is the median of the windows' p95 host times through submission. Generated rates come from the provider. DXGI counters do not guarantee that every frame reached the display.

| Mode | Source/s | Generated/s | DXGI/s | Host p95 |
| --- | ---: | ---: | ---: | ---: |
| NR limited to 15 fps | 15 | 0 | 15.00 | 1.32 ms |
| XeMFG 2× | 30 | 30 | 60.00 | 0.88 ms |
| NR 15 + XeMFG 2× | 15 | 15 | 29.99 | 1.17 ms |
| LSFG4 4× | 30 | 90 | 119.99 | 0.65 ms |
| NR 15 + LSFG4 4× | 15 | 45 | 59.99 | 1.09 ms |

The NR queue's median window p95 was 4.15 ms with XeMFG 2× and 4.27 ms with LSFG4 4×. No late, blocked or retry events appeared in the measured windows. The NR cap deliberately limits source frames. These short probes cover the candidate only.

- LSFG4 4× completed five fullscreen round trips with NR and five without it. After two seeks across the end of a looping clip and four fullscreen round trips, NR 15 + XeMFG 2× submitted 90 source frames and reported 90 additional frames in six seconds.
- With NR 15 + LSFG4 2×, the capture probe produced screenshots and an NVENC H.264 recording with 119 frames, including 60 generated frames. A separate ffprobe check found 1280×720 video and AAC audio, both 3.934 seconds.
- The first LSFG4 rapid-switch trial used a 38-second input. The last seek targets 39 seconds, so the test hit EOF before its final assertions. The same probe with a 114-second seekable clip passed for both LSFG4 and XeMFG without changing any assertions. Each ran 28 changes including seeks, NR style changes and multiplier changes. Both finished at NR 10 + 2× and advanced by 60 source and 60 additional frames over the last six seconds.
- In two independent visible-output checks, NR 15 + LSFG4 4× and NR 15 + XeMFG 2× each completed three additional fullscreen round trips. The test window displayed the expected synthetic color bars at all three samples for each provider. This checks for a black or disconnected surface after transitions. It cannot detect a single missed frame during the transition.

### Build identity

- Baseline player SHA-256 `9b1c942aff7435dc25203390b5094f0aa205413fa3515d6b48d80b7d145153b0`
- Candidate player SHA-256 `c7172e671e5aec718f7b3f8aa36130246b961877fe42428eeb3fdeb94ea3a347`
- libmpv SHA-256 `94fb87247732c59915cd59808bc582e843a71c22214b7b6c1e5563aa8149cef4`
- Full test installer SHA-256 `b33e2f86c1ba3a7d17fa87bb29fdc63a072959d9ce1041e73f2a44e81d007187`
