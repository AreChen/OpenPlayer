# $0: file path. $7: exact expected size, or 0 for a small MCP executable.
# $6: SHA-256 hex, empty on failure. Clobbers $0 through $5.
Function HashOpenPlayerFile
  StrCpy $6 ""
  # GENERIC_READ, share read only, OPEN_EXISTING.
  System::Call 'kernel32::CreateFileW(w r0, i 0x80000000, i 1, p 0, i 3, i 0x80, p 0)p.r1'
  StrCmp $1 -1 done
  System::Call 'kernel32::GetFileSizeEx(p r1, *l .r2)i.r0'
  StrCmp $0 0 close_file
  IntCmp $7 0 check_bridge_size
  StrCmp $2 $7 hash_file close_file
check_bridge_size:
  # Reject empty or unexpectedly large executables before mapping them.
  System::Int64Op $2 > 16777216
  Pop $3
  StrCmp $3 1 close_file
  StrCmp $2 0 close_file
hash_file:
  System::Call 'kernel32::CreateFileMappingW(p r1, p 0, i 2, i 0, i 0, p 0)p.r3'
  StrCmp $3 0 close_file
  System::Call 'kernel32::MapViewOfFile(p r3, i 4, i 0, i 0, p 0)p.r4'
  StrCmp $4 0 close_mapping
  System::Alloc 32
  Pop $5
  StrCmp $5 0 unmap
  System::Call 'crypt32::CryptHashCertificate2(w "SHA256", i 0, p 0, p r4, i r2, p r5, *i 32)i.r0'
  StrCmp $0 0 free_hash
  # CRYPT_STRING_HEXRAW | CRYPT_STRING_NOCRLF.
  System::Call 'crypt32::CryptBinaryToStringW(p r5, i 32, i 0x4000000c, w .r6, *i 65)i.r0'
  StrCmp $0 0 0 free_hash
  StrCpy $6 ""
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
