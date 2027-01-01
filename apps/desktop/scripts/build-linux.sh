#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
vulkan=${OPENPLAYER_BUILD_VULKAN:-1}
case "$vulkan" in
  0|1) ;;
  *) echo "OPENPLAYER_BUILD_VULKAN must be 0 or 1" >&2; exit 1 ;;
esac
check_variant() {
  # Both builds report the same mpv version. Reject stale cached runtimes.
  local library=$1
  if [[ ! -s "$library" ]]; then
    echo "Missing media runtime: $library" >&2
    exit 1
  fi
  local found=0
  if LC_ALL=C grep -aFq 'openplayer-vulkan-v1' "$library"; then
    found=1
  elif [[ $? != 1 ]]; then
    echo "Could not inspect media runtime: $library" >&2
    exit 1
  fi
  if [[ "$found" != "$vulkan" ]]; then
    echo "Media runtime does not match OPENPLAYER_BUILD_VULKAN=$vulkan. Rebuild it or unset OPENPLAYER_APPIMAGE_RUNTIME." >&2
    exit 1
  fi
}
if [[ -n "${OPENPLAYER_APPIMAGE_RUNTIME:-}" ]]; then
  check_variant "$OPENPLAYER_APPIMAGE_RUNTIME/lib/libmpv.so.2"
fi
cargo build --release --locked --bin openplayer-desktop --bin openplayer-mcp
metadata=$(cargo metadata --no-deps --format-version=1)
target=$(jq -r '.target_directory' <<< "$metadata")
version=$(jq -r '.packages[] | select(.name=="openplayer-desktop") | .version' <<< "$metadata")
stem="OpenPlayer_$version"
bundle="$target/release/bundle"
mkdir -p "$bundle/deb" "$bundle/appimage"
work=$(mktemp -d "$bundle/linux-XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
tree="$work/deb"
desktop=dev.openplayer.app.desktop
mime=dev.openplayer.plugin.xml
icon=apps/desktop/native/icons/128x128.png
install -Dm755 "$target/release/openplayer-mcp" "$tree/usr/bin/openplayer-mcp"
install -Dm755 "$target/release/openplayer-desktop" "$tree/usr/bin/openplayer-desktop"
install -Dm644 "$icon" "$tree/usr/share/icons/hicolor/128x128/apps/openplayer.png"
install -Dm644 LICENSE "$tree/usr/share/doc/open-player/copyright"
install -Dm644 NOTICE "$tree/usr/share/doc/open-player/NOTICE"
# A per-user opt-in. A system-wide handler can shadow desktop-specific
# thumbnailers or be launched inside an incompatible second sandbox.
thumbnailer=dev.openplayer.app.thumbnailer
install -Dm644 "apps/desktop/native/$thumbnailer" "$tree/usr/share/doc/open-player/examples/$thumbnailer"
install -Dm644 "apps/desktop/native/$desktop" "$tree/usr/share/applications/$desktop"
install -Dm644 "apps/desktop/native/$mime" "$tree/usr/share/mime/packages/$mime"
desktop-file-validate "$tree/usr/share/applications/$desktop"
mkdir "$tree/DEBIAN"
cat > "$tree/DEBIAN/control" <<CONTROL
Package: open-player
Version: $version
Architecture: amd64
Maintainer: AreChen <AreChen@users.noreply.github.com>
Section: video
Priority: optional
Depends: bubblewrap (>= 0.8.0), libmpv2, libxkbcommon-x11-0, libxkbcommon0, libwayland-client0, libxcb1, libvulkan1, libfontconfig1, libssl3t64 | libssl3, pkexec
Description: Native desktop media player built with Rust, GPUI Fast and libmpv
CONTROL
# The deb continues to use system libmpv.
dpkg-deb --root-owner-group --build "$tree" "$bundle/deb/$stem"_amd64.deb
export OUTPUT="$bundle/appimage/${stem}_amd64.AppImage"
tool="$work/linuxdeploy"
curl --fail --location --retry 3 --retry-all-errors -o "$tool" \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo "c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  $tool" | sha256sum --check --status
chmod +x "$tool"
export APPIMAGE_EXTRACT_AND_RUN=1
appdir="$work/AppDir"
install -Dm644 "$tree/usr/share/mime/packages/$mime" "$appdir/usr/share/mime/packages/$mime"
install -Dm755 "$target/release/openplayer-mcp" "$appdir/usr/bin/openplayer-mcp"
install -Dm644 "$tree/usr/share/doc/open-player/copyright" "$appdir/usr/share/doc/open-player/copyright"
install -Dm644 "$tree/usr/share/doc/open-player/NOTICE" "$appdir/usr/share/doc/open-player/NOTICE"
install -Dm644 "$tree/usr/share/doc/open-player/examples/$thumbnailer" "$appdir/usr/share/doc/open-player/examples/$thumbnailer"
runtime="${OPENPLAYER_APPIMAGE_RUNTIME:-$work/runtime}"
if [[ -z "${OPENPLAYER_APPIMAGE_RUNTIME:-}" ]]; then
  bash apps/desktop/scripts/build-media-runtime.sh "$runtime"
  check_variant "$runtime/lib/libmpv.so.2"
fi
# linuxdeploy excludes PipeWire. A DT_NEEDED entry still prevents the loader
# from starting mpv on PulseAudio-only desktops, before it can select audio.
mpv_deps=$(LC_ALL=C LD_LIBRARY_PATH="$runtime/lib" ldd "$runtime/lib/libmpv.so.2")
pipewire=libpipewire-0.3.so.0
pipewire_client=
if grep -Fq "$pipewire =>" <<< "$mpv_deps"; then
  pipewire_client=$(awk -v soname="$pipewire" '$1 == soname {print $3; exit}' <<< "$mpv_deps")
  [[ "$pipewire_client" == /* && -s "$pipewire_client" ]] || { echo "Missing $pipewire" >&2; exit 1; }
  install -Dm644 "$pipewire_client" "$appdir/usr/lib/$pipewire"
  install -Dm644 /usr/share/doc/libpipewire-0.3-0*/copyright "$appdir/usr/share/doc/pipewire/copyright"
fi
if [[ "$vulkan" == 1 ]]; then
  # Only this AppImage has the private render API. Keep the same executable
  # for the deb and do not rely on inherited APPDIR or launch environment.
  install -Dm644 /dev/null "$appdir/usr/lib/openplayer-vulkan-v1"
fi
LD_LIBRARY_PATH="$runtime/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  "$tool" --appdir "$appdir" --library "$runtime/lib/libmpv.so.2" --executable "$target/release/openplayer-desktop" \
  --desktop-file "$tree/usr/share/applications/$desktop" --icon-file "$tree/usr/share/icons/hicolor/128x128/apps/openplayer.png" --output appimage
test -f "$appdir/usr/lib/libavcodec.so.63"
test -f "$appdir/usr/lib/libplacebo.so.387"
if [[ -n "$pipewire_client" ]]; then
  test -s "$appdir/usr/lib/$pipewire"
fi
if [[ "$vulkan" == 1 ]]; then
  # Bundle the distribution loader so lack of a system loader does not stop
  # the app from starting and using software video. Drivers stay on the host.
  test -s "$appdir/usr/lib/libvulkan.so.1"
fi
check_variant "$appdir/usr/lib/libmpv.so.2"
LD_LIBRARY_PATH="$appdir/usr/lib" python3 apps/desktop/scripts/check-media-runtime.py "$appdir/usr/lib/libmpv.so.2"
test -s "$OUTPUT"
