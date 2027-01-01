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
    [string]$Interpolator,
    [switch]$DebugBuild,
    [switch]$PackageProfile,
    [string]$VulkanRuntime,
    [ValidateSet("d3d11","vulkan")][string]$Renderer,
    [int]$PlaybackGpu = -1,
    [securestring]$TranslationToken,
    [switch]$DownloadSpeech,
    [string]$SpeechArchive,
    [int]$SpeechGpu = -1,
    [switch]$Trace,
    [switch]$RenderTimings,
    [ValidateRange(0, 10)][int]$FullscreenCycles = 0,
    [switch]$CheckColorBars
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run on Windows with the native effects runtimes.' }
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$mediaPath = (Resolve-Path -LiteralPath $Media).Path
$needsRuntime = $Cases -notin @("interaction","settings-video","media-drop","seek-monitor","seek-latency","text-fields","memory","audio-meter","audio-focus","audio-inactive","background","background-default","plugins","native","high-depth","picture250","presentation250","extensions","disclosure","studio","panel-open","panel-idle","workspace310")
$studioEffects = $Cases -eq 'studio' -and $env:OPENPLAYER_TEST_SUBTITLE_LAYER
$needsRuntime = $needsRuntime -or $studioEffects
$provider = if ($Interpolator) {
    $package = (Resolve-Path -LiteralPath $Interpolator).Path
    $files = @(Get-ChildItem -LiteralPath $package -Filter '*.opplugin.json' -File)
    if ($files.Count -ne 1) { throw 'Use a directory containing one staged frame provider.' }
    $manifest = Get-Content -LiteralPath $files[0].FullName -Raw | ConvertFrom-Json
    if ($manifest.runtime -ne 'native' -or $manifest.permissions -notcontains 'frameGeneration') {
        throw 'Expected a native interpolation package'
    }
    $files[0].Name -replace '\.opplugin\.json$', ''
}
$needsXe = $needsRuntime -and (!$Interpolator -or $provider -eq 'xefg' -or $Cases -eq 'providers')
$needsNr = $needsRuntime -and ($studioEffects -or $Cases -match '(^|,)(nr\d+|rapid|loop|providers)')
$runtimePath = if ($needsXe -or $needsNr) { (Resolve-Path -LiteralPath $Runtimes).Path }
$mpv = (Resolve-Path "$root/vendor/native/mpv/windows-x64").Path
if ($VulkanRuntime) {
    $mpv = & "$root/apps/desktop/scripts/resolve-windows-vulkan.ps1" -VulkanRuntime $VulkanRuntime
    if (!$Renderer) { $Renderer = 'vulkan' }
}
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
if ($Interpolator) {
    foreach ($file in "$provider.opplugin.json","$provider.dll") {
        Copy-Item -LiteralPath "$package/$file" -Destination "$plugins/$file" -Force
    }
    if ($manifest.ai.supported) {
        if ($manifest.ai.skill -ne "skills/$provider/SKILL.md") { throw 'Unexpected Skill path' }
        New-Item -ItemType Directory -Force -Path "$plugins/skills/$provider" | Out-Null
        Copy-Item -LiteralPath "$package/skills/$provider/SKILL.md" -Destination "$plugins/skills/$provider/"
    }
}
if ($Cases -in 'panel-open','panel-idle') {
    if (!$Example) { throw 'Supply -Example with the directory of trusted Windows .opplugin packages.' }
    $plugins = Join-Path (Split-Path $profile) 'plugins'
    foreach ($id in 'ai-subtitles','dlssnr','lsfg4','xefg') {
        Expand-Archive -LiteralPath (Join-Path $Example "$id.opplugin") -DestinationPath (Join-Path $plugins "package-$id")
    }
}
if ($Cases -eq 'plugins' -and $Example) {
    $source = (Resolve-Path -LiteralPath $Example).Path
    New-Item -ItemType Directory -Force -Path "$plugins/skills/segment-export" | Out-Null
    foreach ($file in 'segment-export.opplugin.json','segment-export.wasm','skills/segment-export/SKILL.md') {
        Copy-Item -LiteralPath "$source/$file" -Destination "$plugins/$file" -Force
    }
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
    if ($lib.StartsWith('xefg/') -and !$needsXe) { continue }
    if ($lib.StartsWith('dlssnr/') -and !$needsNr) { continue }
    New-Item -ItemType Directory -Force -Path (Split-Path "$profile/$lib") | Out-Null
    Copy-Item -LiteralPath "$runtimePath/$lib" -Destination "$profile/$lib"
    if ((Get-FileHash -LiteralPath "$runtimePath/$lib").Hash -ne (Get-FileHash -LiteralPath "$profile/$lib").Hash) {
        throw "Runtime copy differs from source: $lib. Check $run before measuring."
    }
}
if ($Cases -eq 'providers-recover') {
    # Pass file discovery but force the vendor's size check to fail at CREATE.
    if ($provider -ne 'lsfg4') { throw 'Use -Interpolator <staged LSFG4 directory>' }
    New-Item -ItemType Directory -Path "$profile/xefg" | Out-Null
    foreach ($file in 'libxess_fg.dll','libxell.dll') {
        New-Item -ItemType File -Path "$profile/xefg/$file" | Out-Null
    }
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
    $mode = @('--release')
    if ($DebugBuild) { $mode = @() } else { $env:RUSTFLAGS = '-Ctarget-feature=+crt-static' }
    if ($PackageProfile) {
        if ($DebugBuild) { throw 'Choose a debug or package profile, not both.' }
        $mode += '--config', 'apps/desktop/scripts/windows-release.toml'
    }
    $output = cargo test --locked @mode -p openplayer-desktop --lib --no-run --message-format=json
    if ($LASTEXITCODE) { throw "Build failed. $output" }
    $binary = $output | ForEach-Object { ($_ | ConvertFrom-Json).executable } |
        Where-Object { $_ } | Select-Object -Last 1
    $app = "$run/openplayer-effects-bench.exe"
    Copy-Item -LiteralPath $binary -Destination $app
    $start = [Diagnostics.ProcessStartInfo]::new($app)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardError = $true
    $start.Arguments = '--exact player::player_view::cadence_probe::probe_xemfg_cadence --ignored --test-threads=1 --nocapture'
    $start.Environment['APPDATA'] = "$run/roaming"
    $start.Environment['LOCALAPPDATA'] = "$run/local"
    $start.Environment['OPENPLAYER_WINDOWS_SMOKE_PROFILE'] = 'cadence'
    [void]$start.Environment.Remove('OPENPLAYER_RENDER_TIMINGS')
    if ($RenderTimings) { $start.Environment['OPENPLAYER_RENDER_TIMINGS'] = '1' }
    if ($Interpolator) { $start.Environment['OPENPLAYER_BENCH_INTERPOLATOR'] = $manifest.id }
    $start.Environment['OPENPLAYER_BENCH_MEDIA'] = $mediaPath
    $start.Environment['OPENPLAYER_BENCH_CASE'] = $Cases
    if ($Renderer) { $start.Environment['OPENPLAYER_WINDOWS_RENDERER'] = $Renderer }
    $start.Environment['OPENPLAYER_FULLSCREEN_CYCLES'] = "$FullscreenCycles"
    if ($CheckColorBars) { $start.Environment['OPENPLAYER_TEST_COLOR_BARS'] = '1' }
    $start.Environment['OPENPLAYER_BENCH_WIDTH'] = "$Width"
    if ($Cases -eq 'memory') { $start.Environment['OPENPLAYER_MEMORY_CYCLES'] = "$MemoryCycles" }
    $start.Environment['OPENPLAYER_XEMFG_TRACE'] = [int]$Trace.IsPresent
    foreach ($key in 'OPENPLAYER_BENCH_NR_GPU','OPENPLAYER_BENCH_FG_GPU','OPENPLAYER_BENCH_ADAPTER') {
        $null = $start.Environment.Remove($key)
    }
    if ($NeuralGpu -ge 0) { $start.Environment['OPENPLAYER_BENCH_NR_GPU'] = "$NeuralGpu" }
    if ($PlaybackGpu -ge 0) { $start.Environment['OPENPLAYER_BENCH_ADAPTER'] = "$PlaybackGpu" }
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
    if ($Renderer -eq 'vulkan' -and
        ($log.Result -notmatch 'OpenPlayer: Vulkan renderer ready' -or $log.Result -match 'OpenPlayer: Vulkan unavailable')) {
        throw "Vulkan was requested but did not remain active. Check $run/effects.log"
    }
    if ($RenderTimings) {
        $stages = "$run/roaming/render-stages.jsonl"
        if (!(Get-Item -LiteralPath $stages -ErrorAction SilentlyContinue).Length) { throw "No stage timings in $run" }
        Write-Host "Render stages in $stages"
    }
} finally {
    foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key, $previous[$key]) }
    Pop-Location
}
