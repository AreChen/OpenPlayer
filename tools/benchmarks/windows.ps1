#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Player = "$env:LOCALAPPDATA\OpenPlayer\openplayer-desktop.exe",
    [string]$Media,
    [ValidateRange(1, 50)][int]$Runs = 3,
    [ValidateRange(1, 60)][int]$SettleSeconds = 3,
    [ValidateRange(1, 3600)][int]$SampleSeconds = 4,
    [ValidateSet('plain','seek','paused-seek','resize','loop','resume')][string]$Exercise = 'plain',
    [switch]$GpuMemory,
    [switch]$FrameTimings,
    [switch]$RenderTimings,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run this benchmark on a Windows desktop.' }
if (($FrameTimings -or $RenderTimings) -and !$Media) { throw 'Timings require a video supplied with -Media.' }
if ($Exercise -ne 'plain' -and !$Media) { throw 'Playback exercises require -Media.' }
if ($Exercise -in 'seek','paused-seek','resize' -and $SampleSeconds -lt 9) { throw 'Use at least 9 seconds for an exercise.' }
# Avoid a WMI query on every tick. EX2 extends PROCESS_MEMORY_COUNTERS_EX
# with PrivateWorkingSetSize on recent Windows builds.
if (-not ('OpenPlayerBench.Memory' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace OpenPlayerBench {
    public static class Memory {
        [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr key, IntPtr info);
        [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
        public static bool Exercise(IntPtr hwnd, uint pid, int action) {
            uint owner;
            if (hwnd == IntPtr.Zero || GetWindowThreadProcessId(hwnd, out owner) == 0 || pid != owner) return false;
            if (action == 32 || action == 37 || action == 39) {
                return PostMessageW(hwnd, 256, (IntPtr)action, (IntPtr)1)
                    && PostMessageW(hwnd, 257, (IntPtr)action, (IntPtr)(-1073741823));
            }
            // Only move the benchmark window. No input simulation or activation.
            return SetWindowPos(hwnd, IntPtr.Zero, 48 + action % 90, 48, action, action * 9 / 16, 0x14);
        }
        [StructLayout(LayoutKind.Sequential)]
        private struct Counters {
            public uint Size, PageFaults;
            public UIntPtr PeakWorkingSet, WorkingSet, PeakPagedPool, PagedPool,
                PeakNonpagedPool, NonpagedPool, Pagefile, PeakPagefile, PrivateUsage,
                PrivateWorkingSetSize, SharedCommit;
        }
        [DllImport("kernel32.dll")]
        private static extern bool K32GetProcessMemoryInfo(IntPtr process, out Counters data, uint size);
        public static ulong PrivateBytes(IntPtr process) {
            Counters data;
            if (!K32GetProcessMemoryInfo(process, out data, (uint)Marshal.SizeOf<Counters>())) return 0;
            return data.PrivateWorkingSetSize.ToUInt64();
        }
    }
}
'@
}
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$binary = Get-Item -LiteralPath $Player
$reader = Join-Path $root 'target/debug/examples/package-profile.exe'
if ($Media) {
    $Media = (Get-Item -LiteralPath $Media).FullName
    if (-not (Test-Path -LiteralPath $reader -PathType Leaf)) {
        throw 'Build the package-profile example before measuring playback.'
    }
}
if (!$OutputDirectory) { $OutputDirectory = Join-Path $root "target/benchmarks/$([guid]::NewGuid().ToString('N'))" }
$output = (New-Item -Path $OutputDirectory -ItemType Directory).FullName
$mpv = Join-Path $binary.DirectoryName 'libmpv-2.dll'
$machine = @{
    os = (Get-CimInstance Win32_OperatingSystem).Version
    cpu = (Get-CimInstance Win32_Processor).Name
    gpu = @(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion, CurrentRefreshRate)
    player = $binary.VersionInfo.ProductVersion
    binarySha256 = (Get-FileHash -LiteralPath $binary.FullName).Hash
    mpvSha256 = if (Test-Path -LiteralPath $mpv) { (Get-FileHash -LiteralPath $mpv).Hash }
    logicalProcessors = [Environment]::ProcessorCount
    mediaSha256 = if ($Media) { (Get-FileHash -LiteralPath $Media).Hash }
    settleSeconds = $SettleSeconds
    sampleSeconds = $SampleSeconds
    sampleIntervalMs = 250
    exercise = $Exercise
    gpuMemory = $GpuMemory.IsPresent
    processScope = 'Player and direct child media/GPU workers, using private resident bytes to avoid double counting shared pages'
    frameTimings = $FrameTimings.IsPresent
    renderTimings = $RenderTimings.IsPresent
    frameTimingScope = 'main to first new source frame Present return; nearest-rank intervals between subsequent returns, including settling. Not display refreshes.'
}
$machine | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$output/environment.json"
Write-Host "OpenPlayer $($machine.player) measurements in $output"
if ($GpuMemory) {
    # Starting the WMI GPU provider can take seconds on a cold machine.
    # Keep that work outside both the player startup and the exercise clock.
    Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue |
        Out-Null
}

function Measure-PlayerRun([int]$Run) {
    # Redirect only the child process. Keep each run's settings and history isolated.
    $profileRoot = Join-Path $output "run-$Run"
    New-Item -Path $profileRoot -ItemType Directory | Out-Null
    $storage = Join-Path $profileRoot 'dev.openplayer.gpui-smoke-benchmark/storage'
    if ($Exercise -in 'loop','resume') {
        & $reader "seed-$($Exercise.ToLowerInvariant())" $storage $Media
        if ($LASTEXITCODE) { throw "Failed to prepare the $Exercise profile." }
    }
    $actions = switch ($Exercise) {
        'seek' { @{7=39;27=37;45=39;59=37} }
        'paused-seek' { @{12=32;21=39} }
        'resize' { @{4=1170;6=820;8=1990;10=1440;12=2112;14=1170} }
        default { @{} }
    }
    $start = [Diagnostics.ProcessStartInfo]::new($binary.FullName)
    $start.UseShellExecute = $false
    $start.Environment['APPDATA'] = $profileRoot
    $start.Environment['LOCALAPPDATA'] = (New-Item -ItemType Directory -Path "$profileRoot/local").FullName
    $start.Environment['OPENPLAYER_WINDOWS_SMOKE_PROFILE'] = 'benchmark'
    [void]$start.Environment.Remove('OPENPLAYER_RENDER_TIMINGS')
    if ($RenderTimings) { $start.Environment['OPENPLAYER_RENDER_TIMINGS'] = '1' }
    if ($FrameTimings) {
        $start.Environment['OPENPLAYER_FRAME_TIMINGS'] = '1'
    } else {
        [void]$start.Environment.Remove('OPENPLAYER_FRAME_TIMINGS')
    }
    if ($Media) { $start.ArgumentList.Add($Media) }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        do {
            $process.Refresh()
            if ($process.HasExited) { throw "Player exited with code $($process.ExitCode)" }
            if ($process.MainWindowHandle -ne 0 -and $process.Responding) { break }
            if ($clock.Elapsed.TotalSeconds -gt 30) { throw 'Player window unavailable' }
            Start-Sleep -Milliseconds 10
        } while ($true)
        $windowMs = $clock.ElapsedMilliseconds
        Start-Sleep -Seconds $SettleSeconds
        $process.Refresh()
        $cpu = $process.TotalProcessorTime
        $lastWorkerCpu = @{}
        $workerSeconds = 0.0
        $interval = [Diagnostics.Stopwatch]::StartNew()
        $series = for ($tick = 0; $tick -le 4 * $SampleSeconds; $tick++) {
            $wait = 250 * $tick - $interval.ElapsedMilliseconds
            if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
            if ($process.HasExited) { throw 'Player exited during measurement' }
            $sampleMs = $clock.ElapsedMilliseconds - $windowMs
            $action = $actions[$tick]
            if ($action -and ![OpenPlayerBench.Memory]::Exercise($process.MainWindowHandle, $process.Id, $action)) {
                throw 'Could not exercise this benchmark window.'
            }
            $sampleGpu = $GpuMemory -and $tick % 4 -eq 0
            if ($sampleGpu) { $ids = @($process.Id) }
            $resident = [OpenPlayerBench.Memory]::PrivateBytes($process.Handle)
            if (!$resident) {
                $resident = (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = $($process.Id)").WorkingSetPrivate
            }
            if (!$resident) { throw 'Could not read the private working set' }
            # Include workers belonging to this run only. An already open
            # copy of OpenPlayer or a parallel benchmark must not bias it.
            $workerCount = 0
            $workerBytes = 0L
            foreach ($worker in [Diagnostics.Process]::GetProcessesByName($process.ProcessName)) {
                try {
                    if ($worker.Id -eq $process.Id -or $worker.Parent.Id -ne $process.Id) { continue }
                    $bytes = [OpenPlayerBench.Memory]::PrivateBytes($worker.Handle)
                    $seconds = $worker.TotalProcessorTime.TotalSeconds
                    if ($worker.HasExited) { continue }
                    if (!$bytes) { throw 'Could not read worker private working set' }
                    $workerCount++
                    if ($sampleGpu) { $ids += $worker.Id }
                    $workerBytes += $bytes
                    if ($tick) { $workerSeconds += [Math]::Max(0.0, $seconds - $lastWorkerCpu[$worker.Id]) }
                    $lastWorkerCpu[$worker.Id] = $seconds
                } catch [InvalidOperationException] {
                    if (!$worker.HasExited) { throw }
                } finally { $worker.Dispose() }
            }
            $gpu = if ($sampleGpu) {
                Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue |
                    Where-Object { $_.Name -match '^pid_(\d+)_' -and [int]$Matches[1] -in $ids }
            }
            [pscustomobject]@{
                run = $Run
                action = $action
                sinceWindowMs = $sampleMs
                hostPrivateMiB = [math]::Round($resident / 1MB, 3)
                mediaWorkers = $workerCount
                workerPrivateMiB = [math]::Round($workerBytes / 1MB, 3)
                privateWorkingSetMiB = [math]::Round(($resident + $workerBytes) / 1MB, 3)
                dedicatedGpuMiB = if ($gpu) { [math]::Round(($gpu | Measure-Object DedicatedUsage -Sum).Sum / 1MB, 3) }
                sharedGpuMiB = if ($gpu) { [math]::Round(($gpu | Measure-Object SharedUsage -Sum).Sum / 1MB, 3) }
            }
        }
        $process.Refresh()
        $hostSeconds = ($process.TotalProcessorTime - $cpu).TotalSeconds
        $elapsed = $interval.Elapsed.TotalSeconds
        $cpuCorePercent = 100 * ($hostSeconds + $workerSeconds) / $elapsed
        $cpuPercent = $cpuCorePercent / [Environment]::ProcessorCount
        if ($process.HasExited -or !$process.Responding) {
            throw 'Could not sample a responsive player process'
        }
    } finally {
        try {
            if (!$process.HasExited) {
                [void]$process.CloseMainWindow()
                if (!$process.WaitForExit(5000)) {
                    $process.Kill()
                    throw 'Test instance did not close cleanly'
                }
            }
        } finally {
            $process.Dispose()
        }
    }
    $progress = $null
    if ($Media) {
        $state = & $reader read $storage $Media | ConvertFrom-Json
        $entry = $state.history | Where-Object path -EQ $Media
        $progress = $entry.position
        if ($LASTEXITCODE -ne 0 -or $progress -le 0) { throw 'No saved playback progress' }
        if ($Exercise -eq 'resume' -and $progress -lt $SettleSeconds + $SampleSeconds + 2) {
            throw 'Playback did not advance from the seeded position. Check the fixture duration.'
        }
        if ($Exercise -eq 'paused-seek' -and [math]::Abs($progress - ($SettleSeconds + 3 + 5)) -gt 1.5) {
            throw 'Expected a paused player five seconds beyond the pause point.'
        }
        if ($Exercise -eq 'loop' -and ($state.settings.loopMode -ne 'one' -or
                $entry.duration -le 0 -or $SampleSeconds -lt $entry.duration + 2)) {
            throw 'Repeat mode was not saved or the clip was too long. Sample at least 2 s past its duration.'
        }
    }
    $series | Export-Csv -LiteralPath "$output/memory.csv" -Append
    $sorted = $series.privateWorkingSetMiB | Sort-Object
    $gpuSamples = @($series | Where-Object { $null -ne $_.sharedGpuMiB })
    if ($GpuMemory -and !$gpuSamples.Count) { Write-Warning 'No process GPU counters were available.' }
    if ($RenderTimings -and !(Get-Item -LiteralPath "$profileRoot/render-stages.jsonl" -ErrorAction SilentlyContinue).Length) {
        throw 'No stage timings. Use a supported build with -RenderTimings.'
    }
    $first = $p95 = $p99 = $count = $longGaps = $null
    if ($FrameTimings) {
        # Optional on older builds. Preserve raw nanosecond timestamps for
        # validation without measuring file writes in the player render loop.
        $stages = Join-Path $profileRoot 'startup-stages-ns.tsv'
        if (Test-Path -LiteralPath $stages -PathType Leaf) {
            # Timestamps share the same origin as firstSourcePresentMs.
            # UI and worker preparation overlap, so retain absolute offsets.
            Import-Csv -LiteralPath $stages -Delimiter "`t" -Header stage, ns | ForEach-Object {
                [pscustomobject]@{
                    run = $Run
                    stage = $_.stage
                    elapsedMs = [math]::Round([long]$_.ns / 1e6, 3)
                }
            } | Export-Csv -LiteralPath "$output/startup.csv" -Append
        }
        $path = Join-Path $profileRoot 'source-presents-ns.json'
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $times = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -NoEnumerate
            if (!$times.Count) { throw 'No primary video source frames submitted.' }
            if ($times.Count -eq 32769) { Write-Warning 'Source timing buffer filled. Use a shorter sample for frame timings.' }
            if ($Exercise -eq 'loop' -and ($times[-1] - $times[0]) / 1e9 -lt $entry.duration + 1) {
                throw 'No source frames submitted beyond the first playthrough.'
            }
            $first = [math]::Round($times[0] / 1e6, 3)
            $count = $times.Count - 1
            if ($count) {
                $gaps = [long[]]::new($count)
                $longGaps = 0
                for ($i = 0; $i -lt $count; $i++) {
                    $gaps[$i] = $times[$i + 1] - $times[$i]
                    if ($gaps[$i] -gt 50000000) { $longGaps++ }
                }
                [array]::Sort($gaps)
                $p95 = [math]::Round($gaps[[math]::Ceiling($count * 0.95) - 1] / 1e6, 3)
                $p99 = [math]::Round($gaps[[math]::Ceiling($count * 0.99) - 1] / 1e6, 3)
            }
        } else {
            Write-Warning 'This player did not provide frame timings. The optional columns will be empty.'
        }
    }
    [pscustomobject]@{
        run = $Run
        responsiveWindowMs = $windowMs
        mediaWorkers = $series[-1].mediaWorkers
        hostPrivateMiB = $series[-1].hostPrivateMiB
        workerPrivateMiB = $series[-1].workerPrivateMiB
        privateWorkingSetMiB = $series[-1].privateWorkingSetMiB
        medianPrivateWorkingSetMiB = $sorted[2 * $SampleSeconds]
        peakPrivateWorkingSetMiB = $sorted[-1]
        tailPrivateWorkingSetMiB = @($series.privateWorkingSetMiB[-5..-1] | Sort-Object)[2]
        peakWorkerPrivateMiB = ($series.workerPrivateMiB | Measure-Object -Maximum).Maximum
        tailWorkerPrivateMiB = @($series.workerPrivateMiB[-5..-1] | Sort-Object)[2]
        peakSharedGpuMiB = if ($gpuSamples.Count) { ($gpuSamples.sharedGpuMiB | Measure-Object -Maximum).Maximum }
        lastSharedGpuMiB = if ($gpuSamples.Count) { $gpuSamples[-1].sharedGpuMiB }
        peakDedicatedGpuMiB = if ($gpuSamples.Count) { ($gpuSamples.dedicatedGpuMiB | Measure-Object -Maximum).Maximum }
        lastDedicatedGpuMiB = if ($gpuSamples.Count) { $gpuSamples[-1].dedicatedGpuMiB }
        medianHostPrivateMiB = @($series.hostPrivateMiB | Sort-Object)[2 * $SampleSeconds]
        medianWorkerPrivateMiB = @($series.workerPrivateMiB | Sort-Object)[2 * $SampleSeconds]
        hostCorePercent = [math]::Round(100 * $hostSeconds / $elapsed, 3)
        workerCorePercent = [math]::Round(100 * $workerSeconds / $elapsed, 3)
        cpuCorePercent = [math]::Round($cpuCorePercent, 3)
        cpuPercent = [math]::Round($cpuPercent, 3)
        playbackSeconds = $progress
        firstSourcePresentMs = $first
        sourceIntervalP95Ms = $p95
        sourceIntervalP99Ms = $p99
        sourceIntervals = $count
        sourceGapsOver50Ms = $longGaps
    }
}

foreach ($index in 1..$Runs) {
    $sample = Measure-PlayerRun $index
    $sample | Export-Csv -LiteralPath "$output/samples.csv" -Append
    $sample
}
