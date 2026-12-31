# Windows 4.2.0 playback and queue checks

## Same-machine comparison

We compared the 4.1.0 release with the local 4.2.0 installer build on Windows x64, Core i9-13900K (32 logical CPUs), two GeForce RTX 3080 Ti cards and Intel UHD Graphics 770. Both players used the same libmpv DLL (SHA-256 `94fb87247732c59915cd59808bc582e843a71c22214b7b6c1e5563aa8149cef4`), default hardware selection and fresh profiles. The input files were locally generated, silent 18-second H.264 Main 8-bit 60 fps MP4s with AAC audio. No downloaded clips or user files were used.

[windows-compare.ps1](windows-compare.ps1) alternated build order over three rounds with two seconds to settle and five seconds to sample. Values are medians. Private working set includes the player and its direct workers. CPU uses 100% per logical core. First frame measures time from entering main to the first source frame's Present return. Frame intervals are measured between Present returns, including startup. They do not measure monitor refresh or decoder drops.

| Scenario | Version | Responsive window (ms) | First frame (ms) | Private working set (MiB) | CPU % of one core (range) | Frame interval p95 (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Idle | 4.1.0 | 374 | — | 19.70 | 0.00 (0.00–0.31) | — |
| Idle | 4.2.0 | 354 | — | 19.78 | 0.00 (0.00–0.00) | — |
| 1080p60 | 4.1.0 | 696 | 624.83 | 119.19 | 8.71 (8.42–10.25) | 18.08 |
| 1080p60 | 4.2.0 | 707 | 637.00 | 119.37 | 11.81 (9.65–11.82) | 17.88 |
| 4K60 | 4.1.0 | 747 | 651.90 | 183.76 | 12.75 (8.40–13.09) | 18.19 |
| 4K60 | 4.2.0 | 721 | 651.11 | 183.15 | 9.66 (6.53–12.46) | 17.84 |

Memory medians changed by less than 1 MiB. CPU medians moved in opposite directions depending on resolution. The short samples and overlapping ranges limit conclusions about sustained load. The window and source timers start at different points, so their values cannot be subtracted.

In the third 4.2.0 1080p60 run one interval lasted 106.95 ms starting 0.85 s after entering main. No other interval in the initial runs exceeded 50 ms. After the first two seconds, all twelve video runs had a maximum interval below 20 ms.

### Longer 1080p60 check

We ran [windows.ps1](windows.ps1) three more times per version on the same clip with frame timing enabled, two seconds to settle and twelve seconds to sample. We reversed the starting order from the first comparison, alternating each round.

| Version | First frame median | Interval p95 | CPU % of one core (range) | CPU % of machine | Private working set |
| --- | ---: | ---: | ---: | ---: | ---: |
| 4.1.0 | 649.05 ms | 17.74 ms | 8.45 (7.54–10.92) | 0.264% | 120.64 MiB |
| 4.2.0 | 662.38 ms | 17.77 ms | 12.60 (11.32–14.44) | 0.394% | 120.07 MiB |

CPU rose by 0.13 percentage points of total capacity in this check. The host accounted for more of the difference than the worker. The cause remains unconfirmed. The 4.2.0 launch hitch did not recur in these runs. The last 4.1.0 launch took 1,877.65 ms to first frame and had one 84.01 ms interval immediately afterwards. Both versions stayed below 23 ms per interval after two seconds in these runs. These short measurements cannot establish long-term reliability.

## Windows package sizes

| x64 artifact | 4.1.0 | 4.2.0 |
| --- | ---: | ---: |
| Player executable | 33,133,056 bytes | 33,534,976 bytes |
| Full installer | 53,539,370 bytes | 53,624,489 bytes |
| Update for unchanged libmpv | 9,325,722 bytes | 9,410,817 bytes |

The full installer grew by 83.1 KiB. Package measurements are from local NSIS artifacts.

## Playlist operations

We timed the release-build file path sorter using 10,000 shuffled local names and 21 alternating runs. Each run sorted a fresh copy in memory. The stems were `MovieNNNNN` or `東京 한글 Série 第NNNNN集`, with `NNNNN = (index × 7919) mod 10000` padded to five digits. All used the same directory and MP4 extension. The baseline used the sorter from tag `v4.1.0`.

| Median time, 10,000 items | 4.1.0 | 4.2.0 |
| --- | ---: | ---: |
| ASCII filenames | 4.003 ms | 3.954 ms |
| Mixed scripts | 5.650 ms | 9.814 ms |

The new sorter normalizes Unicode, folds case and accounts for additional numeral systems. The mixed fixture costs an extra 4.16 ms per 10,000 names. This covers path sorting only. Directory scans, opening files, fetching media metadata and drawing the UI were excluded.

In a separate 4.2.0 measurement we selected the first item, enabled shuffle on an existing queue, then advanced through one round with an assertion against repeats. Initializing shuffle took 10 µs and walking all 10,000 items took 48–51 µs across the two fixtures. These numbers cover the queue data structure only and exclude file playback, persistence and control requests.

## GPU coverage

- The DXGI adapter picker returned exactly three physical addresses on this machine. A fourth NVIDIA entry reported all-ones fields even though its PCI query succeeded. The picker now ignores invalid addresses and persists a vendor/device and bus address key. Missing devices revert to automatic selection.
- Each card passed the app's isolated H.264 and HEVC Main 10 D3D11 tests at 640, 320 and 960 pixel output widths, including paused resizing, seeking, screenshot and recording. libmpv reported `d3d11va`. Reproduce on compatible cards with `cargo test --locked -p openplayer-desktop --lib isolated_dxgi_ -- --ignored --nocapture --test-threads=1`. The opt-in Vulkan Video H.264 test on automatic device selection reported `vulkan-copy`. That path copies decoded frames back before D3D11 presentation. Its decoder is selected independently by libmpv and the driver.
- [windows-vulkan.ps1](windows-vulkan.ps1) separately exercised FFmpeg Vulkan Video decoding and `scale_vulkan` on the three adapters. All processed 60 frames each of 1080p60 H.264 and HEVC Main 8-bit. Both NVIDIA cards processed HEVC Main 10. These probes do not establish Vulkan presentation in the player.
- A separate debug compatibility run using [windows-effects.ps1](windows-effects.ps1), 1280×720, NR at 15 fps and 2× XeMFG, counted 90 source and 90 additional frames over six seconds. Both providers stayed active.
- The [Linux test notes](../../docs/architecture/linux-vulkan.md) describe AMD, Intel and NVIDIA rendering paths and the limits of WSL testing. No Windows measurements are extrapolated to Linux.

### Intel UHD 770 and Vulkan Video

On Windows driver 32.0.101.7088, HEVC Main 10 (4:2:0) failed during Vulkan decoder initialization even with scaling removed. A separate P010 upload and Vulkan scale passed. D3D11VA decoded all 60 frames of the same fixture and the P010 output matched software decoding frame by frame.

For the same profile, `vkGetPhysicalDeviceVideoCapabilitiesKHR` returned success but [the Vulkan video format query](https://docs.vulkan.org/refpages/latest/refpages/source/vkGetPhysicalDeviceVideoFormatPropertiesKHR.html) returned zero formats for the decode destination, reference pictures and both usages combined. HEVC Main 8-bit returned NV12 on Intel. Both RTX cards exposed P010 for Main 10. A profile check alone cannot establish support. On the Intel Vulkan path, a separate 8-bit stream made from four consecutive sequences also stalled at a sequence boundary.

### Decoder selection checks

Windows uses the same [decoder order](../../crates/openplayer-backend-mpv/src/decode.rs) across vendors. With Vulkan Video enabled, [libmpv](https://github.com/mpv-player/mpv/blob/v0.42.0/video/decode/vd_lavc.c#L465-L604) first tries direct D3D11VA for HEVC, then Vulkan copy, D3D11VA and automatic selection. The default remains `auto-safe`. These are preferences for the actual stream. The player runs no startup benchmark and keeps no per-model or per-driver exceptions.

With both GPU brands visible, the test harness selected each brand for D3D11 presentation. All six playback runs reached EOF. H.264 used Vulkan copy on NVIDIA in both cases. HEVC Main and Main 10 used D3D11VA on the selected card. With direct D3D11 interop disabled for a separate fallback check, both HEVC streams reached EOF via NVIDIA Vulkan copy. These checks measure selection and completion only. They do not predict frame rate or guarantee recovery from a driver hang.

We also replayed both four-sequence HEVC fixtures in the debug desktop player with the Vulkan option enabled and Intel selected for presentation. The 8-bit and 10-bit runs recorded 237 and 238 presents over about four seconds each. Both windows remained responsive across the sequence boundaries and closed normally.
