# Playback measurements

[4.4.0 measurement plan](4.4.0-plan.md) covers playback monitor overhead, frame delivery on Apple silicon, Linux and Windows checks, and the 4.3.0 catalog baseline.

[4.3.0 compared with 4.2.0](4.3.0.md) covers playback on all three platforms, Windows effects, the setup wizard and desktop thumbnail checks.

[Vulkan rendering on Windows and Linux](vulkan-renderer.md) compares adapter selection, memory use and frame processing, including neural rendering and frame generation.

[Windows 4.1.0](windows-4.1.0.md) · [Linux 4.1.0](linux-4.1.0.md) · [Linux Vulkan and DMA-BUF](linux-vulkan-4.1.0.md) · [Apple Silicon 4.1.0](macos-4.1.0.md) · [Apple Silicon 4.0.0 investigation](macos-4.0.0.md)

## Comparing two Windows packages

Stage each unpacked player alongside its own pinned `libmpv-2.dll`. Use a local silent fixture long enough for startup, settling and sampling. The comparison refuses different libmpv hashes and checks for a media worker, source frames and saved progress. Run from PowerShell 7 in the checkout root.

~~~powershell
cargo build --locked -p openplayer-desktop --example package-profile
$clips = foreach ($size in '1920x1080','3840x2160') {
    $path = "target/pattern-$size.mp4"
    ffmpeg -n -v error -f lavfi -i "testsrc2=size=${size}:rate=60" -f lavfi -i 'anullsrc=r=48000:cl=stereo' -t 16 -c:v libx264 -preset ultrafast -crf 22 -c:a aac $path
    if ($LASTEXITCODE) { throw 'Failed to generate a silent fixture' }
    $path
}
./tools/benchmarks/windows-compare.ps1 -Baseline $oldExe -Candidate $newExe -Media $clips -Rounds 3
./tools/benchmarks/windows.ps1 -Player $newExe -Media $clips[0] -Runs 1 -FrameTimings -RenderTimings
~~~

The comparison alternates launch order by round. It includes idle launches and writes `trials.csv`, `medians.csv` and `medians.json` alongside the raw per-run data. A core at full utilization is 100% in the three core columns. `cpuPercent` uses the whole machine. The total and component private working sets have independent medians. Long gaps count intervals above 50 ms between source Presents, including startup. They are not decoded drop counts.

### Decoder memory and playback exercises

Both scripts accept `-Exercise`. Each test uses a new temporary profile and targets only the window it started. For the examples below generate a 90-second clip like the ones above and assign its path to `$longClip`. Use a shorter clip for the loop test.

~~~powershell
$ab = @{Baseline = $oldExe; Candidate = $newExe; Media = $longClip; Rounds = 3; SettleSeconds = 1}
./tools/benchmarks/windows-compare.ps1 @ab -Exercise seek -SampleSeconds 23 -GpuMemory
./tools/benchmarks/windows-compare.ps1 @ab -Exercise paused-seek -SampleSeconds 13
./tools/benchmarks/windows-compare.ps1 @ab -Exercise resume -SampleSeconds 8
./tools/benchmarks/windows-compare.ps1 @ab -Exercise resize -SampleSeconds 35 -GpuMemory
./tools/benchmarks/windows.ps1 -Player $newExe -Media $clips[1] -Runs 1 -Exercise loop -SampleSeconds 90 -FrameTimings
~~~

- `plain` starts from the beginning. `resume` seeds a history entry. `seek` alternates right and left at 1.75, 6.75, 11.25 and 14.75 seconds after settling, up to the end of sampling. `paused-seek` pauses at 3 seconds and steps forward at 5.25 seconds. Its long frame gap includes the intentional pause.
- `resize` applies six window sizes over 2.5 seconds. `loop` sets repeat-one and checks that source frames continue past the first playthrough when frame timings are enabled. Sample at least two seconds beyond the clip duration. For long runs the frame probe stores only the first 32,769 timestamps. Memory sampling continues for the entire run.
- `memory.csv` records private working sets on a 250 ms schedule. `sinceWindowMs` is the actual start of each sample relative to the responsive window, before dispatching the recorded action. Tail values use the median of the last five samples.
- `-GpuMemory` warms up the Windows GPU counter provider before launch and queries per-process counters once per second. Use separate runs for timing and GPU accounting. Check the recorded action times if samples arrive late. GPU peaks are sampled peaks. Shared GPU mappings may overlap private working sets. Never sum these counters with RAM. Empty fields indicate unavailable counters.

### Stage timings

Run detailed probes separately from normal playback comparisons. Use `-RenderTimings` on `windows.ps1` or `windows-effects.ps1` to collect `render-stages.jsonl` under each run's isolated APPDATA. Only complete windows of about one second are logged. Each stage stores up to 512 samples per window. The process retains up to 1,024 windows and writes them at exit. A missing sample is null. For effects, filter by `case` to exclude warmup and setup. Add `-PackageProfile` to use the Windows distribution compiler settings. Use `-FullscreenCycles 4` for four fullscreen round trips before steady playback.

- `wall_ms` measures elapsed host time including IPC. The shared texture wait is part of draw for ordinary playback and part of present for effects. Total spans update through submission. Queue wait can span multiple attempts including time yielded to the UI.
- `gpu_ms` measures retired D3D12 timestamps for transfer, NR on its own queue when combined with interpolation, and presentation. NR alone runs on the presentation queue. Samples arrive after slot reuse. They do not cover every operation inside third-party providers.
- `source`, `generated`, `submissions` and `dxgi` distinguish input, additional frames reported by a provider, host submissions and DXGI's reported rate. Delayed provider reports can cross sampling boundaries. No counter measures physical display scanout.

Use [render-report.ps1](render-report.ps1) to summarize one or more logs. Each row covers a single log, case, viewport and processing mode. Rates use the total measured seconds. Latencies are medians of the individual windows' percentiles. Keep the raw logs to inspect individual spikes. For effects runs with named steady phases add `-NamedCasesOnly` to exclude setup.

~~~powershell
./tools/benchmarks/render-report.ps1 -Path $logs | Export-Csv -LiteralPath target/render-summary.csv
~~~

To compare isolated steps, use the packaging flags on a quiet system. Set `OPENPLAYER_BENCH_MEDIA` to an absolute path to the trusted 4K synthetic clip above.

~~~powershell
$env:RUSTFLAGS = '-Ctarget-feature=+crt-static'
$env:OPENPLAYER_BENCH_MEDIA = (Resolve-Path $clips[1]).Path
cargo test --locked --release --config apps/desktop/scripts/windows-release.toml -p openplayer-desktop --lib -- measure_browser_ measure_preview_residency measure_demux_buffers measure_caption_ipc benchmark_enhanced_ --ignored --nocapture --test-threads=1
~~~

## Library queries and history submission

Run the two ignored probes from the checkout root with the pinned libmpv on PATH. Use the same build flags on both revisions, alternate their order and keep measurements local.

~~~powershell
cargo test --release --locked -p openplayer-desktop --lib measure_catalog_scaling -- --ignored --nocapture
cargo test --release --locked -p openplayer-storage measure_history_submission -- --ignored --nocapture
~~~

The catalog probe inserts 10,000, 50,000 and 100,000 synthetic records across two sources. It drops the store, reopens it and builds the home page without flushing the OS cache. It measures the first browse, a jump near the end with the same filter, and a new pinyin query. Each first call is followed by 20 repetitions. A page jump can reuse sorting, and a repeated query can reuse a hit list. Timings exclude network, Wasm, decoding and drawing.

The history probe alternates synchronous persistence and queued updates on a populated store. It discards five warm-ups and measures 50 updates per path. Compare the foreground latency separately from draining the worker and closing the database.

## Folder reopening

With the pinned libmpv on PATH, run the following command several times from the repository root. The first run creates 10,000 empty files under `target/benchmarks/folder-open/fixture` before timing begins. Use the reported `cached` flag to separate a fresh scan from reuse in a new process. The timer covers the listing and sort, excluding process startup, thumbnail decoding and UI painting.

~~~powershell
cargo test --locked --release -p openplayer-desktop --lib measure_large_directory -- --ignored --nocapture
~~~

## Playback

Compare builds on one Windows machine. Keep display settings, power mode, background load, input and the libmpv binary consistent. Results are observations only. There is no pass threshold. [4.0.0 local media isolation](windows-4.0.0.md) · [Archived 2.x measurements](https://github.com/AreChen/OpenPlayer/tree/v4.3.0/tools/benchmarks)

Run from the checkout root in PowerShell 7. Each run briefly opens a player window with fresh data under `target/benchmarks/`. The script closes only the process it started. Use a silent local test clip longer than the measurement period. The player writes its normal test history into the isolated directory, so use synthetic media.

~~~powershell
./apps/desktop/scripts/restore-windows-mpv.ps1
$env:PATH = "$(Resolve-Path vendor/native/mpv/windows-x64);$env:PATH"
cargo build --locked -p openplayer-desktop --example package-profile
New-Item -ItemType Directory -Path target/benchmarks -Force | Out-Null
$clip = 'target/benchmarks/fixture-1080p30.mp4'
ffmpeg -n -f lavfi -i 'testsrc2=size=1920x1080:rate=30' -an -t 30 -c:v libx264 -preset veryfast -crf 20 $clip

# Installed build, first idle and then playing
./tools/benchmarks/windows.ps1
./tools/benchmarks/windows.ps1 -Media $clip

# Match the Windows installer profile when testing a local development build
$env:RUSTFLAGS = '-Ctarget-feature=+crt-static'
cargo --config apps/desktop/scripts/windows-release.toml build --locked --release -p openplayer-desktop --bin openplayer-desktop
./tools/benchmarks/windows.ps1 -Player target/release/openplayer-desktop.exe
./tools/benchmarks/windows.ps1 -Player target/release/openplayer-desktop.exe -Media $clip
~~~

For a Windows development build with the source frame probe, add `-FrameTimings` to a `-Media` run. Use the same probe on both builds. The script reads `source-presents-ns.json` after normal exit. Earlier binaries without the probe leave these columns empty.

The default is three launches per invocation. Use `-Runs 1` to interleave builds. For close comparisons, stage each executable in the same test directory beside the same libmpv DLL. Record GPU selection, viewport and decoder separately. Use `-SettleSeconds` and `-SampleSeconds` to vary the default 3 s settling period and 4 s sample period.

Each directory contains `environment.json` with hardware, driver and binary identifiers, `memory.csv` with readings every 250 ms after settling, and `samples.csv` with one row per launch. Compare the median of the per-launch medians. A single late sample can coincide with memory being released. Keep the settling and observation intervals identical between builds.

| Field | Measurement |
| --- | --- |
| `responsiveWindowMs` | Elapsed time from process launch to the first observed main window that responds to Windows. Polling, process creation and cache state affect this estimate. Measure first visible frame separately. |
| `medianPrivateWorkingSetMiB` | Median of the summed private working sets of the desktop and its direct media workers, including both endpoints. Excludes shared pages and GPU memory. |
| `hostPrivateMiB`, `workerPrivateMiB`, `mediaWorkers` | Breakdown of the final sample. The time series is in `memory.csv`. Include child processes when comparing Windows 4.0 with earlier builds. |
| `privateWorkingSetMiB` | Last reading, retained to compare with older reports. |
| `cpuPercent` | Desktop and sampled worker CPU time over the interval as a percentage of total logical CPU capacity. Short-lived tasks between samples can be missed. |
| `firstSourcePresentMs` | From Rust main entry to the first successful D3D11 Present return for a new source frame. The display may refresh later. |
| `sourceIntervalP95Ms`, `sourceIntervalP99Ms`, `sourceIntervals` | Nearest-rank gaps between successful submissions and the sample count. Includes settling, excludes forced redraws and synthetic frames. |
| `playbackSeconds` | Position read from the isolated history after closing a media run. This verifies clock progress. Use the [presentation checks](../../docs/architecture/regression-checks.md) for visible motion, dropped frames and A/V sync. |

Report each scenario separately with the number of runs, range and median. Keep raw samples local. Repeat on the same host before attributing a difference to a code change.

## Windows playback and browser memory

Run the ignored native probe against a silent local clip in a dedicated folder of synthetic videos. It opens a test window with a fresh profile and enumerates adjacent files for the browser test. Leave the player unobstructed during the run.

~~~powershell
./tools/benchmarks/windows-effects.ps1 -Cases memory -Media target/benchmarks/fixtures/1.mp4 -MemoryCycles 50
~~~

Use your fixture path in place of the example. Each of two rounds opens and stops the clip 50 times and settles for 22 seconds. Increase `-MemoryCycles` for longer runs. The probe then opens and closes the browser 32 times and observes the next 8 seconds. Each stop checks that the old mpv session and renderer have been released. The probe writes `memory.csv` beside `effects.log` in an isolated directory under `target/xe-stack-bench`.

Compare the last `rest1`, `rest2` and `idle` rows on the same computer. Stop rows are taken about 360 ms after stopping, before deferred GPU and allocator cleanup. Play and stop indices start at zero. The working sets and private commit are process measurements in MiB and exclude dedicated GPU memory. No fixed memory or speed limit applies.

## Windows effects

Use a silent synthetic 30 fps video lasting at least 90 seconds instead of the shorter playback fixture. For the rapid seek test, use a seekable file. Keep the verified DLLs in the usual profile or supply `-Runtimes` with the parent of the `dlssnr` and `xefg` directories. Each run copies just the three runtime files and the test executable into an isolated directory under `target/xe-stack-bench`. Run on the interactive desktop with pinned libmpv restored.

~~~powershell
./tools/benchmarks/windows-effects.ps1 -Media $clip -Trace
./tools/benchmarks/windows-effects.ps1 -Media $clip -Cases rapid
# Install both providers in an isolated profile. The second run uses empty Xe
# runtime files to test recovery and shortcut restore after failed initialization.
./tools/benchmarks/windows-effects.ps1 -Media $clip -Interpolator $stagedLsfg4 -Cases providers
./tools/benchmarks/windows-effects.ps1 -Media $clip -Interpolator $stagedLsfg4 -Cases providers-recover
./tools/benchmarks/windows-effects.ps1 -Media $clip -Width 1920 -NeuralGpu 1 -GenerationGpu 0 -Cases nr15fg2,nr15fg4,nr15fg6 -Trace
~~~

The harness requests a 16:9 physical viewport and checks the measured size. A larger test window may extend beyond the monitor. Adapter indices are printed with PCI addresses. Omit the indices to follow the playback adapter. Read `effects.log` in the reported directory. Source submissions and additional queued frames are counted separately over each six-second interval. There is no performance score. Failure to initialize, a frozen movie clock, a restart or loss of frame output needs investigation.

`-Trace` sets `OPENPLAYER_XEMFG_TRACE=1`. D3D12 timestamps measure command-list execution for NR, presentation copies and cross-adapter transfers when those queues exist. Readback uses retired slots and adds no fence waits. GPU timings exclude vendor work outside these lists. The cadence log separates app submission intervals from DXGI present counts, where supported. Neither proves that every generated image reached the display. Verify visible motion separately using the [regression procedure](../../docs/architecture/regression-checks.md).

### Visible output across processes

Run this check on the interactive Windows desktop with the test window uncovered. Use only a generated FFmpeg `testsrc2` fixture. The optional `-CheckColorBars` switch raises the test window without taking focus, checks six points in its visible client area three times after each measurement, and stores only a pass count. It also checks the final state after `rapid`. A connected decoder and increasing interpolation counts alone cannot verify that the Windows compositor is showing the new visual.

~~~powershell
rtk proxy ffmpeg -nostdin -n -f lavfi -i "testsrc2=size=1280x720:rate=30:duration=125" -an -c:v libx264 -g 30 -pix_fmt yuv420p target/benchmarks/bars.mp4
rtk proxy pwsh -NoProfile -File tools/benchmarks/windows-effects.ps1 -Media target/benchmarks/bars.mp4 -Cases nr15fg2,nr15fg4,nr10fg2,nr15fg6 -CheckColorBars
~~~

Use `-Interpolator` and the provider's declared factors for other plugins. Repeat with `-Cases rapid` and `-Cases loop`. The rapid test uses the active provider's median and maximum factors. Turn this check off when measuring timing without focus.

### Subtitle isolation on Windows

Run `cargo test --locked -p openplayer-renderer --test check_layer -- --ignored` with the pinned libmpv on PATH to check transparent drawing and clearing. For the integration check, use a dark SDR clip at least 48 seconds long with green below 170 throughout and an auto-selected white SRT track alternating two seconds of text with two seconds of silence. With `OPENPLAYER_TEST_SUBTITLE_LAYER=1`, run `windows-effects.ps1 -Media <clip> -Cases nr15,fg2,nr15fg2` (quote the comma-separated list in PowerShell). This test reads back the enhancement input and subtitle layer, pauses and resumes during a cue, and verifies native visibility after both effects stop. The same variable enables an extra check in the `studio` probe. Use its speech fixture with a dark video track, both GPU runtimes and the local translation mock. The probe switches a visible live translation to combined NR and 2× generation, checks the input and overlay separately, then disables the effects and checks styling. Unset the variable for timing measurements.

### Inactive Windows playback

Use a local 60 fps clip of at least ten seconds. Compare `windows-effects.ps1 -Media <clip> -Cases background-default -Trace` and `-Cases background -Trace` with the window visible and unfocused. The former uses the GPUI default and the latter uses the player setting. Compare the video submissions and, where available, DXGI observations. These are same-machine diagnostics.

The `audio-focus` case opens a second test window and logs WASAPI audio position and A/V sync before, during and after focus loss and minimization. Use `audio-inactive` for an initially inactive window. The optional `audio-meter` case plays an unmuted synthetic file named `quiet-continuous-test.mkv` for a separate audio-session meter. Use a low-level continuous test tone and at least 30 seconds of video. Clock samples alone do not measure device output.

### Windows enhanced capture

Set `OPENPLAYER_TEST_OUTPUT=1` before running `windows-effects.ps1` with
`-Cases 'nr15,fg2,nr15fg2'`, a moving SDR video, the local NR runtime and
a staged LSFG4 provider. The isolated probe checks the actual RGBA frame
stream, generated frames and a paused PNG for each case. Omit the texture
provider to verify rejection of proxy capture. Set `OPENPLAYER_TEST_RECORDING=1`
as well to save four-second recording samples. Use a source with audio and
verify the resulting streams with ffprobe. The probe only writes in the
isolated profile and never installs a plugin into the user profile.

### Video export workspace (3.4)

Stage the API 3 Video Export plugin in a separate directory, including its Wasm and Skill. With system FFmpeg on PATH and a seekable fixture longer than 15 seconds, run the isolated Windows test from the repository root.

~~~powershell
./tools/benchmarks/windows-effects.ps1 -DebugBuild -Media C:/fixtures/movie.mp4 -Cases plugins -Example target/340/editor
~~~

The probe opens the expanded view, waits for a frame, moves its playhead independently and queues MKV and WebP samples. It closes the panel before waiting for both outputs and checks that the main video resumes. Omit `-Example` to exercise the API 2 fixture instead.

For the network, codec and pause tests, set `OPENPLAYER_CLIP_SOURCE` to a seekable video longer than 15 seconds with audio and `OPENPLAYER_LIVE_TS` to a 20-second MPEG-TS with one keyframe per second. Run `cargo test --locked -p openplayer-desktop --lib real_video_export -- --ignored --test-threads=1 --nocapture`. The live test serves a local HTTP response without a length or Range support. It verifies lease sharing, unavailable range rejection, saving and restoration of all five cache properties.

### Offline exports on Windows

On 4.0 set `OPENPLAYER_TEST_EXPORT_HOST=1` to exercise the worker hosted by the
probe itself. Earlier versions require the absolute path to the desktop binary.
Use the same `OPENPLAYER_TEST_OUTPUT=1` probe with the LSFG4 provider and NR runtime.
It exports seconds 0.5 through 2.5 in a separate process while playback owns its
provider sessions. The test profile must contain only approved local fixtures.
Inspect the generated test files in the isolated roaming directory with ffprobe. For a
24 fps constant-rate source expect 48 source frames, plus 47 intermediate frames
with 2× interpolation. The first input seeds the optical flow history. Check
strictly increasing video PTS, a matching audio duration, and a valid final frame.
