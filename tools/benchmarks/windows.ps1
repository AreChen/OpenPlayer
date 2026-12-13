#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Player = "$env:LOCALAPPDATA\OpenPlayer\openplayer-desktop.exe",
    [string]$Media,
    [ValidateRange(1, 50)][int]$Runs = 3,
    [ValidateRange(1, 60)][int]$SettleSeconds = 3,
    [ValidateRange(1, 60)][int]$SampleSeconds = 4
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run this benchmark on a Windows desktop.' }
# Avoid a WMI query on every tick. EX2 extends PROCESS_MEMORY_COUNTERS_EX
# with PrivateWorkingSetSize on recent Windows builds.
if (-not ('OpenPlayerBench.Memory' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace OpenPlayerBench {
    public static class Memory {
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
$output = Join-Path $root "target/benchmarks/$([guid]::NewGuid().ToString('N'))"
New-Item -Path $output -ItemType Directory -Force | Out-Null
$machine = @{
    os = (Get-CimInstance Win32_OperatingSystem).Version
    cpu = (Get-CimInstance Win32_Processor).Name
    gpu = @(Get-CimInstance Win32_VideoController | Select-Object Name, DriverVersion, CurrentRefreshRate)
    player = $binary.VersionInfo.ProductVersion
    binarySha256 = (Get-FileHash -LiteralPath $binary.FullName).Hash
    mediaSha256 = if ($Media) { (Get-FileHash -LiteralPath $Media).Hash }
    settleSeconds = $SettleSeconds
    sampleSeconds = $SampleSeconds
    sampleIntervalMs = 250
}
$machine | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$output/environment.json"
Write-Host "OpenPlayer $($machine.player) measurements in $output"

function Measure-PlayerRun([int]$Run) {
    # Redirect only the child process. Keep each run's settings and history isolated.
    $profileRoot = Join-Path $output "run-$Run"
    New-Item -Path $profileRoot -ItemType Directory | Out-Null
    $start = [Diagnostics.ProcessStartInfo]::new($binary.FullName)
    $start.UseShellExecute = $false
    $start.Environment['APPDATA'] = $profileRoot
    $start.Environment['OPENPLAYER_WINDOWS_SMOKE_PROFILE'] = 'benchmark'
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
        $interval = [Diagnostics.Stopwatch]::StartNew()
        $series = for ($tick = 0; $tick -le 4 * $SampleSeconds; $tick++) {
            $wait = 250 * $tick - $interval.ElapsedMilliseconds
            if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
            if ($process.HasExited) { throw 'Player exited during measurement' }
            $resident = [OpenPlayerBench.Memory]::PrivateBytes($process.Handle)
            if (!$resident) {
                $resident = (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = $($process.Id)").WorkingSetPrivate
            }
            if (!$resident) { throw 'Could not read the private working set' }
            [pscustomobject]@{
                run = $Run
                sinceWindowMs = $clock.ElapsedMilliseconds - $windowMs
                privateWorkingSetMiB = [math]::Round($resident / 1MB, 3)
            }
        }
        $process.Refresh()
        $cpuSeconds = ($process.TotalProcessorTime - $cpu).TotalSeconds
        $cpuPercent = 100 * $cpuSeconds / $interval.Elapsed.TotalSeconds / [Environment]::ProcessorCount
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
        $storage = Join-Path $profileRoot 'dev.openplayer.gpui-smoke-benchmark/storage'
        $state = & $reader read $storage $Media | ConvertFrom-Json
        $progress = ($state.history | Where-Object path -EQ $Media).position
        if ($LASTEXITCODE -ne 0 -or $progress -le 0) { throw 'No saved playback progress' }
    }
    $series | Export-Csv -LiteralPath "$output/memory.csv" -Append
    $sorted = $series.privateWorkingSetMiB | Sort-Object
    [pscustomobject]@{
        run = $Run
        responsiveWindowMs = $windowMs
        privateWorkingSetMiB = $series[-1].privateWorkingSetMiB
        medianPrivateWorkingSetMiB = $sorted[2 * $SampleSeconds]
        cpuPercent = [math]::Round($cpuPercent, 3)
        playbackSeconds = $progress
    }
}

foreach ($index in 1..$Runs) {
    $sample = Measure-PlayerRun $index
    $sample | Export-Csv -LiteralPath "$output/samples.csv" -Append
    $sample
}
