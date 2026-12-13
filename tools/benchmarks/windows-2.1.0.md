# Windows comparison for OpenPlayer 2.1.0

The [benchmark](README.md) compared the published 2.0.5 executable with a local release build of `af5eb4a` on the [baseline machine](windows-2.0.5.md). Both ran under the same filename beside the same libmpv DLL. Each launch used a fresh profile. The candidate executable SHA-256 was `32110F082DCB437960107E941C676003E4D606867A974B50FB018D910AF65149`.

Each row summarizes four launches with a 3 s settling period and 4 s sampling period. Resident memory is the median of per-launch medians at 250 ms intervals. The initial baseline used one end-of-run reading. Compare the two builds within this table.

| Scenario | Version | Private working set | Process CPU | Responsive window |
| --- | --- | ---: | ---: | ---: |
| Idle | 2.0.5 | 18.67 MiB | 0.000% | 394 ms |
| Idle | 2.1.0 | 18.78 MiB | 0.000% | 380 ms |
| Silent H.264 1080p30 | 2.0.5 | 120.47 MiB | 0.207% | 386 ms |
| Silent H.264 1080p30 | 2.1.0 | 121.24 MiB | 0.183% | 381 ms |

All media runs wrote progress. Windows CPU accounting and short intervals limit precision. The startup metric ends at a responsive window. No first-frame measurement or performance threshold is implied. GPU memory and shared pages are excluded.

## Folder listings

Three cold scans of the 10,000-file fixture took 29.0751, 29.2378 and 30.8992 ms. Reopening the same directory in separate processes took 9.0658, 9.8878 and 9.7573 ms. Updating the test directory timestamp invalidated each previous listing. OS caches remained enabled. This covers enumeration and sorting only.

## Combined effects

The same 30 fps synthetic source ran at a physical 1280 × 720 viewport on a 60 Hz display. The following counters cover six seconds per mode. They count frames queued by the renderer. Display refresh, composition and GPU scheduling affect how many distinct frames the viewer can see.

| NR limit | XeMFG | Base frames | Additional frames |
| ---: | ---: | ---: | ---: |
| 15 | 2× | 90 | 90 |
| 15 | 4× | 90 | 270 |
| 30 | 2× | 179 | 179 |
| 10 | 2× | 60 | 60 |
| 15 | 6× | 87 | 435 |

With NR on GPU 1 and generation on GPU 0, a separate run changed modes 28 times with seeks. The final six seconds at 10 fps and 2× queued 60 base and 60 additional frames. Earlier 3840 × 2160 viewport tests on the same machine showed a load limit at 15 fps and 6×, with 63 base and 305 additional frames over six seconds. The screen itself was smaller than that viewport. These measurements do not demonstrate sustained 4K90 presentation.

## Launch samples in run order

~~~csv
version,scenario,responsiveWindowMs,medianPrivateWorkingSetMiB,cpuPercent,playbackSeconds
2.0.5,idle,675,18.219,0,
2.1.0,idle,823,18.754,0,
2.1.0,idle,380,18.523,0,
2.0.5,idle,368,18.699,0,
2.1.0,idle,379,18.832,0,
2.0.5,idle,392,18.719,0,
2.0.5,idle,395,18.648,0,
2.1.0,idle,370,18.801,0,
2.0.5,1080p30,385,120.27,0.122,6.833333333333333
2.1.0,1080p30,374,122.16,0.267,6.833333333333333
2.1.0,1080p30,529,121.148,0.17,6.833333333333333
2.0.5,1080p30,363,121.039,0.305,6.766666666666667
2.1.0,1080p30,363,121.336,0.097,6.833333333333333
2.0.5,1080p30,387,108.934,0.268,6.666666666666667
2.0.5,1080p30,393,120.672,0.146,6.733333333333333
2.1.0,1080p30,388,120.93,0.195,6.766666666666667
~~~
