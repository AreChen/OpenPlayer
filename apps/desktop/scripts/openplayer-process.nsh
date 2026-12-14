LangString OpenPlayerFilesUnavailable ${LANG_ENGLISH} "Windows could not access OpenPlayer's program files. Close the player if it is running, then select Retry."
LangString OpenPlayerFilesUnavailable ${LANG_SIMPCHINESE} "无法访问 OpenPlayer 的程序文件。若播放器仍在运行，请关闭后点击「重试」。"

!macro OpenPlayerProcessFunctions PREFIX FILE_ACCESS
Function ${PREFIX}EnsureOpenPlayerStopped
retry:
  StrCpy $R1 0
  IfFileExists "$INSTDIR\openplayer-desktop.exe" 0 wait_for_files
  Call ${PREFIX}RequestOpenPlayerClose

wait_for_files:
!if "${PREFIX}" == ""
  Call CheckBundledMpv
!endif
  # Older players can take several seconds to release WebView and libmpv.
  StrCpy $0 75
check_files:
  StrCpy $1 "$INSTDIR\openplayer-desktop.exe"
  Call ${PREFIX}CheckOpenPlayerFile
  StrCmp $2 0 wait_for_release
!if "${PREFIX}" == ""
  StrCmp $ReuseMpv 1 files_ready
!endif
  StrCpy $1 "$INSTDIR\libmpv-2.dll"
  Call ${PREFIX}CheckOpenPlayerFile
  StrCmp $2 0 wait_for_release
!if "${PREFIX}" == ""
files_ready:
!endif
  Return

wait_for_release:
  StrCmp $0 0 files_unavailable
  Sleep 200
  IntOp $0 $0 - 1
  # A starting player may lock its image before creating the main window.
  StrCmp $R1 1 check_files
  IntOp $R2 $0 % 5
  StrCmp $R2 0 0 check_files
  Call ${PREFIX}RequestOpenPlayerClose
  Goto check_files

files_unavailable:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(OpenPlayerFilesUnavailable)" /SD IDCANCEL IDRETRY retry
  SetErrorLevel 2
  Abort
FunctionEnd

# Check the access required for the operation without modifying the installed file.
Function ${PREFIX}CheckOpenPlayerFile
  StrCpy $2 1
  IfFileExists "$1" 0 done
  # Share read/write/delete and open only an existing file.
  System::Call 'kernel32::CreateFileW(w r1, i ${FILE_ACCESS}, i 7, p 0, i 3, i 0x80, p 0)p.r2'
  StrCmp $2 -1 unavailable
  System::Call 'kernel32::CloseHandle(p r2)'
  StrCpy $2 1
  Return
unavailable:
  StrCpy $2 0
done:
FunctionEnd

Function ${PREFIX}RequestOpenPlayerClose
  GetFullPathName $2 "$INSTDIR\openplayer-desktop.exe"
  System::Call 'user32::GetDesktopWindow()p.R0'
  System::Call 'user32::FindWindowExW(p R0, p 0, p 0, p 0)p.r3'
next_window:
  StrCmp $3 0 done
  StrCpy $4 $3
  # Read the next window before asking this one to close.
  System::Call 'user32::FindWindowExW(p R0, p r4, p 0, p 0)p.r3'
  # A hidden GPUI main window can still own the installed executable.
  # Keep ignoring hidden legacy helper, platform and video windows.
  System::Call 'user32::IsWindowVisible(p r4)i.r8'
  StrCmp $8 0 0 check_owner
  System::Call 'user32::GetClassNameW(p r4, w .r7, i ${NSIS_MAX_STRLEN})i.r8'
  StrCmp $7 "GpuiFast::Window" 0 next_window
check_owner:
  System::Call 'user32::GetWindow(p r4, i 4)p.r8' # GW_OWNER
  StrCmp $8 0 0 next_window
  System::Call 'user32::GetWindowThreadProcessId(p r4, *i .r5)i.r8'
  StrCmp $8 0 next_window
  # PROCESS_QUERY_LIMITED_INFORMATION and SYNCHRONIZE.
  System::Call 'kernel32::OpenProcess(i 0x101000, i 0, i r5)p.r6'
  StrCmp $6 0 next_window
  System::Call 'kernel32::QueryFullProcessImageNameW(p r6, i 0, w .r7, *i ${NSIS_MAX_STRLEN})i.r8'
  StrCmp $8 0 close_handle
  System::Call 'kernel32::CompareStringOrdinal(w r2, i -1, w r7, i -1, i 1)i.r8'
  StrCmp $8 2 0 close_handle
  System::Call 'kernel32::WaitForSingleObject(p r6, i 0)i.r8'
  StrCmp $8 258 0 close_handle
  # Close the native GPUI window or a titled legacy player window. The
  # legacy player's untitled WebView windows close with the main window.
  System::Call 'user32::GetClassNameW(p r4, w .r7, i ${NSIS_MAX_STRLEN})i.r8'
  StrCmp $7 "GpuiFast::Window" verify_window
  System::Call 'user32::GetWindowTextLengthW(p r4)i.r8'
  StrCmp $8 0 close_handle
verify_window:
  System::Call 'user32::GetWindowThreadProcessId(p r4, *i .r9)i.r8'
  StrCmp $8 0 close_handle
  StrCmp $5 $9 0 close_handle
  System::Call 'user32::PostMessageW(p r4, i 0x0010, p 0, p 0)i.r8'
  StrCmp $8 0 close_handle
  StrCpy $R1 1
close_handle:
  System::Call 'kernel32::CloseHandle(p r6)'
  Goto next_window
done:
FunctionEnd
!macroend
