!define OP_THUMBNAIL_HANDLER_GUID "{e357fccd-a995-4576-b01f-234630154e96}"
!define OP_LEGACY_IMAGE_HANDLER_GUID "{BB2E617C-0920-11D1-9A0B-00C04FC2D6C1}"
!define OP_PROPERTY_THUMBNAIL_HANDLER_CLSID "{9DBD2C50-62AD-11D0-B806-00C04FD706EC}"

# Keep system and third-party providers. This must match registration.rs.
!macro OP_FALLBACK_THUMBNAIL EXT GUID
  ClearErrors
  ReadRegStr $0 HKCR ".${EXT}\ShellEx\${GUID}" ""
  IfErrors 0 +2
    WriteRegStr HKCU "Software\Classes\.${EXT}\ShellEx\${GUID}" "" "${OP_PROPERTY_THUMBNAIL_HANDLER_CLSID}"
!macroend

!macro OP_REGISTER_MEDIA_TYPE EXT MIME KIND
  WriteRegStr HKCU "Software\Classes\.${EXT}" "PerceivedType" "${KIND}"
  WriteRegStr HKCU "Software\Classes\.${EXT}" "Content Type" "${MIME}"
  !insertmacro OP_FALLBACK_THUMBNAIL "${EXT}" "${OP_THUMBNAIL_HANDLER_GUID}"
  !insertmacro OP_FALLBACK_THUMBNAIL "${EXT}" "${OP_LEGACY_IMAGE_HANDLER_GUID}"
!macroend

!macro OP_REGISTER_MEDIA_SHELL_METADATA
  !insertmacro OP_REGISTER_MEDIA_TYPE "3gp" "video/3gpp" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "avi" "video/avi" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "flv" "video/x-flv" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "m2ts" "video/vnd.dlna.mpeg-tts" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "m4v" "video/mp4" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mkv" "video/x-matroska" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mov" "video/quicktime" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mp4" "video/mp4" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mpeg" "video/mpeg" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mpg" "video/mpeg" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "ogv" "video/ogg" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "webm" "video/webm" "video"
  !insertmacro OP_REGISTER_MEDIA_TYPE "wmv" "video/x-ms-wmv" "video"

  !insertmacro OP_REGISTER_MEDIA_TYPE "aac" "audio/aac" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "flac" "audio/flac" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "m4a" "audio/mp4" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "mp3" "audio/mpeg" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "oga" "audio/ogg" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "ogg" "audio/ogg" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "opus" "audio/ogg" "audio"
  !insertmacro OP_REGISTER_MEDIA_TYPE "wav" "audio/wav" "audio"
!macroend
