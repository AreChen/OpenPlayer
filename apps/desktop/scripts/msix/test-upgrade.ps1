#requires -Version 7.0
#requires -RunAsAdministrator
[CmdletBinding()]
param(
    [version]$First = '4.4.0.1',
    [version]$Second = '4.4.0.3'
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../../..')).Path
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $root) } else { Join-Path $root 'target' }
$helper = (Get-Item -LiteralPath (Join-Path $target 'debug/examples/package-profile.exe')).FullName
$name = 'OpenPlayer.Development'
$publisher = 'CN=OpenPlayer Development, OID.2.25.311729368913984317654407730594956997722=1'
$family = 'OpenPlayer.Development_esns24hxpmzgy'
$data = Join-Path $env:LOCALAPPDATA "Packages/$family"
$db = Join-Path $data 'LocalState/dev.openplayer.gpui-smoke-msix44/storage'
$movie = Join-Path ([IO.Path]::GetTempPath()) "OpenPlayer MSIX $([guid]::NewGuid()).mp4"

function Get-TestPackage([version]$Version) {
    $path = Join-Path $target "release/bundle/msix/test/OpenPlayer_${Version}_x64.msix"
    $zip = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        $manifest = [xml]::new()
        $manifest.XmlResolver = $null
        $manifest.Load($zip.GetEntry('AppxManifest.xml').Open())
        $id = $manifest.Package.Identity
        if ($id.GetAttribute('Name') -cne $name -or $id.GetAttribute('Publisher') -cne $publisher -or
            $id.GetAttribute('Version') -cne $Version.ToString() -or $id.GetAttribute('ProcessorArchitecture') -cne 'x64' -or
            $manifest.SelectSingleNode("//*[local-name()='Extensions']")) {
            throw "Expected an x64 development package without associations: $path"
        }
    } finally { $zip.Dispose() }
    $path
}

function Install-TestPackage([string]$Path, [version]$Version) {
    Add-AppxPackage -AllowUnsigned -Path $Path
    $app = Get-AppxPackage -Name $name
    if ($app.PackageFamilyName -cne $family -or $app.Version -ne $Version.ToString()) {
        throw "Unexpected identity or version after installing $Path"
    }
    $app
}

function Get-PlaybackProfile([string]$Action = 'read') {
    $json = & $helper $Action $db $movie
    if ($LASTEXITCODE) { throw "package-profile $Action failed ($LASTEXITCODE)" }
    $snapshot = $json | ConvertFrom-Json
    if ($snapshot.history.Count -ne 1 -or
        [IO.Path]::GetFileName($snapshot.history[0].path) -ne [IO.Path]::GetFileName($movie) -or
        $snapshot.history[0].position -le 0) { throw 'Missing playback progress for the test clip.' }
    $snapshot
}

# Hidden windows have no Process.MainWindowHandle. Request a normal close on
# the GPUI window owned by this test process so it can persist resume state.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class OpenPlayerSmokeWindow {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);

    public static bool Close(uint pid) {
        var window = IntPtr.Zero;
        while ((window = FindWindowEx(IntPtr.Zero, window, "GpuiFast::Window", null)) != IntPtr.Zero) {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner == pid) return PostMessage(window, 0x0010, IntPtr.Zero, IntPtr.Zero);
        }
        return false;
    }
}
'@

function Invoke-TestPlayback($App, [int]$Seconds) {
    $exe = Join-Path $App.InstallLocation 'openplayer-desktop.exe'
    $prime = Start-Process -FilePath $exe -ArgumentList '--openplayer-prime-thumbnails' -WindowStyle Hidden -PassThru
    if (!$prime.WaitForExit(30000) -or $prime.ExitCode -ne 0) { throw 'Preview worker failed to start.' }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $player = Start-Process -FilePath $exe -ArgumentList ('"' + $movie + '"') -WindowStyle Hidden -PassThru
    Start-Sleep -Seconds $Seconds
    $player.Refresh()
    if ($player.HasExited -or ![OpenPlayerSmokeWindow]::Close($player.Id) -or
        !$player.WaitForExit(15000) -or $player.ExitCode -ne 0) {
        throw "Player $($App.Version) failed to play or exit normally (PID $($player.Id))."
    }
    $timer.Elapsed.TotalSeconds
}

if ($First.Revision -lt 0 -or $Second.Revision -lt 0 -or $Second -le $First) {
    throw 'Specify two increasing four-part package versions.'
}
$baseline = Get-TestPackage $First
$upgrade = Get-TestPackage $Second
if ((Get-AppxPackage -AllUsers -Name $name) -or (Test-Path -LiteralPath $data)) {
    throw "An existing $name registration or profile was found. Use a fresh Windows test machine."
}
Write-Host "Test clip: $movie"
ffmpeg -nostdin -hide_banner -loglevel error -n -f lavfi -i testsrc2=size=640x360:rate=30 `
    -f lavfi -i anullsrc=sample_rate=44100:channel_layout=mono -t 27 -c:v libx264 -pix_fmt yuv420p -c:a aac $movie
if ($LASTEXITCODE) { throw "Could not generate test media ($LASTEXITCODE)." }

$previous = $env:OPENPLAYER_WINDOWS_SMOKE_PROFILE
try {
    $env:OPENPLAYER_WINDOWS_SMOKE_PROFILE = 'msix44'
    $app = Install-TestPackage $baseline $First
    $null = Invoke-TestPlayback $app 8
    $before = Get-PlaybackProfile 'seed'
    $app = Install-TestPackage $upgrade $Second
    $preserved = Get-PlaybackProfile
    if (($preserved | ConvertTo-Json -Compress -Depth 16) -cne ($before | ConvertTo-Json -Compress -Depth 16)) {
        throw 'Upgrade changed saved preferences or playback history.'
    }

    $elapsed = Invoke-TestPlayback $app 4
    $after = Get-PlaybackProfile
    if ($before.settings.volume -ne 31 -or $after.settings.volume -ne 31) { throw 'Volume was not retained.' }
    foreach ($key in 'favorites', 'retained') {
        if (($after.$key | ConvertTo-Json -Compress -Depth 16) -cne ($before.$key | ConvertTo-Json -Compress -Depth 16)) {
            throw "Updated player changed $key."
        }
    }
    $start = $before.history[0].position
    $end = $after.history[0].position
    # At normal speed a fresh start could not have advanced beyond wall time.
    if ($end -le $start -or $end -le $elapsed) { throw "Resume failed ($start to $end seconds)." }
    Remove-AppxPackage -Package $app.PackageFullName
    Remove-Item -LiteralPath $movie
    Write-Host "Verified $First -> $Second, playback $start -> $end seconds. Test package and clip removed."
} finally {
    [Environment]::SetEnvironmentVariable('OPENPLAYER_WINDOWS_SMOKE_PROFILE', $previous)
}
