#!/usr/bin/env bash
set -euo pipefail

# Homebrew stopped producing Intel macOS bottles in September 2026.
# Reuse the runtime already validated in the preceding Intel release.
if [[ "$(uname -m)" != x86_64 ]]; then
  brew install mpv pkg-config
  echo "OPENPLAYER_MPV_DIR=$(brew --prefix mpv)" >> "$GITHUB_ENV"
  exit 0
fi

root="$(cd "$(dirname "$0")/../../.." && pwd)"
prefix="$root/vendor/native/mpv/macos-x64"
temporary="$(mktemp -d)"
mountpoint="$temporary/mounted"
cleanup() {
  hdiutil detach "$mountpoint" -quiet 2>/dev/null || true
  rm -rf "$temporary"
}
trap cleanup EXIT
mkdir -p "$mountpoint" "$prefix/lib" "$prefix/include/mpv"
image="$temporary/runtime.dmg"
curl --fail --location --retry 3 \
  https://github.com/AreChen/OpenPlayer/releases/download/v2.0.4/OpenPlayer_2.0.4_x64.dmg \
  -o "$image"
echo "fa6593469f31dcfcd61ffa216a61e62022ff9f4655c7a57b39cfd5afc64b824a  $image" | shasum -a 256 -c -
hdiutil attach "$image" -readonly -nobrowse -mountpoint "$mountpoint"
codesign --verify --deep --strict "$mountpoint/OpenPlayer.app"
ditto "$mountpoint/OpenPlayer.app/Contents/Frameworks" "$prefix/lib"
test -f "$prefix/lib/libmpv.2.dylib"
ln -sf libmpv.2.dylib "$prefix/lib/libmpv.dylib"

# Restore absolute development paths before linking the new executable.
# The packaging script later relocates and signs this complete dependency tree.
while IFS= read -r -d '' binary; do
  if ! file -b "$binary" | grep -q 'Mach-O'; then continue; fi
  lipo "$binary" -verify_arch x86_64
  while IFS= read -r dependency; do
    case "$dependency" in
      @executable_path/../Frameworks/*)
        relative="${dependency#@executable_path/../Frameworks/}"
        test -f "$prefix/lib/$relative"
        install_name_tool -change "$dependency" "$prefix/lib/$relative" "$binary"
        ;;
    esac
  done < <(otool -L "$binary" | tail -n +2 | sed 's/^[[:space:]]*//; s/ (compatibility version.*//')
  identity="$(otool -D "$binary")"
  if [[ "$identity" == *$'\n'* ]]; then
    install_name_tool -id "$binary" "$binary"
  fi
  codesign --force --sign - --timestamp=none "$binary"
done < <(find "$prefix/lib" -type f \( -name '*.dylib' -o -name '*.so' -o -perm +111 \) -print0)

curl --fail --location --retry 3 \
  https://raw.githubusercontent.com/mpv-player/mpv/v0.42.0/include/mpv/render.h \
  -o "$prefix/include/mpv/render.h"
echo "OPENPLAYER_MPV_DIR=$prefix" >> "$GITHUB_ENV"
echo "Restored Intel macOS libmpv from the verified OpenPlayer 2.0.4 package"
