# Reuse a runtime only if its entire contents match the bundled DLL.
Function CheckBundledMpv
  StrCpy $ReuseMpv 0
  StrCpy $0 "$INSTDIR\libmpv-2.dll"
  StrCpy $7 "${MPV_DLL_SIZE}"
  Call HashOpenPlayerFile
  StrCmp $6 "${MPV_DLL_SHA256}" 0 +2
    StrCpy $ReuseMpv 1
FunctionEnd

# Keep the archive in a separate, uncompressed NSIS block so upgrades can skip it.
Function InstallBundledMpv
  ${If} $ReuseMpv == 1
    Return
  ${EndIf}
!ifdef LITE_UPDATE
  # EnsureOpenPlayerStopped has just rechecked the installed runtime.
  SetErrorLevel 23
  Abort
!else
  CreateDirectory "$INSTDIR"
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File /oname=op-unpack.exe "${MPV_UNPACK}"
  SetCompress off
  File /oname=libmpv-2.dll.zst "${MPV_ZST}"
  SetCompress auto
  ClearErrors
  ExecWait '"$PLUGINSDIR\op-unpack.exe" "$PLUGINSDIR\libmpv-2.dll.zst" "$INSTDIR\libmpv-2.dll" "${MPV_DLL_SIZE}" "${MPV_DLL_SHA256}"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    MessageBox MB_OK|MB_ICONSTOP "$(OpenPlayerMpvError)" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
!endif
FunctionEnd
