# Exercise the production NSIS functions under a disposable HKCU namespace.
# Never register real file handlers or COM classes. The DLL payloads are inert.
[CmdletBinding()]
param([string]$Makensis)

$ErrorActionPreference = 'Stop'
if (-not $Makensis) {
    $Makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
    if (-not $Makensis) { $Makensis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
}
$name = 'OpenPlayerPluginTest-' + [guid]::NewGuid().ToString('N')
$dir = Join-Path ([IO.Path]::GetTempPath()) $name
$key = "HKCU:\Software\$name"
$extension = "$key\Classes\.opplugin"
$type = "$key\Classes\OpenPlayer.PluginPackage"
$verb = "$key\Classes\SystemFileAssociations\.opplugin\shell\OpenPlayer.Preview"
$handler = '{73B82CD1-D9A7-44C1-B45E-D944B5533F22}'
$clsid = "$key\Classes\CLSID\$handler"
$server = "$clsid\InprocServer32"
$icon = (Resolve-Path "$PSScriptRoot\..\native\icons\plugin.ico").Path

function Invoke-PluginFixture($file, $options = '') {
    $process = Start-Process -FilePath "$dir\$file.exe" -WindowStyle Hidden -Wait -PassThru -ArgumentList "/S $options"
    if ($process.ExitCode -ne 0) { throw "NSIS fixture $file failed with exit code $($process.ExitCode)" }
}
function Assert-Registered($path, $expected, $value = '') {
    $actual = (Get-Item -LiteralPath $path).GetValue($value)
    if ($actual -ne $expected) { throw "Unexpected value '$actual' at $path ($value), expected '$expected'" }
}
function Assert-Gone($path) {
    if (Test-Path -LiteralPath $path) { throw "Cleanup left $path behind" }
}
try {
    New-Item -ItemType Directory -Path $dir | Out-Null
    @'
Unicode true
RequestExecutionLevel user
Name "Plugin package fixture"
OutFile "${BUILD}.exe"
InstallDir "$EXEDIR"
!addincludedir "${SCRIPTS}"
!define OP_CLASSES "${OP_PLUGIN_FIXTURE}\Classes"
!define CAPABILITIES "${OP_PLUGIN_FIXTURE}\Capabilities"
!include "MUI2.nsh"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!define PRODUCT_VERSION "0.0.0"
!include /CHARSET=UTF8 "openplayer-locales.nsh"
!include "openplayer-hash.nsh"
!include /CHARSET=UTF8 "openplayer-plugin-shell.nsh"
!include /CHARSET=UTF8 "openplayer-explorer.nsh"
Section "Install"
  SetRegView 64
  Call InstallPluginPackage
  Call InstallExplorerCommands
  StrCpy $0 "${OP_CLASSES}\SystemFileAssociations\.mp4\shell"
  Call UpdateExplorerVerbs
  WriteUninstaller "$INSTDIR\remove.exe"
SectionEnd
Section "Uninstall"
  SetRegView 64
  Call un.RemoveExplorerCommands
  StrCpy $0 "${OP_CLASSES}\SystemFileAssociations\.mp4\shell"
  Call un.RemoveExplorerVerbs
  DeleteRegKey HKCU "${OP_CLASSES}\OpenPlayer.Media"
  Call un.RemovePluginPackage
SectionEnd
'@ | Set-Content -LiteralPath "$dir\fixture.nsi" -Encoding ascii
    foreach ($version in 'old', 'new') {
        $file = "$dir\$version.bin"
        Set-Content -LiteralPath $file -Value $version -Encoding ascii
        $hash = (Get-FileHash -LiteralPath $file).Hash
        $arguments = @("/DOP_PLUGIN_FIXTURE=Software\$name", "/DSCRIPTS=$PSScriptRoot", "/DBUILD=$version",
            "/DPLUGIN_PREVIEW_DLL=$file", "/DPLUGIN_PREVIEW_SHA256=$hash", "/DPLUGIN_PREVIEW_ID=$($hash.Substring(0,16))",
            "/DPLUGIN_ICON=$icon")
        & $Makensis /V2 @arguments "$dir\fixture.nsi"
        if ($LASTEXITCODE) { throw 'NSIS plugin package fixture compilation failed' }
    }
    $playId = '{438ADABF-166D-4289-B6AC-1316FA9E9826}'
    $appendId = '{72127EDA-71DB-4A95-8870-3BE4DC042ABB}'
    $media = "$key\Classes\OpenPlayer.Media\shell\open"
    $legacy = "$key\Classes\OpenPlayer Media\shell\open"
    $application = "$key\Classes\Applications\openplayer-desktop.exe\shell\open"
    $folders = "$key\Classes\Directory\shell"
    $files = "$key\Classes\SystemFileAssociations\.mp4\shell"
    # Seed the old duplicate default caption and the optional legacy verb.
    New-Item -Path $media -Force | Out-Null
    Set-Item -LiteralPath $media -Value 'Open with OpenPlayer'
    New-Item -Path "$legacy\command" -Force | Out-Null
    Set-Item -LiteralPath $legacy -Value 'Open with OpenPlayer'
    Set-Item -LiteralPath "$legacy\command" -Value ('{0}\openplayer-desktop.exe "%1"' -f $dir)
    New-Item -Path "$files\OpenPlayer.Play\command" -Force | Out-Null
    Set-Item -LiteralPath "$files\OpenPlayer.Play" -Value 'Play'
    Set-ItemProperty -LiteralPath "$files\OpenPlayer.Play" -Name OpenPlayerPath -Value "$dir\openplayer-desktop.exe"
    Set-Item -LiteralPath "$files\OpenPlayer.Play\command" -Value ('"{0}\openplayer-desktop.exe" "%1"' -f $dir)
    Invoke-PluginFixture old
    Assert-Registered $media $null
    Assert-Registered $legacy $null
    foreach ($opener in $application, $media, $legacy, "$files\OpenPlayer.Play", "$folders\OpenPlayer.Play") {
        Assert-Registered "$opener\command" $playId 'DelegateExecute'
        Assert-Registered "$opener\command" ('"{0}\openplayer-desktop.exe" "%1"' -f $dir)
        Assert-Registered $opener 'Player' 'MultiSelectModel'
    }
    Assert-Registered "$files\OpenPlayer.Play" $playId 'CommandStateHandler'
    Assert-Registered "$folders\OpenPlayer.Play" $null 'CommandStateHandler'
    foreach ($path in $files, $folders) {
        Assert-Registered "$path\OpenPlayer.Append\command" $appendId 'DelegateExecute'
        Assert-Registered "$path\OpenPlayer.Append\command" ('"{0}\openplayer-desktop.exe" --explorer-append "%1"' -f $dir)
        # Simulate turning off only Append, then upgrading.
        Remove-Item -LiteralPath "$path\OpenPlayer.Append" -Recurse -Force
    }
    Assert-Registered $extension 'OpenPlayer.PluginPackage'
    Assert-Registered "$extension\OpenWithProgids" '' 'OpenPlayer.PluginPackage'
    Assert-Registered "$key\Capabilities\FileAssociations" 'OpenPlayer.PluginPackage' '.opplugin'
    $protocol = "$key\Classes\openplayer"
    Assert-Registered "$protocol\shell\open\command" ('"{0}\openplayer-desktop.exe" --market-url "%1"' -f $dir)
    Assert-Registered $protocol '' 'URL Protocol'
    Assert-Registered "$type\shell" 'open'
    $command = '"{0}\openplayer-desktop.exe" "%1"' -f $dir
    Assert-Registered "$type\shell\open\command" $command
    Assert-Registered "$verb\command" $command
    Assert-Registered "$type\DefaultIcon" ('"{0}\shell\openplayer-plugin.ico",0' -f $dir)
    if ((Get-FileHash "$dir\shell\openplayer-plugin.ico").Hash -ne (Get-FileHash $icon).Hash) { throw 'Icon changed' }
    Assert-Registered "$type\ShellEx\{8895B1C6-B41F-4C1C-A562-0D564250836F}" $handler
    Assert-Registered "$key\PreviewHandlers" 'OpenPlayer Plugin Preview' $handler
    Assert-Registered $clsid '{6D2B5079-2F0B-48DD-AB7F-97CEC514D30B}' 'AppID'
    Assert-Registered "$clsid\ProgID" 'OpenPlayer.PluginPackage'
    Assert-Registered "$clsid\VersionIndependentProgID" 'OpenPlayer.PluginPackage'
    Assert-Registered $server 'Apartment' 'ThreadingModel'
    $old = (Get-Item -LiteralPath $server).GetValue('')
    $lock = [IO.File]::OpenRead($old)
    try {
        Invoke-PluginFixture old
        Invoke-PluginFixture new
        $new = (Get-Item -LiteralPath $server).GetValue('')
        if ($old -eq $new -or (Get-FileHash $new).Hash -ne $hash) { throw 'Side-by-side upgrade failed' }
    } finally { $lock.Dispose() }
    Invoke-PluginFixture new
    Assert-Gone $old
    foreach ($id in $playId, $appendId) { Assert-Registered "$key\Classes\CLSID\$id\InprocServer32" $new }
    foreach ($path in $files, $folders) {
        Assert-Gone "$path\OpenPlayer.Append"
        Assert-Registered "$path\OpenPlayer.Play\command" $playId 'DelegateExecute'
    }
    Invoke-PluginFixture remove "_?=$dir"
    foreach ($id in $playId, $appendId) { Assert-Gone "$key\Classes\CLSID\$id" }
    foreach ($path in $files, $folders) { Assert-Gone "$path\OpenPlayer.Play" }
    Assert-Gone $application
    Assert-Gone $legacy
    foreach ($path in $verb, $type, $clsid, $extension, "$dir\shell") { Assert-Gone $path }
    Assert-Registered "$key\PreviewHandlers" $null $handler
    Assert-Registered "$key\Capabilities\FileAssociations" $null '.opplugin'
    Assert-Gone $protocol
    New-Item -Path $extension | Out-Null
    Set-Item -LiteralPath $extension -Value 'Example.Other'
    Invoke-PluginFixture new
    Assert-Registered $extension 'Example.Other'
    Assert-Gone $legacy
    Assert-Registered "$verb\command" $command
    Set-Item -LiteralPath "$files\OpenPlayer.Append\command" -Value 'custom append'
    Invoke-PluginFixture new
    Assert-Registered "$files\OpenPlayer.Append\command" 'custom append'
    Set-Item -LiteralPath "$protocol\shell\open\command" -Value 'custom protocol'
    Set-Item -LiteralPath "$verb\command" -Value 'custom command'
    Invoke-PluginFixture remove "_?=$dir"
    Assert-Registered "$files\OpenPlayer.Append\command" 'custom append'
    Assert-Gone "$folders\OpenPlayer.Append"
    Assert-Registered $extension 'Example.Other'
    Assert-Registered "$verb\command" 'custom command'
    Assert-Registered "$protocol\shell\open\command" 'custom protocol'
    Write-Output 'Plugin preview, Explorer selection commands, locked upgrades and cleanup passed.'
} finally {
    if ($name -match '^OpenPlayerPluginTest-[0-9a-f]{32}$') {
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
        if ((Test-Path -LiteralPath $dir) -and ((Resolve-Path -LiteralPath $dir).Path -eq [IO.Path]::GetFullPath($dir))) {
            Remove-Item -LiteralPath $dir -Recurse -Force
        }
    }
}
