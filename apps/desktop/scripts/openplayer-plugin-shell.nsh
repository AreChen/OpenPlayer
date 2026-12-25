# Plugin packages are documents. Never register them as playable media.
!define OP_PACKAGE_ID "OpenPlayer.PluginPackage"
!define OP_PACKAGE_KEY "${OP_CLASSES}\${OP_PACKAGE_ID}"
!define OP_PACKAGE_EXT "${OP_CLASSES}\.opplugin"
!define OP_PACKAGE_VERB "${OP_CLASSES}\SystemFileAssociations\.opplugin\shell\OpenPlayer.Preview"
!define OP_PREVIEW_ID "{73B82CD1-D9A7-44C1-B45E-D944B5533F22}"
!define OP_PREVIEW_KEY "${OP_CLASSES}\CLSID\${OP_PREVIEW_ID}"
!define OP_PREVIEW_FILE "openplayer_plugin_preview-${PLUGIN_PREVIEW_ID}.dll"
!ifdef OP_PLUGIN_FIXTURE
  !define OP_PREVIEW_LIST "${OP_PLUGIN_FIXTURE}\PreviewHandlers"
!else
  !define OP_PREVIEW_LIST "Software\Microsoft\Windows\CurrentVersion\PreviewHandlers"
!endif

LangString PluginPackageType ${LANG_ENGLISH} "OpenPlayer plugin package"
LangString PluginPackageType ${LANG_SIMPCHINESE} "OpenPlayer 插件包"
LangString PluginPreviewInstall ${LANG_ENGLISH} "Preview and install with OpenPlayer"
LangString PluginPreviewInstall ${LANG_SIMPCHINESE} "使用 OpenPlayer 预览并安装"
LangString PluginPreviewFailure ${LANG_ENGLISH} "Could not install the plugin package preview handler. Close the Explorer preview pane and retry."
LangString PluginPreviewFailure ${LANG_SIMPCHINESE} "无法安装插件包预览组件。请关闭资源管理器预览窗格后重试。"

Function InstallPluginPackage
  SetOutPath "$INSTDIR\shell"
  File /oname=openplayer-plugin.ico "${PLUGIN_ICON}"
  StrCpy $0 "$INSTDIR\shell\${OP_PREVIEW_FILE}"
  StrCpy $7 0
  Call HashOpenPlayerFile
  StrCmp $6 "${PLUGIN_PREVIEW_SHA256}" register
stage:
  ClearErrors
  SetOverwrite try
  File /oname=${OP_PREVIEW_FILE} "${PLUGIN_PREVIEW_DLL}"
  SetOverwrite on
  IfErrors failed
  StrCpy $0 "$INSTDIR\shell\${OP_PREVIEW_FILE}"
  Call HashOpenPlayerFile
  StrCmp $6 "${PLUGIN_PREVIEW_SHA256}" 0 failed
register:
  ReadRegStr $0 HKCU "${OP_CLASSES}\openplayer\shell\open\command" ""
  ${If} $0 == ""
    WriteRegStr HKCU "${OP_CLASSES}\openplayer" "" "URL:OpenPlayer"
    WriteRegStr HKCU "${OP_CLASSES}\openplayer" "URL Protocol" ""
    WriteRegStr HKCU "${OP_CLASSES}\openplayer\shell\open\command" "" '"$INSTDIR\openplayer-desktop.exe" --market-url "%1"'
  ${EndIf}
  # Leave other applications and Explorer's UserChoice untouched.
!ifdef OP_PLUGIN_FIXTURE
  ReadRegStr $0 HKCU "${OP_PACKAGE_EXT}" ""
!else
  ReadRegStr $0 HKCR ".opplugin" ""
!endif
  ClearErrors
  ${If} $0 == ""
    WriteRegStr HKCU "${OP_PACKAGE_EXT}" "" "${OP_PACKAGE_ID}"
  ${EndIf}
  WriteRegStr HKCU "${OP_PACKAGE_EXT}\OpenWithProgids" "${OP_PACKAGE_ID}" ""
  WriteRegStr HKCU "${CAPABILITIES}\FileAssociations" ".opplugin" "${OP_PACKAGE_ID}"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}" "" "$(PluginPackageType)"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}" "InfoTip" "prop:System.ItemTypeText;System.Size;System.DateModified"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}" "PreviewDetails" "prop:System.ItemNameDisplay;System.Size;System.DateModified"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}\DefaultIcon" "" '"$INSTDIR\shell\openplayer-plugin.ico",0'
  WriteRegStr HKCU "${OP_PACKAGE_KEY}\shell" "" "open"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}\shell\open" "MultiSelectModel" "Single"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}\shell\open\command" "" '"$INSTDIR\openplayer-desktop.exe" "%1"'
  # Keep the explicit verb even when a different application owns .opplugin.
  WriteRegStr HKCU "${OP_PACKAGE_VERB}" "" "$(PluginPreviewInstall)"
  WriteRegStr HKCU "${OP_PACKAGE_VERB}" "Icon" '"$INSTDIR\shell\openplayer-plugin.ico",0'
  WriteRegStr HKCU "${OP_PACKAGE_VERB}" "MultiSelectModel" "Single"
  WriteRegStr HKCU "${OP_PACKAGE_VERB}\command" "" '"$INSTDIR\openplayer-desktop.exe" "%1"'

  # Use the 64-bit low-integrity Prevhost surrogate with IInitializeWithStream.
  WriteRegStr HKCU "${OP_PREVIEW_KEY}" "" "OpenPlayer Plugin Preview"
  WriteRegStr HKCU "${OP_PREVIEW_KEY}" "AppID" "{6D2B5079-2F0B-48DD-AB7F-97CEC514D30B}"
  WriteRegStr HKCU "${OP_PREVIEW_KEY}\ProgID" "" "${OP_PACKAGE_ID}"
  WriteRegStr HKCU "${OP_PREVIEW_KEY}\VersionIndependentProgID" "" "${OP_PACKAGE_ID}"
  WriteRegStr HKCU "${OP_PREVIEW_KEY}\InprocServer32" "ThreadingModel" "Apartment"
  WriteRegStr HKCU "${OP_PREVIEW_KEY}\InprocServer32" "" "$INSTDIR\shell\${OP_PREVIEW_FILE}"
  WriteRegStr HKCU "${OP_PREVIEW_LIST}" "${OP_PREVIEW_ID}" "OpenPlayer Plugin Preview"
  WriteRegStr HKCU "${OP_PACKAGE_KEY}\ShellEx\{8895B1C6-B41F-4C1C-A562-0D564250836F}" "" "${OP_PREVIEW_ID}"
  IfErrors failed
  SetOutPath "$INSTDIR"
  # An older build can still be mapped. Retry cleanup on a later upgrade.
  FindFirst $0 $1 "$INSTDIR\shell\openplayer_plugin_preview-????????????????.dll"
  ${DoWhile} $1 != ""
    ${If} $1 != "${OP_PREVIEW_FILE}"
      Delete "$INSTDIR\shell\$1"
    ${EndIf}
    FindNext $0 $1
  ${Loop}
  FindClose $0
  ClearErrors
  Return
failed:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(PluginPreviewFailure)" /SD IDCANCEL IDRETRY stage
  SetErrorLevel 2
  Abort
FunctionEnd

Function un.RemovePluginPackage
  ReadRegStr $0 HKCU "${OP_CLASSES}\openplayer\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\openplayer-desktop.exe" --market-url "%1"'
    DeleteRegKey HKCU "${OP_CLASSES}\openplayer"
  ${EndIf}
  ReadRegStr $0 HKCU "${OP_PACKAGE_VERB}\command" ""
  ${If} $0 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
    DeleteRegKey HKCU "${OP_PACKAGE_VERB}"
    DeleteRegKey /ifempty HKCU "${OP_CLASSES}\SystemFileAssociations\.opplugin\shell"
    DeleteRegKey /ifempty HKCU "${OP_CLASSES}\SystemFileAssociations\.opplugin"
  ${EndIf}
  ReadRegStr $0 HKCU "${OP_PACKAGE_KEY}\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
    ReadRegStr $0 HKCU "${OP_PACKAGE_EXT}" ""
    ${If} $0 == "${OP_PACKAGE_ID}"
      DeleteRegValue HKCU "${OP_PACKAGE_EXT}" ""
    ${EndIf}
    DeleteRegValue HKCU "${OP_PACKAGE_EXT}\OpenWithProgids" "${OP_PACKAGE_ID}"
    DeleteRegKey /ifempty HKCU "${OP_PACKAGE_EXT}\OpenWithProgids"
    DeleteRegKey /ifempty HKCU "${OP_PACKAGE_EXT}"
    DeleteRegKey HKCU "${OP_PACKAGE_KEY}"
    DeleteRegValue HKCU "${CAPABILITIES}\FileAssociations" ".opplugin"
  ${EndIf}
  ReadRegStr $0 HKCU "${OP_PREVIEW_KEY}\InprocServer32" ""
  ${If} $0 == "$INSTDIR\shell\${OP_PREVIEW_FILE}"
    DeleteRegKey HKCU "${OP_PREVIEW_KEY}"
    DeleteRegValue HKCU "${OP_PREVIEW_LIST}" "${OP_PREVIEW_ID}"
  ${EndIf}
  Delete "$INSTDIR\shell\openplayer-plugin.ico"
  Delete "$INSTDIR\shell\openplayer_plugin_preview-????????????????.dll"
  RMDir "$INSTDIR\shell"
  ClearErrors
FunctionEnd
