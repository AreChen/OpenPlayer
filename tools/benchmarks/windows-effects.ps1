#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Media,
    [string]$Runtimes = "$env:APPDATA\dev.openplayer.app\storage\video-runtimes",
    [string]$Cases = 'nr15fg2,nr15fg4,nr30fg2,nr10fg2,nr15fg6',
    [ValidateRange(320,3840)][int]$Width = 1280,
    [ValidateRange(1,10000)][int]$MemoryCycles = 50,
    [int]$NeuralGpu = -1,
    [int]$GenerationGpu = -1,
    [string]$Example,
    [securestring]$TranslationToken,
    [switch]$DownloadSpeech,
    [string]$SpeechArchive,
    [int]$SpeechGpu = -1,
    [switch]$Trace
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run on Windows with the native effects runtimes.' }
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$mediaPath = (Resolve-Path -LiteralPath $Media).Path
$needsRuntime = $Cases -notin @("memory","audio-meter","audio-focus","audio-inactive","background","background-default","plugins","native","high-depth","picture250","presentation250","extensions","disclosure","studio","workspace310")
$studioEffects = $Cases -eq 'studio' -and $env:OPENPLAYER_TEST_SUBTITLE_LAYER
$needsRuntime = $needsRuntime -or $studioEffects
$runtimePath = if ($needsRuntime) { (Resolve-Path -LiteralPath $Runtimes).Path }
$mpv = (Resolve-Path "$root/vendor/native/mpv/windows-x64").Path
$lab = (New-Item -ItemType Directory -Path "$root/target/xe-stack-bench" -Force).FullName
$run = (New-Item -ItemType Directory -Path "$lab/$([guid]::NewGuid().ToString('N'))").FullName
Write-Host "Isolated benchmark in $run"
$profile = "$run/roaming/dev.openplayer.gpui-smoke-cadence/storage/video-runtimes"
if ($needsRuntime -or $Cases -in 'plugins','disclosure','extensions') {
    $fixtures = "$root/crates/openplayer-plugin-runtime/tests/fixtures/api2"
    $plugins = New-Item -ItemType Directory -Force -Path "$(Split-Path $profile)/plugins"
    Get-ChildItem -LiteralPath $fixtures -File |
        Where-Object { !$studioEffects -or $_.Name -match '^(dlssnr|xefg)\.' } |
        Copy-Item -Destination $plugins.FullName
}
if ($Cases -eq 'extensions') {
    if (!$Example) { throw 'Supply -Example with the local inspector package directory.' }
    $plugins = New-Item -ItemType Directory -Force -Path "$run/roaming/inspector-fixture"
    foreach ($file in 'example.inspector.opplugin.json','example.inspector.wasm') {
        Copy-Item -LiteralPath "$Example/$file" -Destination $plugins.FullName
    }
}
if ($Cases -eq 'workspace310') {
    if (!$Example) { throw 'Supply -Example with the trusted locally built media library package directory.' }
    $plugins = New-Item -ItemType Directory -Force -Path "$(Split-Path $profile)/plugins"
    New-Item -ItemType Directory -Path "$plugins/skills/media-library" -Force | Out-Null
    foreach ($file in 'media-library.opplugin.json','media-library.wasm','skills/media-library/SKILL.md') {
        Copy-Item -LiteralPath "$Example/$file" -Destination "$plugins/$file"
    }
    # The browser scan must never open other files beside the supplied fixture.
    $fixture = New-Item -ItemType Directory -Path "$run/media"
    $mediaPath = (Copy-Item -LiteralPath $mediaPath -Destination $fixture.FullName -PassThru).FullName
}
if ($Cases -eq 'native') {
    if (!$Example) { throw 'Supply -Example with the trusted, locally built pass-through package directory.' }
    $plugins = New-Item -ItemType Directory -Force -Path "$(Split-Path $profile)/plugins"
    foreach ($file in 'example.opplugin.json','example.dll') {
        Copy-Item -LiteralPath "$Example/$file" -Destination $plugins.FullName
    }
}
foreach ($lib in 'xefg/libxess_fg.dll', 'xefg/libxell.dll', 'dlssnr/nvngx_dlssnr.dll') {
    if (!$needsRuntime) { break }
    New-Item -ItemType Directory -Force -Path (Split-Path "$profile/$lib") | Out-Null
    Copy-Item -LiteralPath "$runtimePath/$lib" -Destination "$profile/$lib"
}
New-Item -ItemType Directory -Force -Path "$run/roaming" | Out-Null
New-Item -ItemType Directory -Path "$run/local" | Out-Null

$previous = @{}
Push-Location $root
try {
    foreach ($key in 'RUSTFLAGS','OPENPLAYER_MPV_DIR','PATH') {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
    }
    $env:OPENPLAYER_MPV_DIR = $mpv
    $env:PATH = "$mpv;$env:PATH"
    $env:RUSTFLAGS = '-Ctarget-feature=+crt-static'
    $output = cargo test --locked --release -p openplayer-desktop --lib --no-run --message-format=json
    if ($LASTEXITCODE) { throw "Build failed. $output" }
    $binary = $output | ForEach-Object { ($_ | ConvertFrom-Json).executable } |
        Where-Object { $_ } | Select-Object -Last 1
    $app = "$run/probe.exe"
    Copy-Item -LiteralPath $binary -Destination $app
    $start = [Diagnostics.ProcessStartInfo]::new($app)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardError = $true
    $start.Arguments = '--exact player::player_view::cadence_probe::probe_xemfg_cadence --ignored --test-threads=1 --nocapture'
    $start.Environment['APPDATA'] = "$run/roaming"
    $start.Environment['LOCALAPPDATA'] = "$run/local"
    $start.Environment['OPENPLAYER_WINDOWS_SMOKE_PROFILE'] = 'cadence'
    $start.Environment['OPENPLAYER_BENCH_MEDIA'] = $mediaPath
    $start.Environment['OPENPLAYER_BENCH_CASE'] = $Cases
    $start.Environment['OPENPLAYER_BENCH_WIDTH'] = "$Width"
    if ($Cases -eq 'memory') { $start.Environment['OPENPLAYER_MEMORY_CYCLES'] = "$MemoryCycles" }
    $start.Environment['OPENPLAYER_XEMFG_TRACE'] = [int]$Trace.IsPresent
    foreach ($key in 'OPENPLAYER_BENCH_NR_GPU','OPENPLAYER_BENCH_FG_GPU','OPENPLAYER_BENCH_ADAPTER') {
        $null = $start.Environment.Remove($key)
    }
    if ($NeuralGpu -ge 0) { $start.Environment['OPENPLAYER_BENCH_NR_GPU'] = "$NeuralGpu" }
    if ($GenerationGpu -ge 0) { $start.Environment['OPENPLAYER_BENCH_FG_GPU'] = "$GenerationGpu" }
    if ($Cases -eq 'studio') {
        if (!$Example) { throw 'Supply -Example with a trusted, extracted AI Subtitles package.' }
        $storage = Split-Path $profile
        $null = $start.Environment.Remove('OPENPLAYER_TEST_SPEECH_ARCHIVE')
        if ($SpeechArchive) {
            if (!$DownloadSpeech) { throw '-SpeechArchive requires -DownloadSpeech.' }
            $start.Environment['OPENPLAYER_TEST_SPEECH_ARCHIVE'] = (Resolve-Path -LiteralPath $SpeechArchive).Path
        }
        $null = $start.Environment.Remove('OPENPLAYER_TEST_LOCAL_PACKAGE')
        if (Test-Path -LiteralPath "$Example/test.opplugin") {
            $start.Environment['OPENPLAYER_TEST_LOCAL_PACKAGE'] = (Resolve-Path -LiteralPath "$Example/test.opplugin").Path
        } else {
            Copy-Item -LiteralPath "$Example/plugins" -Destination "$storage/plugins" -Recurse -Force
        }
        if ($DownloadSpeech) {
            $start.Environment['OPENPLAYER_TEST_INSTALL_SPEECH'] = '1'
        } else {
            $null = $start.Environment.Remove('OPENPLAYER_TEST_INSTALL_SPEECH')
            Copy-Item -LiteralPath "$Example/speech" -Destination "$storage/speech" -Recurse -Force
        }
        $null = $start.Environment.Remove('OPENPLAYER_TEST_SPEECH_GPU')
        if ($SpeechGpu -ge 0) {
            $start.Environment['OPENPLAYER_TEST_SPEECH_GPU'] = "$SpeechGpu"
        }
        if ($TranslationToken) {
            $start.Environment['OPENPLAYER_TEST_TRANSLATE'] = [System.Net.NetworkCredential]::new('', $TranslationToken).Password
        }
    }
    $proc = [Diagnostics.Process]::Start($start)
    try {
        $log = $proc.StandardError.ReadToEndAsync()
        $timeout = if ($Cases -eq 'memory') { 180000 + 20000 * $MemoryCycles } elseif ($DownloadSpeech) { 1900000 } else { 180000 }
        if (-not $proc.WaitForExit($timeout)) {
            $proc.Kill()
            $proc.WaitForExit()
            throw 'Probe timed out.'
        }
    } finally {
        $log.Result | Set-Content -LiteralPath "$run/effects.log"
        if ($Cases -eq 'memory') {
            @(
                'kind,phase,index,commit_MiB,private_WS_MiB,total_WS_MiB,handles,GDI,USER,elapsed_ms'
                $log.Result -split "\r?\n" | Where-Object { $_ -match '^MEM,' }
            ) | Set-Content -LiteralPath "$run/memory.csv"
        }
        $log.Result -split "\r?\n" | Where-Object { $_ -match '^(CADENCE|Video cadence:|GPU |Error:|FrameGeneration:|NeuralRendering:|DLSS NR: creating)' }
    }
    if ($proc.ExitCode -ne 0 -or $log.Result -notmatch 'CADENCE end ' -or $log.Result -match 'queue stalled') {
        throw "Check $run/effects.log"
    }
} finally {
    foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key, $previous[$key]) }
    Pop-Location
}
