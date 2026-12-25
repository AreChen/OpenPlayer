Unicode true
!include "MUI2.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"
!include "openplayer-media-shell.nsh"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPlayer"
!define CAPABILITIES "Software\OpenPlayer\Capabilities"
!define MEDIA_CLASS "OpenPlayer.Media"
!define REGISTERED_APP_NAME "OpenPlayer"

Name "OpenPlayer"
OutFile "${INSTALLER}"
InstallDir "$LOCALAPPDATA\Programs\OpenPlayer"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
# Allow extraction to seek past a skipped libmpv without decompressing it.
SetCompressor lzma
# 32 MiB recovers most of the compression gain without a 64 MiB decoder buffer.
SetCompressorDictSize 32
VIProductVersion "${PRODUCT_VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "OpenPlayer"
VIAddVersionKey /LANG=1033 "ProductVersion" "${PRODUCT_VERSION}"
VIAddVersionKey /LANG=1033 "FileVersion" "${PRODUCT_VERSION}"
VIAddVersionKey /LANG=1033 "FileDescription" "OpenPlayer setup"
VIAddVersionKey /LANG=1033 "LegalCopyright" "OpenPlayer contributors"

Var IsUpdate
Var SetupMutex
Var ReuseMpv

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipRegularInstallWelcome
!define MUI_WELCOMEPAGE_TITLE "$(OpenPlayerUpdateTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(OpenPlayerUpdateText)"
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipUpdateOptions
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipUpdateOptions
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\openplayer-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(OpenPlayerFinishLaunch)"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(OpenPlayerFinishDefault)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OpenDefaultPlayerSettings
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!include /CHARSET=UTF8 "openplayer-locales.nsh"

LangString OpenPlayerFinishLaunch ${LANG_ENGLISH} "Launch OpenPlayer now"
LangString OpenPlayerFinishLaunch ${LANG_SIMPCHINESE} "立即打开 OpenPlayer"
LangString OpenPlayerFinishDefault ${LANG_ENGLISH} "Choose default apps in Windows Settings"
LangString OpenPlayerFinishDefault ${LANG_SIMPCHINESE} "打开 Windows 默认应用设置"
LangString OpenPlayerComponent ${LANG_ENGLISH} "OpenPlayer with the built-in media browser."
LangString OpenPlayerComponent ${LANG_SIMPCHINESE} "OpenPlayer 播放器和内置媒体浏览器。"
LangString OpenPlayerThumbnails ${LANG_ENGLISH} "File Explorer thumbnails"
LangString OpenPlayerThumbnails ${LANG_SIMPCHINESE} "Windows 文件资源管理器缩略图"
LangString OpenPlayerThumbnailsMissing ${LANG_ENGLISH} "File Explorer thumbnails (requires Media Feature Pack)"
LangString OpenPlayerThumbnailsMissing ${LANG_SIMPCHINESE} "资源管理器缩略图（需要媒体功能包）"
LangString OpenPlayerThumbnailsDescription ${LANG_ENGLISH} "Pick a clearer frame for MP4, M4V, MOV, MKV and WebM using Windows codecs. Keeps third-party providers and default apps."
LangString OpenPlayerThumbnailsDescription ${LANG_SIMPCHINESE} "使用 Windows 解码器为 MP4、M4V、MOV、MKV 和 WebM 选取清晰画面。保留第三方缩略图提供程序和默认应用。"
LangString OpenPlayerUpdateTitle ${LANG_ENGLISH} "Update OpenPlayer"
LangString OpenPlayerUpdateTitle ${LANG_SIMPCHINESE} "更新 OpenPlayer"
LangString OpenPlayerUpdateText ${LANG_ENGLISH} "Continue to install OpenPlayer ${PRODUCT_VERSION}. Setup will close the running player and keep your settings, playback history and favorites."
LangString OpenPlayerUpdateText ${LANG_SIMPCHINESE} "继续安装 OpenPlayer ${PRODUCT_VERSION}。安装程序会关闭正在运行的播放器，并保留设置、播放历史和收藏。"
LangString OpenPlayerUpdateNotInstalled ${LANG_ENGLISH} "Setup could not find the existing OpenPlayer installation."
LangString OpenPlayerUpdateNotInstalled ${LANG_SIMPCHINESE} "安装程序找不到现有的 OpenPlayer 安装。"
LangString OpenPlayerSetupRunning ${LANG_ENGLISH} "Close the other OpenPlayer Setup window and try again."
LangString OpenPlayerSetupRunning ${LANG_SIMPCHINESE} "请关闭另一个 OpenPlayer 安装程序窗口，然后重试。"

!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_ENGLISH} "This file is for in-app updates. Download the full OpenPlayer setup for a manual installation."
LangString OpenPlayerLiteOnly ${LANG_SIMPCHINESE} "此文件仅供应用内升级。手动安装请下载 OpenPlayer 完整安装包。"
!else
LangString OpenPlayerMpvError ${LANG_ENGLISH} "Could not unpack or verify libmpv. Check available space and run setup again."
LangString OpenPlayerMpvError ${LANG_SIMPCHINESE} "无法解压或校验 libmpv。请检查磁盘空间后重新安装。"
!endif
!include /CHARSET=UTF8 "openplayer-process.nsh"
!include "openplayer-hash.nsh"
!include "openplayer-mpv.nsh"
!include /CHARSET=UTF8 "openplayer-mcp.nsh"
!include /CHARSET=UTF8 "openplayer-thumbnails.nsh"
!include /CHARSET=UTF8 "openplayer-plugin-shell.nsh"
!insertmacro OpenPlayerProcessFunctions "" 0x40000000
!insertmacro OpenPlayerProcessFunctions "un." 0x40010000

!macro BeginOpenPlayerSetup
  # Retain the mutex until this process exits so two setup windows cannot replace the same files.
  System::Call 'kernel32::SetLastError(i 0)'
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\OpenPlayerSetup")p.r0 ?e'
  Pop $1
  StrCpy $SetupMutex $0
  ${If} $SetupMutex == 0
  ${OrIf} $1 == 183
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(OpenPlayerSetupRunning)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
!macroend

Function .onInit
  !insertmacro BeginOpenPlayerSetup
  SetShellVarContext current
  SetRegView 64
  Call SelectInstalledComponents
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate 1
    ReadRegStr $INSTDIR HKCU "${UNINSTALL_KEY}" "InstallLocation"
    ${If} $INSTDIR != ""
      IfFileExists "$INSTDIR\openplayer-desktop.exe" update_target_found
    ${EndIf}
    MessageBox MB_OK|MB_ICONSTOP "$(OpenPlayerUpdateNotInstalled)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
update_target_found:
!ifdef LITE_UPDATE
  # Reject standalone execution and runtime drift before asking the player to exit.
  ${If} $IsUpdate != 1
    MessageBox MB_OK|MB_ICONSTOP "$(OpenPlayerLiteOnly)" /SD IDOK
    SetErrorLevel 23
    Abort
  ${EndIf}
  Call CheckBundledMpv
  ${If} $ReuseMpv != 1
    SetErrorLevel 23
    Abort
  ${EndIf}
!endif
FunctionEnd

# Relaunch only after a successful, explicitly requested in-app update.
Function .onInstSuccess
  ${If} $IsUpdate == 1
  ${AndIf} ${Silent}
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/RELAUNCH" $1
    ${IfNot} ${Errors}
      SetOutPath "$INSTDIR"
      Exec '"$INSTDIR\openplayer-desktop.exe"'
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro BeginOpenPlayerSetup
FunctionEnd

Function SkipRegularInstallWelcome
  ${If} $IsUpdate != 1
    Abort
  ${EndIf}
FunctionEnd

Function SkipUpdateOptions
  ${If} $IsUpdate == 1
    Abort
  ${EndIf}
FunctionEnd

Function OpenDefaultPlayerSettings
  ${If} ${AtLeastBuild} 22000
    ClearErrors
    ExecShell "open" "ms-settings:defaultapps?registeredAppUser=${REGISTERED_APP_NAME}"
    ${IfNot} ${Errors}
      Return
    ${EndIf}
  ${EndIf}
  ExecShell "open" "ms-settings:defaultapps"
FunctionEnd

!macro RegisterMediaExtension EXT
  WriteRegStr HKCU "${CAPABILITIES}\FileAssociations" ".${EXT}" "${MEDIA_CLASS}"
  WriteRegStr HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${MEDIA_CLASS}" ""
  StrCpy $0 "Software\Classes\SystemFileAssociations\.${EXT}\shell\OpenPlayer.Play"
  Call UpdatePlayVerb
!macroend
!macro UnregisterMediaExtension EXT
  DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "${MEDIA_CLASS}"
  DeleteRegKey /ifempty HKCU "Software\Classes\.${EXT}\OpenWithProgids"
  StrCpy $0 "Software\Classes\SystemFileAssociations\.${EXT}\shell\OpenPlayer.Play"
  Call un.RemovePlayVerb
!macroend
!include "${MEDIA_ASSOCIATIONS}"

# Only maintain an existing, opted-in command whose owner marker still
# matches the command line. A separate or modified verb is left alone.
Function UpdatePlayVerb
  ReadRegStr $1 HKCU "$0" "OpenPlayerPath"
  ${If} $1 != ""
    ReadRegStr $2 HKCU "$0\command" ""
    ${If} $2 == '"$1" "%1"'
    ${AndIf} $1 != "$INSTDIR\openplayer-desktop.exe"
      WriteRegStr HKCU "$0\command" "" '"$INSTDIR\openplayer-desktop.exe" "%1"'
      WriteRegStr HKCU "$0" "Icon" '"$INSTDIR\openplayer-desktop.exe",0'
      WriteRegStr HKCU "$0" "OpenPlayerPath" "$INSTDIR\openplayer-desktop.exe"
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

Function un.RemovePlayVerb
  ReadRegStr $1 HKCU "$0" "OpenPlayerPath"
  ${If} $1 == "$INSTDIR\openplayer-desktop.exe"
    ReadRegStr $2 HKCU "$0\command" ""
    ${If} $2 == '"$1" "%1"'
      DeleteRegKey HKCU "$0"
    ${EndIf}
  ${EndIf}
  ClearErrors
FunctionEnd

Section "OpenPlayer" SEC_PLAYER
  SectionIn RO
  SetShellVarContext current
  SetRegView 64
  Call EnsureOpenPlayerStopped
  Call InstallBundledMpv
  SetOutPath "$INSTDIR"
  Call InstallOpenPlayerMcp
  File /oname=openplayer-desktop.exe "${PLAYER_EXE}"
  SetOutPath "$INSTDIR\licenses"
!ifndef LITE_UPDATE
  File /oname=zstd-LICENSE.txt "${ZSTD_LICENSE}"
!endif
  File /oname=OpenPlayer-LICENSE.txt "${PLAYER_LICENSE}"
  File /oname=OpenPlayer-NOTICE.txt "${PLAYER_NOTICE}"
  File /oname=libmpv-LGPL-3.0.txt "${MPV_LGPL3}"
  File /oname=libmpv-LICENSE.LGPL "${MPV_LICENSE}"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  SetOverwrite off
  File /oname=openplayer-shortcut.ico "${APP_ICON}"
  SetOverwrite on
  CreateShortcut "$SMPROGRAMS\OpenPlayer.lnk" "$INSTDIR\openplayer-desktop.exe" "" "$INSTDIR\openplayer-shortcut.ico" 0
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "OpenPlayer"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\openplayer-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegStr HKCU "Software\Classes\${MEDIA_CLASS}" "" "OpenPlayer media file"
  WriteRegStr HKCU "Software\Classes\${MEDIA_CLASS}\DefaultIcon" "" "$INSTDIR\openplayer-desktop.exe,0"
  WriteRegStr HKCU "Software\Classes\${MEDIA_CLASS}\shell" "" "open"
  WriteRegStr HKCU "Software\Classes\${MEDIA_CLASS}\shell\open" "" "Open with OpenPlayer"
  WriteRegStr HKCU "Software\Classes\${MEDIA_CLASS}\shell\open\command" "" '"$INSTDIR\openplayer-desktop.exe" "%1"'
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationName" "${REGISTERED_APP_NAME}"
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationDescription" "OpenPlayer Media Player"
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationIcon" "$INSTDIR\openplayer-desktop.exe,0"
  WriteRegStr HKCU "Software\RegisteredApplications" "${REGISTERED_APP_NAME}" "${CAPABILITIES}"
  !insertmacro RegisterMediaExtensions
  Call InstallPluginPackage
SectionEnd

Section /o "$(OpenPlayerThumbnails)" SEC_THUMBNAILS
  Call InstallThumbnailProvider
SectionEnd

Section -ShellMetadata
  !insertmacro OP_REGISTER_MEDIA_SHELL_METADATA
  # Restore any original user override only after the system fallback runs.
  ${IfNot} ${SectionIsSelected} ${SEC_THUMBNAILS}
    Call RemoveThumbnailProvider
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Function SelectInstalledComponents
  # Windows N may be missing Media Foundation. Check the native x64 DLLs
  # even when the installer itself runs under WOW64.
!if ${NSIS_PTR_SIZE} <= 4
  StrCpy $0 "$WINDIR\Sysnative"
!else
  StrCpy $0 "$SYSDIR"
!endif
  ${IfNot} ${FileExists} "$0\mfplat.dll"
  ${OrIfNot} ${FileExists} "$0\mfreadwrite.dll"
    SectionSetFlags ${SEC_THUMBNAILS} ${SF_RO}
    SectionSetText ${SEC_THUMBNAILS} "$(OpenPlayerThumbnailsMissing)"
    Return
  ${EndIf}
  !insertmacro OP_SELECT_THUMBNAILS
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_PLAYER} "$(OpenPlayerComponent)"
  !insertmacro MUI_DESCRIPTION_TEXT ${SEC_THUMBNAILS} "$(OpenPlayerThumbnailsDescription)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  Call un.EnsureOpenPlayerStopped
  Call un.RemoveOpenPlayerMcp
  Call un.RemoveThumbnailProvider
  Call un.RemovePluginPackage
  Delete "$SMPROGRAMS\OpenPlayer.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "Software\RegisteredApplications" "${REGISTERED_APP_NAME}"
  DeleteRegKey HKCU "${CAPABILITIES}"
  DeleteRegKey HKCU "Software\Classes\${MEDIA_CLASS}"
  !insertmacro UnregisterMediaExtensions
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  Delete "$INSTDIR\licenses\OpenPlayer-LICENSE.txt"
  Delete "$INSTDIR\licenses\OpenPlayer-NOTICE.txt"
  Delete "$INSTDIR\licenses\libmpv-LGPL-3.0.txt"
  Delete "$INSTDIR\licenses\libmpv-LICENSE.LGPL"
  Delete "$INSTDIR\licenses\zstd-LICENSE.txt"
  RMDir "$INSTDIR\licenses"
  Delete "$INSTDIR\libmpv-2.dll"
  Delete "$INSTDIR\openplayer-shortcut.ico"
  Delete "$INSTDIR\openplayer-desktop.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
