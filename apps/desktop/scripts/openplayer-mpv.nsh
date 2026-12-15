# Reuse a runtime only if its entire contents match the bundled DLL.
Function CheckBundledMpv
  StrCpy $ReuseMpv 0
  StrCpy $0 "$INSTDIR\libmpv-2.dll"
  # GENERIC_READ, share read only, OPEN_EXISTING.
  System::Call 'kernel32::CreateFileW(w r0, i 0x80000000, i 1, p 0, i 3, i 0x80, p 0)p.r1'
  StrCmp $1 -1 done
  System::Call 'kernel32::GetFileSizeEx(p r1, *l .r2)i.r0'
  StrCmp $0 0 close_file
  StrCmp $2 "${MPV_DLL_SIZE}" 0 close_file
  System::Call 'kernel32::CreateFileMappingW(p r1, p 0, i 2, i 0, i 0, p 0)p.r3'
  StrCmp $3 0 close_file
  System::Call 'kernel32::MapViewOfFile(p r3, i 4, i 0, i 0, p 0)p.r4'
  StrCmp $4 0 close_mapping
  System::Alloc 32
  Pop $5
  StrCmp $5 0 unmap
  System::Call 'crypt32::CryptHashCertificate2(w "SHA256", i 0, p 0, p r4, i ${MPV_DLL_SIZE}, p r5, *i 32)i.r0'
  StrCmp $0 0 free_hash
  # CRYPT_STRING_HEXRAW | CRYPT_STRING_NOCRLF.
  System::Call 'crypt32::CryptBinaryToStringW(p r5, i 32, i 0x4000000c, w .r6, *i 65)i.r0'
  StrCmp $0 0 free_hash
  StrCmp $6 "${MPV_DLL_SHA256}" 0 free_hash
  StrCpy $ReuseMpv 1
free_hash:
  System::Free $5
unmap:
  System::Call 'kernel32::UnmapViewOfFile(p r4)'
close_mapping:
  System::Call 'kernel32::CloseHandle(p r3)'
close_file:
  System::Call 'kernel32::CloseHandle(p r1)'
done:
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
