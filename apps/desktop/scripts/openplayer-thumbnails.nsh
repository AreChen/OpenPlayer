# The fixture redirects the entire extension, COM and preference namespace.
!ifdef OP_THUMBNAIL_FIXTURE
  !define OP_CLASSES "${OP_THUMBNAIL_FIXTURE}\Classes"
  !define OP_THUMBNAILS "${OP_THUMBNAIL_FIXTURE}\Thumbnails"
!else
  !define OP_CLASSES "Software\Classes"
  !define OP_THUMBNAILS "Software\OpenPlayer\Thumbnails"
!endif
!define OP_THUMBNAIL_CLSID "{6ABD24EF-A294-4B3B-8A54-6A291BD183F2}"
!define OP_THUMBNAIL_CLASS "${OP_CLASSES}\CLSID\${OP_THUMBNAIL_CLSID}"
!define OP_THUMBNAIL_FILE "openplayer_thumbnail-${THUMBNAIL_ID}.dll"

LangString ThumbnailInstallFailed ${LANG_ENGLISH} "Could not install the File Explorer thumbnail provider. Retry or run setup without this component."
LangString ThumbnailInstallFailed ${LANG_SIMPCHINESE} "无法安装文件资源管理器缩略图组件。请重试或取消勾选此组件后重新安装。"

!macro OP_SELECT_THUMBNAILS
  ReadRegDWORD $0 HKCU "${OP_THUMBNAILS}" "Enabled"
  ${If} $0 == 1
    !insertmacro SelectSection ${SEC_THUMBNAILS}
  ${EndIf}
!macroend

!macro OP_THUMBNAIL_FORMATS Action
  !insertmacro ${Action} "mp4"
  !insertmacro ${Action} "m4v"
  !insertmacro ${Action} "mov"
  !insertmacro ${Action} "mkv"
  !insertmacro ${Action} "webm"
!macroend

!macro OP_CLAIM_THUMBNAIL EXT
  !define Handler ".${EXT}\ShellEx\${OP_THUMBNAIL_HANDLER_GUID}"
  # Never override other providers, including ones installed for all users.
!ifdef OP_THUMBNAIL_FIXTURE
  ReadRegStr $0 HKCU "${OP_CLASSES}\${Handler}" ""
!else
  ReadRegStr $0 HKCR "${Handler}" ""
!endif
  ${If} $0 == ""
  ${OrIf} $0 == "${OP_PROPERTY_THUMBNAIL_HANDLER_CLSID}"
    # Save only the per-user override. Deleting it must reveal HKLM again.
    ReadRegStr $0 HKCU "${OP_CLASSES}\${Handler}" ""
    ClearErrors
    WriteRegStr HKCU "${OP_THUMBNAILS}\Previous" "${EXT}" "$0"
    ${IfNot} ${Errors}
      WriteRegStr HKCU "${OP_CLASSES}\${Handler}" "" "${OP_THUMBNAIL_CLSID}"
    ${EndIf}
  ${EndIf}
  !undef Handler
!macroend

!macro OP_RELEASE_THUMBNAIL EXT
  !define Handler "${OP_CLASSES}\.${EXT}\ShellEx\${OP_THUMBNAIL_HANDLER_GUID}"
  ReadRegStr $0 HKCU "${Handler}" ""
  ${If} $0 == "${OP_THUMBNAIL_CLSID}"
    ReadRegStr $0 HKCU "${OP_THUMBNAILS}\Previous" "${EXT}"
    ${If} $0 == "${OP_PROPERTY_THUMBNAIL_HANDLER_CLSID}"
      WriteRegStr HKCU "${Handler}" "" "$0"
    ${Else}
      DeleteRegValue HKCU "${Handler}" ""
      DeleteRegKey /ifempty HKCU "${Handler}"
      DeleteRegKey /ifempty HKCU "${OP_CLASSES}\.${EXT}\ShellEx"
    ${EndIf}
  ${EndIf}
  !undef Handler
!macroend

Function InstallThumbnailProvider
  # An in-use DLL in the COM surrogate is never overwritten. Different builds
  # coexist until the old library is released, even at the same product version.
  SetOutPath "$INSTDIR\thumbnails"
  StrCpy $0 "$INSTDIR\thumbnails\${OP_THUMBNAIL_FILE}"
  StrCpy $7 0
  Call HashOpenPlayerFile
  StrCmp $6 "${THUMBNAIL_SHA256}" register
stage:
  ClearErrors
  SetOverwrite try
  File /oname=${OP_THUMBNAIL_FILE} "${THUMBNAIL_DLL}"
  SetOverwrite on
  IfErrors failed
  StrCpy $0 "$INSTDIR\thumbnails\${OP_THUMBNAIL_FILE}"
  Call HashOpenPlayerFile
  StrCmp $6 "${THUMBNAIL_SHA256}" 0 failed
register:
  # Use the default isolated IInitializeWithStream host.
  ClearErrors
  WriteRegStr HKCU "${OP_THUMBNAIL_CLASS}\InprocServer32" "ThreadingModel" "Apartment"
  WriteRegStr HKCU "${OP_THUMBNAIL_CLASS}\InprocServer32" "" "$INSTDIR\thumbnails\${OP_THUMBNAIL_FILE}"
  WriteRegDWORD HKCU "${OP_THUMBNAILS}" "Enabled" 1
  IfErrors failed
  !insertmacro OP_THUMBNAIL_FORMATS OP_CLAIM_THUMBNAIL
  SetOutPath "$INSTDIR"
  # Old DLLs can still be mapped. A later setup retries cleanup without ever
  # terminating Explorer or the shared surrogate.
  FindFirst $0 $1 "$INSTDIR\thumbnails\openplayer_thumbnail-????????????????.dll"
  ${DoWhile} $1 != ""
    ${If} $1 != "${OP_THUMBNAIL_FILE}"
      Delete "$INSTDIR\thumbnails\$1"
    ${EndIf}
    FindNext $0 $1
  ${Loop}
  FindClose $0
  ClearErrors
  Return
failed:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(ThumbnailInstallFailed)" /SD IDCANCEL IDRETRY stage
  SetErrorLevel 2
  Abort
FunctionEnd

!macro OP_REMOVE_THUMBNAILS PREFIX
Function ${PREFIX}RemoveThumbnailProvider
  ReadRegDWORD $0 HKCU "${OP_THUMBNAILS}" "Enabled"
  ${If} $0 == 1
    !insertmacro OP_THUMBNAIL_FORMATS OP_RELEASE_THUMBNAIL
    DeleteRegKey HKCU "${OP_THUMBNAIL_CLASS}"
    DeleteRegKey HKCU "${OP_THUMBNAILS}"
    Delete "$INSTDIR\thumbnails\openplayer_thumbnail-????????????????.dll"
    RMDir "$INSTDIR\thumbnails"
  ${EndIf}
  ClearErrors
FunctionEnd
!macroend
!insertmacro OP_REMOVE_THUMBNAILS ""
!insertmacro OP_REMOVE_THUMBNAILS "un."
