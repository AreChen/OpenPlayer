# A harness can keep several stdio sessions alive for the lifetime of the IDE.
# A normal desktop upgrade must leave their executable and handles alone.
LangString McpUnavailable ${LANG_ENGLISH} "Could not update the OpenPlayer MCP bridge. Close its client connection and retry."
LangString McpUnavailable ${LANG_SIMPCHINESE} "无法维护 OpenPlayer MCP 桥接程序。请关闭客户端中的 OpenPlayer MCP 连接后重试。"

Function InstallOpenPlayerMcp
  Delete "$INSTDIR\openplayer-mcp.old"
  Delete "$INSTDIR\openplayer-mcp.new"
  StrCpy $0 "$INSTDIR\openplayer-mcp.exe"
  StrCpy $7 0
  Call HashOpenPlayerFile
  StrCmp $6 "" stage
  StrCmp $6 "${MCP_SHA256}" record
  # Compiler/toolchain differences can change bytes without requiring a new
  # bridge. Only keep a build matching its previously installed fingerprint.
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "McpBridgeVersion"
  StrCmp $0 "${MCP_VERSION}" 0 stage
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "McpBridgeSHA256"
  StrCmp $6 $0 done
stage:
  # Never truncate the installed server. Validate its replacement before
  # disconnecting any client, then swap it in on the same volume.
  ClearErrors
  SetOverwrite try
  File /oname=openplayer-mcp.new "${MCP_EXE}"
  SetOverwrite on
  IfErrors stage_failed
  StrCpy $0 "$INSTDIR\openplayer-mcp.new"
  StrCpy $7 0
  Call HashOpenPlayerFile
  StrCmp $6 "${MCP_SHA256}" 0 stage_failed
  Call ReplaceOpenPlayerMcp
record:
  WriteRegStr HKCU "${UNINSTALL_KEY}" "McpBridgeVersion" "${MCP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "McpBridgeSHA256" "${MCP_SHA256}"
done:
  ClearErrors
  Return
stage_failed:
  Delete "$INSTDIR\openplayer-mcp.new"
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(McpUnavailable)" /SD IDCANCEL IDRETRY stage
  SetErrorLevel 2
  Abort
FunctionEnd

!macro OpenPlayerMcpMaintenance NAME
Function ${NAME}
retry:
  StrCpy $R9 6
  StrCpy $9 "$INSTDIR\openplayer-mcp.exe"
attempt:
!if "${NAME}" == "ReplaceOpenPlayerMcp"
  System::Call 'kernel32::MoveFileExW(w "$INSTDIR\openplayer-mcp.new", w r9, i 1)i.r0'
  StrCmp $0 0 locked done
!else
  ClearErrors
  Delete "$INSTDIR\openplayer-mcp.exe"
  IfErrors locked done
!endif
locked:
  StrCmp $R9 0 unavailable
  IntOp $R9 $R9 - 1
  # TH32CS_SNAPPROCESS. NSIS uses the 32-bit PROCESSENTRY32W layout.
  System::Call 'kernel32::CreateToolhelp32Snapshot(i 2, i 0)p.r0'
  StrCmp $0 -1 wait
  System::Alloc 556
  Pop $1
  StrCmp $1 0 close_snapshot
  System::Call '*$1(i 556)'
  System::Call 'kernel32::Process32FirstW(p r0, p r1)i.r2'
check_process:
  StrCmp $2 0 finished
  System::Call '*$1(i, i, i .r3, p, i, i, i, i, i, &w260 .r4)'
  StrCmp $4 "openplayer-mcp.exe" 0 next_process
  # Never target the harness or a namesake installed elsewhere. Verify and
  # terminate on the same handle so PID reuse cannot change the target.
  System::Call 'kernel32::OpenProcess(i 0x1001, i 0, i r3)p.r5'
  StrCmp $5 0 next_process
  System::Call 'kernel32::QueryFullProcessImageNameW(p r5, i 0, w .r6, *i ${NSIS_MAX_STRLEN})i.r7'
  StrCmp $7 0 close_process
  System::Call 'kernel32::CompareStringOrdinal(w r9, i -1, w r6, i -1, i 1)i.r7'
  StrCmp $7 2 0 close_process
  System::Call 'kernel32::TerminateProcess(p r5, i 0)i.r7'
close_process:
  System::Call 'kernel32::CloseHandle(p r5)'
next_process:
  System::Call 'kernel32::Process32NextW(p r0, p r1)i.r2'
  Goto check_process
finished:
  System::Free $1
close_snapshot:
  System::Call 'kernel32::CloseHandle(p r0)'
wait:
  Sleep 100
  Goto attempt
unavailable:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(McpUnavailable)" /SD IDCANCEL IDRETRY retry
  Delete "$INSTDIR\openplayer-mcp.new"
  SetErrorLevel 2
  Abort
done:
  Delete "$INSTDIR\openplayer-mcp.old"
  Delete "$INSTDIR\openplayer-mcp.new"
  ClearErrors
FunctionEnd
!macroend

!insertmacro OpenPlayerMcpMaintenance ReplaceOpenPlayerMcp
!insertmacro OpenPlayerMcpMaintenance un.RemoveOpenPlayerMcp
