#!/usr/bin/env bash
# Private, offline application builds. Run only on trusted local build outputs.
set -euo pipefail
export LC_ALL=C

if [[ $# -lt 3 || $# -gt 4 ]]; then
  echo "Usage: bash export-local.sh REPO BIN_DIR MEDIA_PREFIX [OUTPUT.flatpak]" >&2
  exit 2
fi
if [[ $# == 4 ]]; then
  if [[ $4 != *.flatpak || -e $4 || -e $4.sha256 ]]; then
    echo "Choose a new .flatpak file and checksum destination" >&2
    exit 2
  fi
  unset OPENPLAYER_FLATPAK_ISOLATION_TEST OPENPLAYER_FLATPAK_DESKTOP_TEST
fi
root=$(cd "$(dirname "$0")/../../../.." && pwd)
repo=$(realpath -m "$1")
bin=$(realpath "$2")
media=$(realpath "$3/lib")
app=io.github.AreChen.OpenPlayerLab
platform=org.freedesktop.Platform
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
stage=$work/build
files=$stage/files
test -e "$media/libmpv.so.2"

# The binaries are already built. No compilation or SDK download is needed.
flatpak build-init "$stage" "$app" "$platform" "$platform" 25.08
for name in openplayer-desktop openplayer-mcp; do
  install -Dm755 "$bin/$name" "$files/bin/$name"
done
if [[ -n ${OPENPLAYER_FLATPAK_ISOLATION_TEST:-} ]]; then
  install -Dm755 "$OPENPLAYER_FLATPAK_ISOLATION_TEST" "$files/bin/openplayer44-isolation-test"
fi
if [[ -n ${OPENPLAYER_FLATPAK_DESKTOP_TEST:-} ]]; then
  install -Dm755 "$OPENPLAYER_FLATPAK_DESKTOP_TEST" "$files/bin/openplayer-desktop-test"
fi

# Keep the project's libmpv / FFmpeg stack together. Resolve additional missing
# SONAMEs in the actual platform; do not ship the host loader, libc or drivers.
declare -A libs
LD_LIBRARY_PATH="$media" ldd "$bin/openplayer-desktop" > "$work/host"
while read -r name arrow path _; do
  [[ $arrow == '=>' && $path == /* && $name != */* ]] || continue
  libs[$name]=$path
  if [[ $path == "$media/"* ]]; then
    install -Dm755 "$path" "$files/lib/$name"
  fi
done < "$work/host"
test -e "$files/lib/libmpv.so.2"
while :; do
  flatpak build --runtime --env=LD_LIBRARY_PATH=/app/lib "$stage" \
    /usr/bin/ldd /app/bin/openplayer-desktop > "$work/needed"
  mapfile -t missing < <(awk '$2 == "=>" && $3 == "not" && $4 == "found" { print $1 }' "$work/needed" | sort -u)
  ((${#missing[@]})) || break
  for name in "${missing[@]}"; do
    if [[ -z ${libs[$name]:-} || -e $files/lib/$name ]]; then
      echo "Unresolved platform dependency: $name" >&2
      exit 1
    fi
    install -Dm755 "${libs[$name]}" "$files/lib/$name"
  done
done
# Match the native package. Only the versioned, project-built libmpv offers
# this API, and Mesa or other drivers must still negotiate it at runtime.
if LC_ALL=C grep -aFq 'openplayer-vulkan-v1' "$files/lib/libmpv.so.2"; then
  install -Dm644 /dev/null "$files/lib/openplayer-vulkan-v1"
elif [[ $? != 1 ]]; then
  echo "Cannot inspect packaged libmpv" >&2
  exit 1
fi
flatpak build --runtime "$stage" /app/bin/openplayer-desktop --version
flatpak build --runtime "$stage" /usr/bin/python3 - /app/lib/libmpv.so.2 \
  < "$root/apps/desktop/scripts/check-media-runtime.py"

native=$root/apps/desktop/native
install -Dm644 "$native/icons/128x128.png" "$files/share/icons/hicolor/128x128/apps/$app.png"
install -Dm644 "$native/dev.openplayer.app.desktop" "$files/share/applications/$app.desktop"
sed -i -e "s/^Icon=.*/Icon=$app/" -e 's/^Name=.*/Name=OpenPlayer Lab/' \
  -e "s/^StartupWMClass=.*/StartupWMClass=$app/" \
  "$files/share/applications/$app.desktop"
install -Dm644 -t "$files/share/licenses/$app" "$root/LICENSE" "$root/NOTICE"
flatpak build-finish --command=openplayer-desktop \
  --socket=wayland --socket=fallback-x11 --socket=pulseaudio --device=dri \
  --talk-name=org.freedesktop.portal.Flatpak "$stage"
flatpak build-export "$repo" "$stage" lab
if [[ $# == 4 ]]; then
  # No public update URL is associated with a side-loaded lab bundle.
  flatpak build-bundle "$repo" "$4" "$app" lab
  (cd "$(dirname "$4")" && sha256sum -- "$(basename "$4")") > "$4.sha256"
fi
