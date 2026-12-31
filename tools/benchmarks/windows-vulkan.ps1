#requires -Version 7.0
# An isolated driver capability check, not a player FPS measurement.
# Generate only known synthetic content. Never pass user files to this probe.
[CmdletBinding()]
param([int[]]$Device, [ValidateRange(1, 3600)][int]$Frames=60)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Requires Windows, FFmpeg with Vulkan Video, and vulkaninfo.' }
if (!$Device) {
    $Device = @(vulkaninfo --summary 2>$null | ForEach-Object {
        if ($_ -match '^GPU(\d+):') { [int]$Matches[1] }
    })
}
if (!$Device) { throw 'Specify Vulkan devices using -Device 0,1,...' }
$root = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "openplayer-vk-$([guid]::NewGuid())")
foreach ($case in 'h264','hevc','hevc10') {
    $codec = if ($case -eq 'h264') { 'h264' } else { 'hevc' }
    $pixel = if ($case -eq 'hevc10') { 'yuv420p10le' } else { 'yuv420p' }
    $sample = Join-Path $root.FullName "$case.mp4"
    $enc = if ($codec -eq 'hevc') {
        @('-c:v','libx265','-x265-params','pools=4:log-level=error')
    } else { @('-c:v','libx264') }
    ffmpeg -nostdin -loglevel error -f lavfi -i 'testsrc2=size=1920x1080:rate=60' -frames:v $Frames @enc -pix_fmt $pixel -preset ultrafast $sample
    if ($LASTEXITCODE) { throw "Failed to generate $codec fixture." }
    $format = if ($case -eq 'hevc10') {'p010le'} else {'nv12'}
    foreach ($index in $Device) {
        # Require both a device-resident input to scale_vulkan and a successful
        # readback of every frame. A software decoder cannot satisfy this graph.
        # A failed combined probe alone cannot locate the failing stage.
        # Retry without scaling. hwdownload still demands hardware frames.
        foreach ($stage in 'decode-scale','decode-only') {
            $filter = "hwdownload,format=$format"
            if ($stage -eq 'decode-scale') { $filter = "scale_vulkan=w=960:h=540,$filter" }
            $log = @(ffmpeg -nostdin -nostats -loglevel verbose -xerror -init_hw_device "vulkan=vk:$index" -filter_hw_device vk -hwaccel vulkan -hwaccel_device vk -hwaccel_output_format vulkan -i $sample -vf $filter -f null - 2>&1 | ForEach-Object { "$_" })
            $exit = $LASTEXITCODE
            $log | Set-Content -LiteralPath (Join-Path $root.FullName "$index-$case-$stage.log")
            $name = $log | Select-String 'Using device:|Using Vulkan device' | Select-Object -First 1
            $ok = $exit -eq 0 -and ($log -match "frame=\s*$Frames\b")
            [pscustomobject]@{
                id=$index; gpu=("$name" -replace '^.*Using (Vulkan )?device:?\s*','')
                codec=$codec; format=$format; stage=$stage; success=$ok
                detail=if (!$ok) { ($log | Select-String 'failed|error|unsupported|not supported' | Select-Object -First 1).Line } else { "$Frames frames" }
            }
            if ($ok) { break }
        }
    }
}
Write-Host "Synthetic fixtures and driver logs: $root"
