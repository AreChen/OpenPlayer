#!/usr/bin/env bash
# Cross-build an optional Windows x64 libmpv runtime from Linux or WSL.
# Only the temporary build tree is mounted in the compiler container.
set -euo pipefail
out=${1:?usage: build-windows-vulkan.sh OUTPUT_DIRECTORY}
sources=$(cd "$(dirname "$0")/vulkan" && pwd)
image=ghcr.io/btbn/ffmpeg-builds/win64-lgpl@sha256:f1267d6df471eae4315983dbbe70cff8af7f2b5b120857b2f4a3a2bb3f343920
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN)}
[[ $jobs =~ ^[1-9][0-9]*$ ]] || exit 2
if ((jobs > 16)); then jobs=16; fi
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

source_tree() {
  local url=$1 digest=$2 name=$3 archive="$work/archive"
  if [[ -n ${OPENPLAYER_SOURCE_CACHE:-} && -f "$OPENPLAYER_SOURCE_CACHE/$digest" ]]; then
    archive="$OPENPLAYER_SOURCE_CACHE/$digest"
  else
    curl --fail --location --retry 3 --retry-all-errors "$url" -o "$archive"
  fi
  echo "$digest  $archive" | sha256sum -c -
  mkdir -p "$name"
  tar -xf "$archive" --strip-components=1 -C "$name"
}
source "$sources/sources.sh"
patch --batch --fuzz=0 -d ffmpeg -p1 < "$sources/nvdec-vc1.patch"
patch --batch --fuzz=0 -d ffmpeg -p1 < "$sources/ffmpeg-vulkan-extent.patch"
patch --batch --fuzz=0 -d mpv -p1 < "$sources/mpv-vulkan.patch"
patch --batch --fuzz=0 -d mpv -p1 < "$sources/mpv-win32.patch"
cp "$sources/win32.c" mpv/video/out/vulkan/openplayer.c
cp "$sources/offscreen.h" mpv/video/out/vulkan/openplayer-offscreen.h

# Some Docker installations run as root. Ensure that all temporary files are
# removable by the caller and copy just the audited runtime to the staging area.
docker run --rm -i --network=none -v "$work:/work" -w /work \
  -e JOBS="$jobs" -e OWNER="$(id -u):$(id -g)" "$image" bash -es <<'BUILD'
set -eo pipefail
trap 'chown -R "$OWNER" /work' EXIT
cd /work/ffmpeg
# The image exports compiler, codec and library flags as lists of arguments.
# shellcheck disable=SC2086
./configure --prefix="$FFBUILD_PREFIX" --pkg-config-flags=--static $FFBUILD_TARGET_FLAGS $FF_CONFIGURE \
  --extra-cflags="$FF_CFLAGS" --extra-cxxflags="$FF_CXXFLAGS" \
  --extra-libs="$FF_LIBS" --extra-ldflags="$FF_LDFLAGS" --extra-ldexeflags="$FF_LDEXEFLAGS" \
  --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM" \
  --enable-static --disable-shared --disable-doc --disable-programs \
  --disable-librav1e --disable-librsvg --disable-openal
grep -Fx '#define CONFIG_GPL 0' config.h
grep -Fx '#define CONFIG_NONFREE 0' config.h
make -j"$JOBS"
make install
cd /work/mpv
meson setup build --cross-file /cross.meson --buildtype=release --wrap-mode=nodownload \
  --prefer-static --default-library=shared \
  -Dc_link_args="$FF_LIBS -L$FFBUILD_PREFIX/lib -liconv" \
  -Dcpp_link_args="$FF_LIBS -L$FFBUILD_PREFIX/lib -liconv" \
  -Dlibmpv=true -Dcplayer=false -Dtests=false -Dgpl=false -Dmanpage-build=disabled \
  -Dlua=disabled -Djavascript=disabled -Dwin32-smtc=disabled -Dsubrandr=disabled \
  -D{d3d11,iconv,lcms2,libcurl,vulkan}=enabled
ninja -C build -j"$JOBS"
"${FFBUILD_CROSS_PREFIX}strip" -o /work/libmpv-2.dll build/libmpv-2.dll
"${FFBUILD_CROSS_PREFIX}objdump" -p /work/libmpv-2.dll > /work/exports.txt
grep 'DLL Name:' /work/exports.txt
grep -w openplayer_vulkan_win32_v1 /work/exports.txt
grep -w mpv_render_context_create /work/exports.txt
BUILD

cp libmpv-2.dll mpv/build/libmpv.dll.a mpv/LICENSE.LGPL "$out/"
cd "$out"
sha256sum libmpv-2.dll libmpv.dll.a LICENSE.LGPL > runtime.sha256
cat runtime.sha256
