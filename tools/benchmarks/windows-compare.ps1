#requires -Version 7.0
# Use locally generated, silent test inputs. Both executables must have the
# same pinned DLL beside them. Each launch gets a new, independent profile.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [string[]]$Media = @(),
    [ValidateRange(1, 25)][int]$Rounds = 3,
    [ValidateRange(1, 60)][int]$SettleSeconds = 3,
    [ValidateRange(1, 3600)][int]$SampleSeconds = 5,
    [ValidateSet('plain','seek','paused-seek','resize','loop','resume')][string]$Exercise = 'plain',
    [switch]$GpuMemory,
    [string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'This comparison requires a Windows desktop.' }
$players = @{}
foreach ($entry in @{ baseline = $Baseline; candidate = $Candidate }.GetEnumerator()) {
    $file = Get-Item -LiteralPath $entry.Value
    $players[$entry.Key] = [pscustomobject]@{
        path = $file.FullName
        version = $file.VersionInfo.ProductVersion
        dll = (Get-FileHash -LiteralPath (Join-Path $file.DirectoryName 'libmpv-2.dll')).Hash
    }
}
if ($players.baseline.dll -ne $players.candidate.dll) { throw 'Different libmpv binaries would bias the comparison.' }
$inputs = [ordered]@{}
if ($Exercise -eq 'plain') { $inputs.Add('idle', $null) }
elseif (!$Media.Count) { throw 'Playback exercises require -Media.' }
foreach ($clip in $Media) {
    $item = Get-Item -LiteralPath $clip
    if ($inputs.Contains($item.BaseName)) { throw 'Supply inputs with distinct names.' }
    $inputs.Add($item.BaseName, $item.FullName)
}
if (!$OutputDirectory) {
    $OutputDirectory = Join-Path $PSScriptRoot "../../target/benchmarks/compare-$([guid]::NewGuid().ToString('N'))"
}
$output = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
Write-Host "Comparison in $output"
$results = foreach ($round in 1..$Rounds) {
    $order = if ($round % 2) { 'baseline','candidate' } else { 'candidate','baseline' }
    $index = 0
    foreach ($scenario in $inputs.Keys) {
        foreach ($build in $order) {
            $dir = Join-Path $output "$round-$index-$build"
            $run = @{
                Player = $players[$build].path
                Media = $inputs[$scenario]
                FrameTimings = [bool]$inputs[$scenario]
                Runs = 1
                OutputDirectory = $dir
                SettleSeconds = $SettleSeconds
                SampleSeconds = $SampleSeconds
                Exercise = $Exercise
                GpuMemory = $GpuMemory
            }
            $sample = & "$PSScriptRoot/windows.ps1" @run
            if ($run.FrameTimings -and (!$sample.sourceIntervals -or !$sample.mediaWorkers)) {
                throw "Expected source frames and an isolated media worker in $dir"
            }
            $row = $sample | Select-Object @{n='scenario';e={$scenario}}, @{n='build';e={$build}},
                @{n='version';e={$players[$build].version}}, @{n='round';e={$round}}, * -ExcludeProperty run
            $row | Export-Csv -LiteralPath "$output/trials.csv" -Append
            $row
        }
        $index++
    }
}
function Get-SampleMedian([double[]]$Values) {
    [array]::Sort($Values)
    $middle = $Values.Count -shr 1
    if ($Values.Count % 2) { return $Values[$middle] }
    return [math]::Round(($Values[$middle - 1] + $Values[$middle]) / 2, 4)
}
$summary = foreach ($group in ($results | Group-Object scenario,build)) {
    $first = $group.Group[0]
    $medians = [ordered]@{
        scenario = $first.scenario
        build = $first.build
        version = $first.version
        rounds = $group.Count
    }
    foreach ($field in 'responsiveWindowMs','firstSourcePresentMs','sourceIntervalP95Ms','sourceIntervalP99Ms',
        'sourceGapsOver50Ms','medianPrivateWorkingSetMiB','medianHostPrivateMiB','medianWorkerPrivateMiB',
        'peakPrivateWorkingSetMiB','tailPrivateWorkingSetMiB',
        'peakWorkerPrivateMiB','tailWorkerPrivateMiB','peakSharedGpuMiB','lastSharedGpuMiB',
        'peakDedicatedGpuMiB','lastDedicatedGpuMiB',
        'cpuCorePercent','hostCorePercent','workerCorePercent','cpuPercent') {
        $valid = @($group.Group.$field | Where-Object { $null -ne $_ })
        $medians[$field] = if ($valid.Count) { Get-SampleMedian $valid }
    }
    [pscustomobject]$medians
}
$summary | Export-Csv -LiteralPath "$output/medians.csv"
$summary | ConvertTo-Json | Set-Content -LiteralPath "$output/medians.json"
$summary
