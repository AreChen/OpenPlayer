# Apple Silicon playback baseline for 4.0.0

The macOS developer measured the official ARM64 package at `7070b32` on a Mac Studio with an M3 Ultra (32 CPU and 80 GPU cores), 512 GiB RAM and macOS 27.3.1. The connected display ran at 1920×1080, 1× and 60 Hz. These measurements identify candidates for a later macOS optimization pass. They do not measure the Windows candidate.

## Package and launch

The verified DMG occupied 49.91 MiB. The installed app occupied 113.69 MiB, including 47.51 MiB for the main executable and 63.36 MiB for 50 libraries. Stripping a temporary copy saved 10.2 MiB on disk. A zlib estimate suggested a much smaller download saving of about 1.55 MiB. Repacking, symbolication, dependency loading and signature verification would be needed to confirm a distribution change.

The first observed launch took 896 ms to show the window and 1,131 ms to show video. OS caches were uncontrolled. Across six warm runs the median idle window took 270 ms, the window with a 1080p30 clip took 320 ms and the first visible picture took 643 ms. Idle CPU measured 0.09% of a core and footprint was about 52 MiB with no worker.

## Decoding and presentation

The tests used 42-second numbered H.264 clips with silent AAC, separate profiles, default media isolation, mpv 0.42.0_1 and VideoToolbox-copy. CPU is percent of one core. Memory is the macOS process footprint in MiB, a different metric from Windows private working set. Visible changes came from independent display samples. Drop counts came from separate playback runs without continuous screen capture.

| Output | Input | CPU host / worker | Footprint host / worker | Visible changes/s | mpv drops |
| --- | --- | ---: | ---: | ---: | ---: |
| 1280×720 | 1080p30 | 6 / 37 | 519 / 73 | — | 0 |
| 1280×720 | 4K30 | 4 / 54 | 520 / 185 | — | 0 |
| 1280×720 | 4K60 | 8 / 98 | 521 / 213 | 58.25 | 0 |
| Full screen | 1080p60 | 14 / 80 | 564 / 102 | 59.24 | 0 |
| Full screen | 4K30 | — | — | ~30 | 0 |
| Full screen | 4K60 | 9.5 / 106 | 555 / 246 | 37.99, 38.63 | 254, 264 |

At 4K60 full screen, the median and p95 visible intervals were about 32.6 and 35.5 ms. Sampling the worker found 1,898 of 2,015 samples on the mpv software rendering path, with many in libswscale. This makes output scaling and conversion the first suspects. The decoder was hardware assisted in both window sizes. A separate release-mode 4K preview probe measured 45–64 ms for keyframes, 356–434 ms for exact frames and 629–745 ms for covers.

## Experiments after Windows validation

1. Keep the decoder and isolation constant. Vary output size and software scaling quality independently. Check fine detail, range and color against reference frames while measuring visible cadence, worker CPU and drops.
2. Time rendering, transfer and texture upload separately. Measure buffer and texture reuse, including resize, pause, seek and fullscreen transitions.
3. If copies still dominate, prototype IOSurface and Metal transfer on a separate test path. Review pixel formats, cross-process ownership, resource limits and sandbox permissions first.

The current evidence covers short tests on one 1× display. Retina output, sustained playback, physical cold start, multiple plugins, actual pointer interactions and whole-system energy remain unmeasured. The raw samples are held on the Mac.
