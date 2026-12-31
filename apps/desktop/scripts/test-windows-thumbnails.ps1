# Build a tiny NSIS fixture, never the actual setup. All writes (including the
# COM keys) go to a unique, non-Shell namespace and a private temporary folder.
[CmdletBinding()]
param([string]$Makensis)

$ErrorActionPreference = 'Stop'
if (-not $Makensis) {
    $Makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
    if (-not $Makensis) { $Makensis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
}
$name = 'OpenPlayerThumbnailTest-' + [guid]::NewGuid().ToString('N')
$dir = Join-Path ([IO.Path]::GetTempPath()) $name
$key = "HKCU:\Software\$name"
$provider = '{6ABD24EF-A294-4B3B-8A54-6A291BD183F2}'
$class = "$key\Classes\CLSID\$provider\InprocServer32"
$fallback = '{9DBD2C50-62AD-11D0-B806-00C04FD706EC}'
$other = '{01234567-89AB-CDEF-0123-456789ABCDEF}'

function Get-HandlerKey($ext) { "$key\Classes\.$ext\ShellEx\{e357fccd-a995-4576-b01f-234630154e96}" }
function Set-Handler($ext, $value) {
    $path = Get-HandlerKey $ext
    New-Item -Path $path -Force | Out-Null
    Set-Item -LiteralPath $path -Value $value
}
function Assert-Handler($ext, $expected) {
    $item = Get-Item -LiteralPath (Get-HandlerKey $ext) -ErrorAction SilentlyContinue
    $actual = if ($item) { $item.GetValue('') }
    if ($actual -ne $expected) { throw "Unexpected handler for .$ext ($actual)" }
}
function Invoke-Fixture($file, $options = '') {
    $process = Start-Process -FilePath "$dir\$file.exe" -WindowStyle Hidden -Wait -PassThru -ArgumentList "/S $options"
    if ($process.ExitCode -ne 0) { throw "NSIS fixture $file $options failed with exit code $($process.ExitCode)" }
}
function Assert-Removed {
    Assert-Handler mp4 $fallback
    Assert-Handler m4v $other
    Assert-Handler mov $other
    Assert-Handler mkv $null
    Assert-Handler webm $null
    foreach ($path in $class, "$key\Thumbnails", "$dir\thumbnails") {
        if (Test-Path -LiteralPath $path) { throw "Cleanup left $path behind" }
    }
}

try {
    New-Item -ItemType Directory -Path $dir | Out-Null
    @'
Unicode true
RequestExecutionLevel user
Name "Thumbnail fixture"
OutFile "${BUILD}.exe"
InstallDir "$EXEDIR"
!addincludedir "${SCRIPTS}"
!include "MUI2.nsh"
!include "FileFunc.nsh"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!include "openplayer-media-shell.nsh"
!include "openplayer-hash.nsh"
!include /CHARSET=UTF8 "openplayer-thumbnails.nsh"
Section /o "Thumbnails" SEC_THUMBNAILS
  Call InstallThumbnailProvider
SectionEnd
Section -After
  ${IfNot} ${SectionIsSelected} ${SEC_THUMBNAILS}
    Call RemoveThumbnailProvider
  ${EndIf}
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd
Section "Uninstall"
  SetRegView 64
  Call un.RemoveThumbnailProvider
SectionEnd
Function .onInit
  SetRegView 64
  !insertmacro OP_SELECT_THUMBNAILS
  ${GetParameters} $0
  ${GetOptions} $0 "/enable" $1
  ${IfNot} ${Errors}
    !insertmacro SelectSection ${SEC_THUMBNAILS}
  ${EndIf}
  ${GetOptions} $0 "/disable" $1
  ${IfNot} ${Errors}
    !insertmacro UnselectSection ${SEC_THUMBNAILS}
  ${EndIf}
FunctionEnd
'@ | Set-Content -LiteralPath "$dir\fixture.nsi" -Encoding ascii
    foreach ($version in 'old', 'new') {
        $file = "$dir\$version.bin"
        Set-Content -LiteralPath $file -Value $version -Encoding ascii
        $hash = (Get-FileHash $file).Hash
        $arguments = @("/DOP_THUMBNAIL_FIXTURE=Software\$name", "/DSCRIPTS=$PSScriptRoot", "/DBUILD=$version",
            "/DTHUMBNAIL_DLL=$file", "/DTHUMBNAIL_SHA256=$hash", "/DTHUMBNAIL_ID=$($hash.Substring(0,16))")
        & $Makensis /V2 @arguments "$dir\fixture.nsi"
        if ($LASTEXITCODE) { throw 'NSIS test compilation failed' }
    }
    Invoke-Fixture old
    if ((Test-Path $key) -or (Test-Path "$dir\thumbnails")) { throw 'Component should be opt-in' }
    Set-Handler mp4 $fallback
    Set-Handler m4v $other
    Invoke-Fixture old '/enable'
    Assert-Handler mp4 $provider
    Assert-Handler m4v $other
    Assert-Handler mov $provider
    Assert-Handler mkv $provider
    Assert-Handler webm $provider
    $old = (Get-Item $class).GetValue('')
    $lock = [IO.File]::OpenRead($old)
    try {
        Invoke-Fixture old
        Set-Handler mov $other
        Invoke-Fixture new
        $new = (Get-Item $class).GetValue('')
        if ($old -eq $new -or (Get-FileHash $new).Hash -ne $hash) { throw 'Side-by-side upgrade failed' }
        Assert-Handler mov $other
    } finally { $lock.Dispose() }
    Invoke-Fixture new '/disable'
    Assert-Removed
    Invoke-Fixture old '/enable'
    New-ItemProperty -Path $key -Name NoUserCOM -PropertyType DWord -Value 1 | Out-Null
    Invoke-Fixture new
    Assert-Removed
    Invoke-Fixture new '/enable'
    Assert-Removed
    Remove-ItemProperty -Path $key -Name NoUserCOM
    Invoke-Fixture old '/enable'
    Invoke-Fixture uninstall "_?=$dir"
    Assert-Removed
    Write-Output 'Verified opt-in, silent upgrades with a locked DLL, handler preservation, deselection and uninstall.'
} finally {
    if ((Split-Path $key -Leaf) -eq $name -and (Test-Path -LiteralPath $key)) {
        Remove-Item -LiteralPath $key -Recurse -Force
    }
    if ((Test-Path -LiteralPath $dir) -and (Resolve-Path -LiteralPath $dir).Path -eq $dir) {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}
