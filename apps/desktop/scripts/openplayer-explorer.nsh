# The two commands share the installed shell DLL with plugin preview, but have
# independent CLSIDs and no access to its stream/preview implementation.
!define OP_PLAY_ID "{438ADABF-166D-4289-B6AC-1316FA9E9826}"
!define OP_APPEND_ID "{72127EDA-71DB-4A95-8870-3BE4DC042ABB}"
!define OP_APP_OPEN "${OP_CLASSES}\Applications\openplayer-desktop.exe\shell\open"
!define OP_FOLDER "${OP_CLASSES}\Directory\shell"
!define OP_MEDIA_OPEN "${OP_CLASSES}\OpenPlayer.Media\shell\open"
!define OP_LEGACY_OPEN "${OP_CLASSES}\OpenPlayer Media\shell\open"
Var ExplorerPlay
Var ExplorerAppend
Var ExplorerOwner

LangString ExplorerPlayName ${LANG_ENGLISH} "Play with OpenPlayer"
LangString ExplorerAppendName ${LANG_ENGLISH} "Add to OpenPlayer playlist"
LangString ExplorerPlayName ${LANG_SIMPCHINESE} "用 OpenPlayer 播放"
LangString ExplorerAppendName ${LANG_SIMPCHINESE} "添加到 OpenPlayer 播放列表"
LangString ExplorerPlayName ${LANG_TRADCHINESE} "用 OpenPlayer 播放"
LangString ExplorerAppendName ${LANG_TRADCHINESE} "加入 OpenPlayer 播放清單"
LangString ExplorerPlayName ${LANG_JAPANESE} "OpenPlayer で再生"
LangString ExplorerAppendName ${LANG_JAPANESE} "OpenPlayer のプレイリストに追加"
LangString ExplorerPlayName ${LANG_KOREAN} "OpenPlayer로 재생"
LangString ExplorerAppendName ${LANG_KOREAN} "OpenPlayer 재생 목록에 추가"
LangString ExplorerPlayName ${LANG_SPANISH} "Reproducir con OpenPlayer"
LangString ExplorerAppendName ${LANG_SPANISH} "Añadir a la lista de OpenPlayer"
LangString ExplorerPlayName ${LANG_PORTUGUESEBR} "Reproduzir com o OpenPlayer"
LangString ExplorerAppendName ${LANG_PORTUGUESEBR} "Adicionar à lista do OpenPlayer"
LangString ExplorerPlayName ${LANG_FRENCH} "Lire avec OpenPlayer"
LangString ExplorerAppendName ${LANG_FRENCH} "Ajouter à la liste de lecture OpenPlayer"
LangString ExplorerPlayName ${LANG_GERMAN} "Mit OpenPlayer abspielen"
LangString ExplorerAppendName ${LANG_GERMAN} "Zur OpenPlayer-Wiedergabeliste hinzufügen"

!macro RegisterSelectionClass GUID
  WriteRegStr HKCU "${OP_CLASSES}\CLSID\${GUID}\InprocServer32" "" "$INSTDIR\shell\${OP_PREVIEW_FILE}"
  WriteRegStr HKCU "${OP_CLASSES}\CLSID\${GUID}\InprocServer32" "ThreadingModel" "Apartment"
!macroend

!macro RemoveSelectionClass GUID
  ReadRegStr $1 HKCU "${OP_CLASSES}\CLSID\${GUID}\InprocServer32" ""
  ${If} $1 == "$INSTDIR\shell\${OP_PREVIEW_FILE}"
    DeleteRegKey HKCU "${OP_CLASSES}\CLSID\${GUID}"
  ${EndIf}
!macroend

!macro OpenSelection KEY
  WriteRegStr HKCU "${KEY}" "MultiSelectModel" "Player"
  WriteRegStr HKCU "${KEY}\command" "" '"$INSTDIR\openplayer-desktop.exe" "%1"'
  WriteRegStr HKCU "${KEY}\command" "DelegateExecute" "${OP_PLAY_ID}"
!macroend

Function InstallExplorerCommands
  # Remember the independent settings on upgrades, including when the
  # installation directory changes. Before this version no Append verb existed.
  StrCpy $ExplorerPlay 1
  StrCpy $ExplorerAppend 1
  ReadRegStr $ExplorerOwner HKCU "${OP_MEDIA_OPEN}" "OpenPlayerPath"
  ${If} $ExplorerOwner != ""
    ReadRegStr $1 HKCU "${OP_FOLDER}\OpenPlayer.Play" "OpenPlayerPath"
    ${If} $1 != $ExplorerOwner
      StrCpy $ExplorerPlay 0
    ${EndIf}
    ReadRegStr $1 HKCU "${OP_FOLDER}\OpenPlayer.Append" "OpenPlayerPath"
    ${If} $1 != $ExplorerOwner
      StrCpy $ExplorerAppend 0
    ${EndIf}
  ${Else}
    # The previous optional verb recorded its own install path.
    ReadRegStr $ExplorerOwner HKCU "${OP_CLASSES}\SystemFileAssociations\.mp4\shell\OpenPlayer.Play" "OpenPlayerPath"
  ${EndIf}
  !insertmacro RegisterSelectionClass "${OP_PLAY_ID}"
  !insertmacro RegisterSelectionClass "${OP_APPEND_ID}"
  # Let Windows supply the localized default Open title. Never change the
  # default for a file extension, or install a second "Open with" caption.
  DeleteRegValue HKCU "${OP_MEDIA_OPEN}" ""
  WriteRegStr HKCU "${OP_MEDIA_OPEN}" "OpenPlayerPath" "$INSTDIR\openplayer-desktop.exe"
  !insertmacro OpenSelection "${OP_MEDIA_OPEN}"
  # Some users still have the original, space-separated ProgID as their
  # Windows default. Repair only our own old quoted or unquoted command.
  # Never create this obsolete ProgID on a fresh installation.
  ReadRegStr $1 HKCU "${OP_LEGACY_OPEN}\command" ""
  ${If} $1 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
  ${OrIf} $1 == '$INSTDIR\openplayer-desktop.exe "%1"'
  ${OrIf} $1 == '"$ExplorerOwner" "%1"'
  ${OrIf} $1 == '$ExplorerOwner "%1"'
    DeleteRegValue HKCU "${OP_LEGACY_OPEN}" ""
    !insertmacro OpenSelection "${OP_LEGACY_OPEN}"
  ${EndIf}
  ReadRegStr $1 HKCU "${OP_APP_OPEN}\command" ""
  ${If} $1 == ""
  ${OrIf} $1 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
  ${OrIf} $1 == '$INSTDIR\openplayer-desktop.exe "%1"'
  ${OrIf} $1 == '"$ExplorerOwner" "%1"'
    !insertmacro OpenSelection "${OP_APP_OPEN}"
  ${EndIf}
  StrCpy $0 "${OP_FOLDER}"
  Call UpdateExplorerVerbs
  ClearErrors
FunctionEnd

!macro UpdateSelectionVerb NAME GUID PARAM LABEL
  ReadRegStr $1 HKCU "$0\OpenPlayer.${NAME}" "OpenPlayerPath"
  ReadRegStr $2 HKCU "$0\OpenPlayer.${NAME}\command" ""
  ReadRegStr $3 HKCU "$0\OpenPlayer.${NAME}\command" "DelegateExecute"
  # A modified or foreign command is not ours to replace.
  ${If} $1 == ""
    ReadRegStr $4 HKLM "$0\OpenPlayer.${NAME}\command" ""
    ${If} $4 != ""
    ${OrIf} $2 != ""
    ${OrIf} $3 != ""
      Goto done${NAME}
    ${EndIf}
  ${Else}
    ${If} $1 != "$INSTDIR\openplayer-desktop.exe"
    ${AndIf} $1 != $ExplorerOwner
      Goto done${NAME}
    ${EndIf}
    ${If} $2 != '"$1" ${PARAM}"%1"'
      Goto done${NAME}
    ${EndIf}
    ${If} $3 != ""
    ${AndIf} $3 != "${GUID}"
      Goto done${NAME}
    ${EndIf}
  ${EndIf}
  ${If} $Explorer${NAME} == 1
    ${If} $1 == ""
      WriteRegStr HKCU "$0\OpenPlayer.${NAME}" "" "$(${LABEL})"
    ${EndIf}
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}" "OpenPlayerPath" "$INSTDIR\openplayer-desktop.exe"
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}" "Icon" '"$INSTDIR\openplayer-desktop.exe",0'
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}" "MultiSelectModel" "Player"
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}" "NeverDefault" ""
    !if "${NAME}" == "Play"
      ${If} $0 != "${OP_FOLDER}"
        WriteRegStr HKCU "$0\OpenPlayer.Play" "CommandStateHandler" "${OP_PLAY_ID}"
      ${EndIf}
    !endif
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}\command" "" '"$INSTDIR\openplayer-desktop.exe" ${PARAM}"%1"'
    WriteRegStr HKCU "$0\OpenPlayer.${NAME}\command" "DelegateExecute" "${GUID}"
  ${ElseIf} $1 != ""
    DeleteRegKey HKCU "$0\OpenPlayer.${NAME}"
  ${EndIf}
done${NAME}:
!macroend

Function UpdateExplorerVerbs
  !insertmacro UpdateSelectionVerb Play "${OP_PLAY_ID}" "" ExplorerPlayName
  !insertmacro UpdateSelectionVerb Append "${OP_APPEND_ID}" "--explorer-append " ExplorerAppendName
  ClearErrors
FunctionEnd

!macro RemoveSelectionVerb NAME GUID PARAM
  ReadRegStr $1 HKCU "$0\OpenPlayer.${NAME}" "OpenPlayerPath"
  ReadRegStr $2 HKCU "$0\OpenPlayer.${NAME}\command" ""
  ReadRegStr $3 HKCU "$0\OpenPlayer.${NAME}\command" "DelegateExecute"
  ${If} $1 == "$INSTDIR\openplayer-desktop.exe"
  ${AndIf} $2 == '"$1" ${PARAM}"%1"'
  ${AndIf} $3 == "${GUID}"
    DeleteRegKey HKCU "$0\OpenPlayer.${NAME}"
  ${EndIf}
!macroend

Function un.RemoveExplorerVerbs
  !insertmacro RemoveSelectionVerb Play "${OP_PLAY_ID}" ""
  !insertmacro RemoveSelectionVerb Append "${OP_APPEND_ID}" "--explorer-append "
  ClearErrors
FunctionEnd

Function un.RemoveExplorerCommands
  StrCpy $0 "${OP_FOLDER}"
  Call un.RemoveExplorerVerbs
  ReadRegStr $1 HKCU "${OP_LEGACY_OPEN}\command" ""
  ReadRegStr $2 HKCU "${OP_LEGACY_OPEN}\command" "DelegateExecute"
  ${If} $1 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
  ${AndIf} $2 == "${OP_PLAY_ID}"
    DeleteRegKey HKCU "${OP_LEGACY_OPEN}\command"
    DeleteRegValue HKCU "${OP_LEGACY_OPEN}" "MultiSelectModel"
    DeleteRegKey /ifempty HKCU "${OP_LEGACY_OPEN}"
  ${EndIf}
  ReadRegStr $1 HKCU "${OP_APP_OPEN}\command" ""
  ReadRegStr $2 HKCU "${OP_APP_OPEN}\command" "DelegateExecute"
  ${If} $1 == '"$INSTDIR\openplayer-desktop.exe" "%1"'
  ${AndIf} $2 == "${OP_PLAY_ID}"
    DeleteRegKey HKCU "${OP_APP_OPEN}\command"
    DeleteRegValue HKCU "${OP_APP_OPEN}" "MultiSelectModel"
    DeleteRegKey /ifempty HKCU "${OP_APP_OPEN}"
    DeleteRegKey /ifempty HKCU "${OP_CLASSES}\Applications\openplayer-desktop.exe\shell"
    DeleteRegKey /ifempty HKCU "${OP_CLASSES}\Applications\openplayer-desktop.exe"
  ${EndIf}
  !insertmacro RemoveSelectionClass "${OP_PLAY_ID}"
  !insertmacro RemoveSelectionClass "${OP_APPEND_ID}"
  ClearErrors
FunctionEnd
