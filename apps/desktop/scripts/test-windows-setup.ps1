#requires -Version 7.0
# Exercise the built Unicode NSIS plugin without invoking the real installer.
# All actions are addressed to controls in the fixture's own nsDialogs page.
[CmdletBinding()]
param(
    [string]$Makensis,
    [string]$PluginDir = 'target/windows-setup/i686-pc-windows-msvc/release'
)
$ErrorActionPreference = 'Stop'
if (!$Makensis) {
    $Makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
    if (!$Makensis) { $Makensis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
}
$dll = Get-Item -LiteralPath "$PluginDir/openplayer_setup.dll"
$work = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "OpenPlayer-setup-$([guid]::NewGuid())")
try {
    $installer = Get-Content -Raw -LiteralPath "$PSScriptRoot/openplayer-windows.nsi"
    $start = $installer.IndexOf('!define MUI_ICON ')
    $end = $installer.IndexOf('!ifdef LITE_UPDATE', $start)
    if ($start -lt 0 -or $end -le $start) { throw 'Check setup page declarations.' }
    $pages = $installer.Substring($start, $end - $start)
    $skin = Get-Content -Raw -LiteralPath "$PSScriptRoot/openplayer-setup.nsh"
    # Simulate a registered application entirely inside the disposable directory.
    $skin = $skin -replace 'ReadRegStr (\$\w+) HKCU "\$\{UNINSTALL_KEY\}"','ReadINIStr $1 "$$EXEDIR\profile.ini" "test"'
    # Queue button clicks before entering the real page's message loop.
    $skin = $skin.Replace('nsDialogs::Show', "!insertmacro DrivePage`n  nsDialogs::Show")
    $fixture = @'
Unicode true
ManifestDPIAware true
RequestExecutionLevel user
!addplugindir /x86-unicode "${SETUP_PLUGIN_DIR}"
!addincludedir "${SCRIPTS}"
!include "MUI2.nsh"
!include "FileFunc.nsh"
!define PRODUCT_VERSION "1.0.0"
Name "OpenPlayer setup UI test"
OutFile "check.exe"
InstallDir "$EXEDIR\test"
Var IsUpdate
Var ThumbnailUnavailable
Var CaseName
@@PAGES@@

!macro TestInit
  ${GetParameters} $0
  ${GetOptions} $0 "/LANG=" $1
  StrCpy $LANGUAGE $1
  ${GetOptions} $0 "/CASE=" $CaseName
!macroend

Function un.onInit
  !insertmacro TestInit
FunctionEnd

Function .onInit
  !insertmacro TestInit
  StrCpy $INSTDIR "$EXEDIR\test"
  WriteINIStr "$EXEDIR\profile.ini" "test" "InstallLocation" "$INSTDIR"
  WriteINIStr "$EXEDIR\profile.ini" "test" "DisplayVersion" "0.9.9"
  ${If} $CaseName == "update"
  ${OrIf} $CaseName == "update-silent"
    StrCpy $IsUpdate 1
  ${ElseIf} $CaseName == "system"
    StrCpy $ThumbnailUnavailable "$(SetupSystemHelp)"
  ${ElseIf} $CaseName == "reinstall"
    WriteINIStr "$EXEDIR\profile.ini" "test" "DisplayVersion" "${PRODUCT_VERSION}"
  ${ElseIf} $CaseName == "downgrade"
  ${OrIf} $CaseName == "downgrade-cancel"
    WriteINIStr "$EXEDIR\profile.ini" "test" "DisplayVersion" "1.0.1"
  ${EndIf}
  ${If} $IsUpdate == 1
  ${OrIf} $CaseName == "manual"
  ${OrIf} $CaseName == "reinstall"
  ${OrIf} $CaseName == "downgrade"
  ${OrIf} $CaseName == "downgrade-cancel"
    StrCpy $INSTDIR "$EXEDIR\registered"
    WriteINIStr "$EXEDIR\profile.ini" "test" "InstallLocation" "$INSTDIR"
    CreateDirectory "$INSTDIR"
    FileOpen $5 "$INSTDIR\openplayer-desktop.exe" w
    FileClose $5
  ${EndIf}
FunctionEnd

!macro Click Id
  GetDlgItem $6 $R1 ${Id}
  ${If} $6 == 0
    SetErrorLevel 32
    Quit
  ${EndIf}
  SendMessage $6 0x00F5 0 0 ; BM_CLICK
!macroend

!macro CheckSwitch Id Label State
  GetDlgItem $6 $R1 ${Id}
  System::Call 'user32::GetWindowTextW(p r6, w .r5, i ${NSIS_MAX_STRLEN}) i'
  ${If} $5 != "$(${Label}), $(${State})"
    SetErrorLevel 39
    Quit
  ${EndIf}
!macroend

!macro DrivePage
  SendMessage $HWNDPARENT ${WM_GETICON} 0 0 $6
  SendMessage $HWNDPARENT ${WM_GETICON} 1 0 $7
  ${If} $6 == 0
  ${OrIf} $7 == 0
  ${OrIf} $6 != $SetupSmallIcon
  ${OrIf} $7 != $SetupLargeIcon
    SetErrorLevel 42
    Quit
  ${EndIf}
  ${If} $R0 == "done"
    ${If} $CaseName == "downgrade"
    ${AndIf} $R2 != "$(SetupDowngraded)"
      SetErrorLevel 40
      Quit
    ${EndIf}
    !insertmacro CheckSwitch 204 OpenPlayerFinishLaunch SetupOn
    !insertmacro CheckSwitch 205 OpenPlayerFinishDefault SetupOff
    !insertmacro Click 204 ; clear launch
    !insertmacro Click 205 ; request default apps
    !insertmacro CheckSwitch 204 OpenPlayerFinishLaunch SetupOff
    !insertmacro CheckSwitch 205 OpenPlayerFinishDefault SetupOn
  ${ElseIf} $R0 == "removed"
    FileOpen $5 "$EXEDIR\$LANGUAGE-$CaseName-done" w
    FileWrite $5 "removed"
    FileClose $5
  ${ElseIf} $R0 == "uninstall"
    ${If} $9 == "confirmed"
      SetErrorLevel 34
      Quit
    ${EndIf}
  ${ElseIf} $CaseName == "downgrade"
  ${OrIf} $CaseName == "downgrade-cancel"
    ${If} $R2 != "$(SetupDowngradeTitle)"
    ${OrIf} $R9 != "$(SetupDowngrade)"
    ${OrIf} $1 != "$(SetupDowngradeText)"
    ${OrIf} $R3 != "1.0.1  →  ${PRODUCT_VERSION}  ·  Windows x64  ·  $(SetupScope)"
    ${OrIf} $9 == "confirmed"
      SetErrorLevel 41
      Quit
    ${EndIf}
  ${ElseIf} $CaseName == "manual"
  ${OrIf} $CaseName == "reinstall"
    ${If} $R0 != "update"
      SetErrorLevel 34
      Quit
    ${EndIf}
    ${If} $CaseName == "manual"
    ${AndIf} $R9 != "$(SetupUpgrade)"
      SetErrorLevel 35
      Quit
    ${EndIf}
    ${If} $CaseName == "reinstall"
    ${AndIf} $R9 != "$(SetupReinstall)"
      SetErrorLevel 36
      Quit
    ${EndIf}
    !insertmacro Click 204
  ${ElseIf} $CaseName == "update"
    GetDlgItem $6 $R1 204
    ${If} $6 != 0
    ${OrIf} $R9 != "$(SetupUpgrade)"
      SetErrorLevel 37
      Quit
    ${EndIf}
  ${ElseIf} $CaseName == "setup"
    ${If} $R0 != "setup"
      SetErrorLevel 38
      Quit
    ${EndIf}
    !insertmacro CheckSwitch 204 SetupThumbnails SetupOff
    !insertmacro Click 204
    !insertmacro CheckSwitch 204 SetupThumbnails SetupOn
  ${ElseIf} $CaseName == "system"
    GetDlgItem $6 $R1 204
    System::Call 'user32::IsWindowEnabled(p r6)i.r5'
    ${If} $6 == 0
    ${OrIf} $5 != 0
      SetErrorLevel 33
      Quit
    ${EndIf}
  ${EndIf}
  ${If} $CaseName == "cancel"
  ${OrIf} $CaseName == "downgrade-cancel"
  ${OrIf} $CaseName == "un-cancel"
    !insertmacro Click 206
  ${Else}
    !insertmacro Click 207
  ${EndIf}
!macroend

Function OpenDefaultPlayerSettings
  FileOpen $5 "$EXEDIR\$LANGUAGE-$CaseName-done" w
  FileWrite $5 "$R7,$R8"
  FileClose $5
FunctionEnd

Section Main
  FileOpen $5 "$EXEDIR\$LANGUAGE-$CaseName-install" w
  FileClose $5
  WriteUninstaller "$EXEDIR\remove.exe"
  Sleep 180
SectionEnd
Section "Uninstall"
  FileOpen $5 "$EXEDIR\$LANGUAGE-$CaseName-remove" w
  FileClose $5
  Sleep 180
SectionEnd
Section /o Thumbnails SEC_THUMBNAILS
  FileOpen $5 "$EXEDIR\$LANGUAGE-$CaseName-selected" w
  FileClose $5
SectionEnd
@@SKIN@@
'@
    $fixture.Replace('@@PAGES@@', $pages).Replace('@@SKIN@@', $skin) |
        Set-Content -LiteralPath "$work/check.nsi" -Encoding utf8BOM
    $icon = (Get-Item -LiteralPath "$PSScriptRoot/../native/icons/icon.ico").FullName
    & $Makensis /V2 "/DSCRIPTS=$PSScriptRoot" "/DAPP_ICON=$icon" "/DSETUP_PLUGIN_DIR=$($dll.DirectoryName)" "$work/check.nsi"
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile wizard fixture' }

    function Test-SetupPage([int]$Locale, [string]$Case) {
        $remove = $Case.StartsWith('un-')
        $file = if ($remove) { 'remove.exe' } else { 'check.exe' }
        $options = "/LANG=$Locale /CASE=$Case"
        if ($Case.EndsWith('-silent')) { $options = "/S $options" }
        if ($remove) { $options += " _?=$work" }
        $process = Start-Process -FilePath "$work/$file" -WindowStyle Hidden -PassThru -ArgumentList $options
        if (!$process.WaitForExit(10000)) {
            $process.Kill()
            $process.WaitForExit()
            throw "Setup stalled for $Locale $Case"
        }
        $expected = [int]$Case.EndsWith('cancel')
        if ($process.ExitCode -ne $expected) { throw "Unexpected exit $($process.ExitCode) for $Locale $Case" }
        $prefix = "$work/$Locale-$Case"
        if ($remove) {
            if ((Test-Path -LiteralPath "$prefix-remove") -eq $Case.EndsWith('cancel')) { throw "Uninstall gate failed for $Locale $Case" }
            if ((Test-Path -LiteralPath "$prefix-done") -ne ($Case -eq 'un-confirm')) { throw "Uninstall completion failed for $Locale $Case" }
        } else {
            if ((Test-Path -LiteralPath "$prefix-install") -eq $Case.EndsWith('cancel')) { throw "Install gate failed for $Locale $Case" }
            if ((Test-Path -LiteralPath "$prefix-selected") -ne ($Case -in 'setup','manual','reinstall')) { throw "Thumbnail selection failed for $Locale $Case" }
            if ($Case -in 'cancel','downgrade-cancel','update-silent') {
                if (Test-Path -LiteralPath "$prefix-done") { throw "Unexpected finish action for $Locale $Case" }
            } elseif ((Get-Content -Raw -LiteralPath "$prefix-done") -ne '0,1') { throw "Finish options failed for $Locale $Case" }
        }
    }
    foreach ($locale in 1033,2052,1028,1041,1042,1034,1046,1036,1031) {
        foreach ($case in 'setup','manual','downgrade','un-confirm') { Test-SetupPage $locale $case }
    }
    foreach ($case in 'cancel','system','update','update-silent','reinstall','downgrade-cancel','un-cancel','un-silent') { Test-SetupPage 2052 $case }
    Write-Host 'Verified nine locales, accessible switches, upgrade, reinstall, downgrade, cancel, finish actions and interactive/silent uninstall.'
} finally {
    if ($work.Parent.FullName -eq [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) -and
        $work.Name -match '^OpenPlayer-setup-[a-f0-9-]{36}$') {
        Remove-Item -LiteralPath $work.FullName -Recurse -Force
    }
}
