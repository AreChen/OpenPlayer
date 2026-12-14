# Windows x64 local comparison for 2.2.0

Tested 2026-12-14 with two NVIDIA GeForce RTX 3080 Ti adapters (PCI 01:00.0 and 07:00.0), libmpv 0.42.0 and isolated profiles. These are observations on one desktop. Do not use the numbers as release thresholds.

## Ordinary playback

The [Windows probe](windows.ps1) ran each local release binary three times per workload. The 2.1.1 binary was a local build. Wait 3 seconds, sample for 4 seconds, then take the median across launches. Memory is the median private working set. CPU is normalized by logical processor count. Window response excludes the time to decode the first frame.

| Workload | Version | Private MiB | CPU | Responsive window |
| --- | --- | ---: | ---: | ---: |
| Idle | 2.1.1 | 21.062 | 0.073% | 423 ms |
| Idle | 2.2.0 | 19.059 | 0.012% | 295 ms |
| 1080p30 | 2.1.1 | 118.867 | 0.268% | 399 ms |
| 1080p30 | 2.2.0 | 122.492 | 0.182% | 420 ms |

The first idle launch took 731 ms on 2.1.1 and 1086 ms on 2.2.0. Three launches are insufficient to claim a general startup improvement. Playback used 3.625 MiB more private working set in this sample.

## GPU effects

The [effects probe](windows-effects.ps1) used a 1280×720, 30 fps synthetic clip at a 1280×720 viewport. Each cell shows **input frames + additional generated frames** over approximately six seconds. These counters measure provider output. Scanout depends on the monitor and presentation path. GPU 0 handles generation in both configurations. Cross-adapter runs put NR on GPU 1.

| NR cap and XeMFG | 2.1.1 cross | 2.2.0 cross | 2.2.0 same |
| --- | ---: | ---: | ---: |
| 15 fps × 2 | 90 + 90 | 90 + 90 | 90 + 90 |
| 15 fps × 4 | 89 + 267 | 90 + 270 | 90 + 270 |
| 10 fps × 2 | 60 + 60 | 60 + 60 | 60 + 60 |
| 15 fps × 6 | 81 + 405 | 78 + 390 | 89 + 445 |

The sixfold cross-adapter run missed its 90 fps generation target. The sample averaged about 78 fps of output before presentation. The single-adapter run came closer. These figures do not establish an across-the-board speedup.

The rapid case switches rates and multipliers 28 times, changes styles and seeks four times. In the last 1.1-second reporting window, NR processed 10 fps and the provider generated 10 additional fps. DXGI reported 20 fps. GPU NR time was 38.7 ms. The counters showed no late or skipped work in that reporting window. Disabling the monitor avoids timestamp sampling. Missing DXGI samples appear as a dash.

Separate probes exercised two playback loops, an independent pass-through DLL, loopback IPTV, clip export and HEVC P010 inputs with SDR and PQ transfers. P010 stayed in ordinary playback. The enhanced texture contract is RGBA8. This exercise did not validate HDR output fidelity, 4K throughput or other GPU vendors.
