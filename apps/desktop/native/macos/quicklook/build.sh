#!/bin/bash
# Build only against a disposable, already bundled macOS staging tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=${1:?usage: build.sh staged.app new-output-directory [Developer-ID-Application-identity]}
out=${2:?missing new output directory}
identity=${3:-}
host="$app/Contents/Info.plist"
lib="$app/Contents/Frameworks/libmpv.2.dylib"
test "$(plutil -extract CFBundleIdentifier raw "$host")" = dev.openplayer.desktop
test -f "$lib"
mkdir "$out"
# No .appex, no Launch Services registration, no host edits in check mode.
dir="$out/Thumbnail/Contents"
mkdir -p "$dir/MacOS"
cp "$here/Info.plist" "$dir/Info.plist"
for key in CFBundleVersion CFBundleShortVersionString; do
    plutil -insert "$key" -string "$(plutil -extract "$key" raw "$host")" "$dir/Info.plist"
done
plutil -lint "$dir/Info.plist" "$here/Matroska.plist" "$here/Sandbox.entitlements"
xcrun clang -arch arm64 -fapplication-extension -fobjc-arc -Wall -Werror -O2 \
    -I"${OPENPLAYER_MPV_DIR:?point OPENPLAYER_MPV_DIR at the mpv SDK}/include" \
    -framework Foundation -framework CoreGraphics -framework QuickLookThumbnailing \
    -e _NSExtensionMain -lextension "$here/Thumbnail.m" "$lib" \
    -Wl,-rpath,@executable_path/../../../../Frameworks -o "$dir/MacOS/Thumbnail"
otool -L "$dir/MacOS/Thumbnail" | grep -F '@rpath/libmpv.2.dylib'
if [[ -z "$identity" ]]; then
    echo "Check only. No extension embedded."
    exit 0
fi
[[ "$identity" = "Developer ID Application: "* ]] || { echo "Developer ID Application required" >&2; exit 1; }
options=(--options runtime --timestamp --entitlements "$here/Sandbox.entitlements")
if [[ -n "${4:-}" ]]; then
    options+=(--keychain "$4")
fi
codesign -s "$identity" "${options[@]}" "$out/Thumbnail"
codesign --verify --strict "$out/Thumbnail"
team() { codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }
id=$(team "$out/Thumbnail")
[[ "$id" =~ ^[A-Z0-9]{10}$ ]]
for dylib in "$app"/Contents/Frameworks/*.dylib; do
    codesign --verify --strict "$dylib"
    [[ "$(team "$dylib")" == "$id" ]] || { echo "Different library team: $dylib" >&2; exit 1; }
done
dest="$app/Contents/PlugIns/Thumbnail.appex"
test ! -e "$dest"
# -insert deliberately fails on a new host type list: merge it explicitly.
plutil -insert UTImportedTypeDeclarations -xml "$(cat "$here/Matroska.plist")" "$host"
mkdir -p "$app/Contents/PlugIns"
ditto "$out/Thumbnail" "$dest"
codesign --verify --strict "$dest"
echo "Now sign the containing app with the same identity, verify, notarize and staple."
