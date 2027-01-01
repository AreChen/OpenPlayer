#requires -Version 7.0
[CmdletBinding()]
param(
    [ValidateSet('Test', 'Store')] [string]$Channel = 'Test',
    [string]$IdentityName,
    [string]$Publisher,
    [string]$PublisherDisplayName,
    [string]$DisplayName,
    [string]$ChineseDisplayName,
    [string]$PackageVersion,
    [switch]$SkipBuild,
    [string]$SdkBin
)

$ErrorActionPreference = 'Stop'

function Invoke-PackageTool([string]$Command, [string[]]$Options) {
    $log = & $Command @Options 2>&1
    # MakePri emits UTF-16 when its output is redirected.
    $message = ($log | Out-String).Replace([string][char]0, '').Trim()
    if ($LASTEXITCODE -ne 0) { throw "$Command failed ($LASTEXITCODE). $message" }
    Write-Verbose $message
}

$root = (Resolve-Path (Join-Path $PSScriptRoot '../../../..')).Path
$native = Join-Path $root 'apps/desktop/native'
$mpv = Join-Path $root 'vendor/native/mpv/windows-x64'
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $root) } else { Join-Path $root 'target' }
$release = Join-Path $target 'release'
$store = $Channel -eq 'Store'
$testName = 'OpenPlayer.Development'
$testOid = '2.25.311729368913984317654407730594956997722'
$workspace = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
$version = [regex]::Match($workspace, '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (!$version) { throw 'Missing workspace version.' }

if ($store) {
    if (!$IdentityName -or !$Publisher -or !$PublisherDisplayName -or !$DisplayName) {
        throw 'Store builds require IdentityName, Publisher, PublisherDisplayName and DisplayName from Partner Center.'
    }
    if ($IdentityName -eq $testName -or $Publisher.Contains($testOid)) { throw 'Test identity rejected for Store build.' }
    if ($PackageVersion -and $PackageVersion -ne "$version.0") { throw "Store version must be $version.0." }
} else {
    if ($IdentityName -or $Publisher -or $PublisherDisplayName -or $DisplayName -or $ChineseDisplayName) {
        throw 'Test builds always use the independent development identity.'
    }
    $IdentityName = $testName
    $Publisher = "CN=OpenPlayer Development, OID.$testOid=1"
    $PublisherDisplayName = 'OpenPlayer Development'
    $DisplayName = 'OpenPlayer (Test)'
}

# Keep the publisher in the local build environment. The player knows only
# the package family names used to select storage and update behavior.
$source = Get-Content -LiteralPath (Join-Path $native 'src/distribution.rs') -Raw
$key = if ($store) { 'STORE' } else { 'MSIX_TEST' }
$expected = [regex]::Match($source, ('(?m)^const ' + $key + ': &str = "([^"]+)";')).Groups[1].Value
$family = & "$PSScriptRoot/family.ps1" -IdentityName $IdentityName -Publisher $Publisher
if (!$expected -or $family -cne $expected) {
    throw "The $Channel package family ($family) does not match the desktop $key identity ($expected)."
}
Write-Host "Package family $family"

if (!$SdkBin) {
    $kits = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10/bin'
    $SdkBin = Get-ChildItem -LiteralPath $kits -Directory -Filter '10.*' |
        Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64' } |
        Where-Object { (Test-Path "$_/makeappx.exe") -and (Test-Path "$_/makepri.exe") } |
        Select-Object -First 1
}
if (!$SdkBin) { throw 'Install the Windows SDK or specify its x64 tools directory with -SdkBin.' }
$makeAppx = (Get-Item -LiteralPath (Join-Path $SdkBin 'makeappx.exe')).FullName
$makePri = (Get-Item -LiteralPath (Join-Path $SdkBin 'makepri.exe')).FullName
$runtime = Join-Path $mpv 'libmpv-2.dll'
$pin = Get-Content -LiteralPath (Join-Path $root 'docs/native-deps/mpv-windows-x64.json') -Raw | ConvertFrom-Json
if (!(Test-Path -LiteralPath $runtime) -or (Get-FileHash -LiteralPath $runtime).Hash -ne $pin.runtimeSha256) {
    throw 'Run apps/desktop/scripts/restore-windows-mpv.ps1 to restore pinned libmpv first.'
}

if (!$SkipBuild) {
    $previous = @{}
    foreach ($key in 'OPENPLAYER_MPV_DIR', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS') {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
    }
    Push-Location -LiteralPath $root
    try {
        $env:OPENPLAYER_MPV_DIR = $mpv
        $staticCrt = '-Ctarget-feature=+crt-static'
        if ($null -ne $env:CARGO_ENCODED_RUSTFLAGS) {
            $env:CARGO_ENCODED_RUSTFLAGS = ($env:CARGO_ENCODED_RUSTFLAGS, $staticCrt | Where-Object { $_ }) -join [char]31
        } else {
            $env:RUSTFLAGS = "$env:RUSTFLAGS $staticCrt".Trim()
        }
        cargo --config "$PSScriptRoot/../windows-release.toml" build --locked --release `
            -p openplayer-desktop --bin openplayer-desktop -p openplayer-control --bin openplayer-mcp
        if ($LASTEXITCODE -ne 0) { throw "Cargo failed ($LASTEXITCODE)." }
    } finally {
        Pop-Location
        foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key, $previous[$key]) }
    }
}

$player = Get-Item -LiteralPath (Join-Path $release 'openplayer-desktop.exe')
if (!$PackageVersion) { $PackageVersion = if ($store) { "$version.0" } else { "$version.1" } }
if ($version -ne $player.VersionInfo.ProductVersion -or
    $PackageVersion -notmatch "^$([regex]::Escape($version))\.(0|[1-9][0-9]{0,4})$" -or ([version]$PackageVersion).Revision -gt 65535) {
    throw "MSIX version $PackageVersion does not match player version $($player.VersionInfo.ProductVersion)."
}

[xml]$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Raw
$package = $manifest.DocumentElement
$package.Identity.SetAttribute('Name', $IdentityName)
$package.Identity.SetAttribute('Publisher', $Publisher)
$package.Identity.SetAttribute('Version', $PackageVersion)
$title = if ($ChineseDisplayName) { 'ms-resource:AppDisplayName' } else { $DisplayName }
$package.Properties.DisplayName = $title
$package.Properties.PublisherDisplayName = $PublisherDisplayName
$application = $package.Applications.Application
$application.VisualElements.SetAttribute('DisplayName', $title)
$application.VisualElements.SetAttribute('Description', $title)
$resources = $package.GetElementsByTagName('Resources')[0]
$languages = Get-ChildItem -LiteralPath (Join-Path $native 'src/player/locale') -Filter '*.json' |
    Sort-Object { $_.BaseName -ne 'en-US' }, BaseName
foreach ($language in $languages) {
    $entry = $manifest.CreateElement('Resource', $package.NamespaceURI)
    $entry.SetAttribute('Language', $language.BaseName)
    $resources.AppendChild($entry) | Out-Null
}
if ($store) {
    $catalog = Get-Content -LiteralPath (Join-Path $native 'src/media_paths/extensions.rs') -Raw
    $list = [regex]::Match($catalog, '(?s)const SUPPORTED_MEDIA_EXTENSIONS:[^=]+=\s*&\[(?<exts>.*?)\];')
    $extensions = [regex]::Matches($list.Groups['exts'].Value, '"([a-z0-9-]+)"')
    if (!$extensions.Count) { throw 'Empty media extension catalog.' }
    $types = $application.GetElementsByTagName('uap:SupportedFileTypes')[0]
    foreach ($extension in $extensions) {
        $entry = $manifest.CreateElement('uap', 'FileType', $types.NamespaceURI)
        $entry.InnerText = '.' + $extension.Groups[1].Value
        $types.AppendChild($entry) | Out-Null
    }
} else {
    $application.RemoveChild($application.Extensions) | Out-Null
}

# Do not copy the Cargo target directory. Only these files and generated assets
# belong in a package. The player executable also hosts the isolated workers.
$files = [ordered]@{
    'openplayer-desktop.exe' = $player.FullName
    'openplayer-mcp.exe' = Join-Path $release 'openplayer-mcp.exe'
    'libmpv-2.dll' = $runtime
    'OpenPlayer-LICENSE.txt' = Join-Path $root 'LICENSE'
    'OpenPlayer-NOTICE.txt' = Join-Path $root 'NOTICE'
    'libmpv-LGPL-3.0.txt' = Join-Path $root 'docs/native-deps/LGPL-3.0.txt'
    'libmpv-LICENSE.LGPL' = Join-Path $mpv 'LICENSE.LGPL'
}
foreach ($name in 'openplayer-desktop.exe', 'openplayer-mcp.exe', 'libmpv-2.dll') {
    $stream = [IO.File]::OpenRead($files[$name])
    try {
        $pe = [System.Reflection.PortableExecutable.PEReader]::new($stream)
        try {
            if ($pe.PEHeaders.CoffHeader.Machine -ne 'Amd64') { throw "Expected an x64 binary for $name." }
        } finally {
            $pe.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
}
$output = (New-Item -ItemType Directory -Force -Path (Join-Path $release "bundle/msix/$($Channel.ToLowerInvariant())")).FullName
$filename = "OpenPlayer_${PackageVersion}_x64.msix"
$temp = (New-Item -ItemType Directory -Path (Join-Path $output ([guid]::NewGuid()))).FullName
try {
    $stage = (New-Item -ItemType Directory -Path (Join-Path $temp 'package')).FullName
    $manifest.Save((Join-Path $stage 'AppxManifest.xml'))
    $names = if ($ChineseDisplayName) { @{ 'en-US' = $DisplayName; 'zh-CN' = $ChineseDisplayName } } else { @{} }
    & "$PSScriptRoot/assets.ps1" -Icon (Join-Path $native 'icons/icon.png') -PackageRoot $stage -MakePri $makePri -Names $names
    foreach ($name in $files.Keys) {
        Copy-Item -LiteralPath $files[$name] -Destination (Join-Path $stage $name)
    }
    $archive = Join-Path $temp $filename
    Invoke-PackageTool $makeAppx @('pack', '/h', 'SHA256', '/d', $stage, '/p', $archive)
    $check = Join-Path $temp 'unpacked'
    Invoke-PackageTool $makeAppx @('unpack', '/p', $archive, '/d', $check)
    foreach ($item in Get-ChildItem -LiteralPath $stage -Recurse -File) {
        $copy = Join-Path $check ([IO.Path]::GetRelativePath($stage, $item.FullName))
        if ((Get-FileHash -LiteralPath $item.FullName).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
            throw "MSIX verification failed for $($item.Name)."
        }
    }
    # Rebuilding a candidate may reuse its filename. Publish a fresh checksum
    # from the verified archive for both development and Store packages.
    $destination = Join-Path $output $filename
    $digest = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$archive.sha256", "$digest  $filename`n", [Text.Encoding]::ASCII)
    [IO.File]::Move($archive, $destination, $true)
    [IO.File]::Move("$archive.sha256", "$destination.sha256", $true)
    $published = Get-FileHash -LiteralPath $destination -Algorithm SHA256
    if ($published.Hash -ne $digest) { throw "Published MSIX does not match the verified archive." }
    Write-Host "Verified $Channel MSIX $destination"
    $published
} finally {
    if ((Split-Path (Resolve-Path -LiteralPath $temp).Path) -ne $output) { throw 'Unexpected staging directory.' }
    Remove-Item -LiteralPath $temp -Recurse -Force
}
