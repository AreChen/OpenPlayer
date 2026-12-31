# Page lifetime and the execution thread belong to NSIS. The plug-in skins
# the existing dialog. /S never calls these callbacks or extracts the UI.
!include "nsDialogs.nsh"
!include "WordFunc.nsh"

Var SetupKind
Var SetupPrevious
Var SetupSmallIcon
Var SetupLargeIcon

# MUI_ICON and MUI_UNICON brand the two executables. A custom borderless
# dialog can still report no icon for the taskbar, caption or Alt+Tab.
# Extract once from this running image, including the temporary uninstaller.
!macro SetupWindowIcons Prefix EndCallback
Function ${Prefix}SetupWindowIcons
  System::Call 'shell32::ExtractIconExW(w "$EXEPATH", i 0, *p .r6, *p .r7, i 1) i.r5'
  ${If} $5 > 0
    StrCpy $SetupLargeIcon $6
    StrCpy $SetupSmallIcon $7
    SendMessage $HWNDPARENT ${WM_SETICON} 1 $SetupLargeIcon
    SendMessage $HWNDPARENT ${WM_SETICON} 0 $SetupSmallIcon
  ${EndIf}
FunctionEnd

Function ${EndCallback}
  ${If} $SetupLargeIcon != ""
    SendMessage $HWNDPARENT ${WM_SETICON} 1 0
    SendMessage $HWNDPARENT ${WM_SETICON} 0 0
    System::Call 'user32::DestroyIcon(p $SetupLargeIcon)'
    System::Call 'user32::DestroyIcon(p $SetupSmallIcon)'
  ${EndIf}
FunctionEnd
!macroend
!insertmacro SetupWindowIcons "" .onGUIEnd
!insertmacro SetupWindowIcons "un." un.onGUIEnd

!macro SetupSkin
  StrCpy $R3 "${PRODUCT_VERSION}  ·  Windows x64  ·  $(SetupScope)"
  ${If} $SetupPrevious != ""
  ${AndIf} $SetupPrevious != "${PRODUCT_VERSION}"
    StrCpy $R3 "$SetupPrevious  →  $R3"
  ${EndIf}
  StrCpy $R8 "$(SetupCancel)"
  StrCpy $2 "$(SetupMinimize)"
  StrCpy $3 "$(SetupClose)"
  StrCpy $4 ""
  StrCpy $5 $LANGUAGE
  # Keep the operation palette across progress, error and finish pages.
  StrCpy $6 $SetupKind
  StrCpy $7 "$(SetupOn)"
  StrCpy $8 "$(SetupOff)"
  StrCpy $9 ""
  openplayer_setup::Skin /NOUNLOAD
  ${If} $4 != "ready"
    MessageBox MB_ICONSTOP|MB_OK "$(^CantWrite)OpenPlayer Setup" /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
!macroend

# Only the interactive wizard checks for a manual upgrade. Never infer
# /UPDATE, Lite eligibility or permission to relaunch from a registry entry.
Function SetupDetect
  StrCpy $SetupKind "setup"
  ReadRegStr $6 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $IsUpdate == 1
  ${OrIf} $6 == $INSTDIR
    ${If} ${FileExists} "$INSTDIR\openplayer-desktop.exe"
      ReadRegStr $SetupPrevious HKCU "${UNINSTALL_KEY}" "DisplayVersion"
      StrCpy $SetupKind "update"
      ${If} $SetupPrevious != ""
        ${VersionCompare} "$SetupPrevious" "${PRODUCT_VERSION}" $6
        ${If} $6 == 0
          StrCpy $SetupKind "reinstall"
        ${ElseIf} $6 == 1
          StrCpy $SetupKind "downgrade"
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

Function SetupOptions
  Call SetupDetect
  nsDialogs::Create 1018
  Pop $R1
  StrCpy $R0 "setup"
  StrCpy $R2 "$(SetupTitle)"
  StrCpy $R4 "$(SetupFolder)"
  StrCpy $R5 "$(SetupChange)"
  StrCpy $R6 "$(SetupThumbnails)"
  StrCpy $R7 "$(SetupPreserve)"
  StrCpy $R9 "$(SetupInstall)"
  StrCpy $0 0
  ${If} $SetupKind != "setup"
    StrCpy $R0 "update"
    StrCpy $R2 "$(OpenPlayerUpdateTitle)"
    StrCpy $1 "$(OpenPlayerUpdateText)"
    StrCpy $R9 "$(SetupUpgrade)"
    ${If} $SetupKind == "reinstall"
      StrCpy $R2 "$(SetupReinstallTitle)"
      StrCpy $R9 "$(SetupReinstall)"
    ${ElseIf} $SetupKind == "downgrade"
      StrCpy $R2 "$(SetupDowngradeTitle)"
      StrCpy $1 "$(SetupDowngradeText)"
      StrCpy $R9 "$(SetupDowngrade)"
    ${EndIf}
  ${EndIf}
  ${If} $IsUpdate == 1
    # Keep existing component choices during in-app updates.
    StrCpy $0 "hidden"
  ${ElseIf} $ThumbnailUnavailable != ""
    StrCpy $0 "disabled"
    StrCpy $R6 "$(SetupSystem)"
    StrCpy $R7 "$ThumbnailUnavailable"
  ${ElseIf} ${SectionIsSelected} ${SEC_THUMBNAILS}
    StrCpy $0 1
  ${EndIf}
  !insertmacro SetupSkin
  nsDialogs::Show
FunctionEnd

Function SetupApply
  # The hidden NSIS default button cannot confirm a rollback.
  ${If} $SetupKind == "downgrade"
  ${AndIf} $9 != "confirmed"
    Abort
  ${EndIf}
  StrCpy $9 ""
  # The custom directory picker does not have NSIS's directory-page checks.
  # Check write access before closing a running player or extracting files.
  ClearErrors
  CreateDirectory "$INSTDIR"
  ${IfNot} ${Errors}
    GetTempFileName $5 "$INSTDIR"
    ${IfNot} ${Errors}
      Delete "$5"
    ${EndIf}
  ${EndIf}
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION|MB_OK "$(^CantWrite)$INSTDIR"
    Abort
  ${EndIf}
  ${If} $IsUpdate != 1
  ${AndIf} $ThumbnailUnavailable == ""
    ${If} $R7 == 1
      !insertmacro SelectSection ${SEC_THUMBNAILS}
    ${Else}
      !insertmacro UnselectSection ${SEC_THUMBNAILS}
    ${EndIf}
  ${EndIf}
FunctionEnd

!macro SetupProgressPage Prefix
  SetAutoClose true
  StrCpy $R0 "progress"
  StrCpy $R1 $mui.InstFilesPage
  StrCpy $R4 "OpenPlayer"
  StrCpy $R5 "$(MUI_${Prefix}TEXT_ABORT_TITLE)"
  StrCpy $R6 "$(MUI_${Prefix}TEXT_ABORT_SUBTITLE)"
  StrCpy $R9 "$(SetupClose)"
  !insertmacro SetupSkin
!macroend

Function SetupProgress
  StrCpy $R2 "$(SetupInstalling)"
  ${If} $SetupKind == "update"
    StrCpy $R2 "$(SetupUpdating)"
  ${ElseIf} $SetupKind == "reinstall"
    StrCpy $R2 "$(SetupReinstalling)"
  ${ElseIf} $SetupKind == "downgrade"
    StrCpy $R2 "$(SetupDowngrading)"
  ${EndIf}
  !insertmacro SetupProgressPage ""
FunctionEnd

Function SetupFinished
  nsDialogs::Create 1018
  Pop $R1
  StrCpy $R0 "done"
  StrCpy $R2 "$(SetupReady)"
  ${If} $SetupKind == "update"
    StrCpy $R2 "$(SetupUpdated)"
  ${ElseIf} $SetupKind == "reinstall"
    StrCpy $R2 "$(SetupReinstalled)"
  ${ElseIf} $SetupKind == "downgrade"
    StrCpy $R2 "$(SetupDowngraded)"
  ${EndIf}
  StrCpy $0 1
  StrCpy $R6 "$(OpenPlayerFinishLaunch)"
  StrCpy $R7 "$(OpenPlayerFinishDefault)"
  StrCpy $R9 "$(SetupDone)"
  !insertmacro SetupSkin
  nsDialogs::Show
FunctionEnd

Function SetupExit
  ${If} $R7 == 1
    SetOutPath "$INSTDIR"
    Exec '"$INSTDIR\openplayer-desktop.exe"'
  ${EndIf}
  ${If} $R8 == 1
    Call OpenDefaultPlayerSettings
  ${EndIf}
FunctionEnd

Function un.SetupConfirm
  StrCpy $SetupKind "uninstall"
  nsDialogs::Create 1018
  Pop $R1
  StrCpy $R0 "uninstall"
  StrCpy $R2 "$(SetupUninstallTitle)"
  StrCpy $R6 "$(SetupUninstallText)"
  StrCpy $R7 "$(SetupKeepData)"
  StrCpy $R9 "$(SetupUninstall)"
  !insertmacro SetupSkin
  nsDialogs::Show
FunctionEnd

Function un.SetupAllow
  # Ignore a stray default IDOK from the hidden NSIS shell. Only the
  # visible uninstall button may advance the interactive confirmation.
  ${If} $9 != "confirmed"
    Abort
  ${EndIf}
FunctionEnd

Function un.SetupProgress
  StrCpy $R2 "$(SetupUninstalling)"
  !insertmacro SetupProgressPage "UN"
FunctionEnd

Function un.SetupFinished
  nsDialogs::Create 1018
  Pop $R1
  StrCpy $R0 "removed"
  StrCpy $R2 "$(SetupUninstalled)"
  StrCpy $R6 "$(SetupKeptData)"
  StrCpy $R9 "$(SetupDone)"
  !insertmacro SetupSkin
  nsDialogs::Show
FunctionEnd
