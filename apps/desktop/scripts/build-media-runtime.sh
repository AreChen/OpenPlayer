#!/usr/bin/env bash
# Shared libraries for the AppImage and Intel DMG. The deb uses system libmpv.
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd)
prefix=$1
mkdir -p "$prefix/lib/pkgconfig" "$prefix/include"
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cd "$build"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
jobs=$(getconf _NPROCESSORS_ONLN)
fetch() {
  local url=$1 digest=$2 file=$3
  curl --fail --location --retry 3 --output "$file" "$url"
  echo "$digest  $file" | shasum -a 256 -c -
}
source_tree() {
  fetch "$1" "$2" archive
  mkdir -p "$3"
  tar -xf archive --strip-components=1 -C "$3"
}
meson_install() {
  local project=$1
  shift
  meson setup "$project-build" "$project" --prefix="$prefix" --libdir=lib \
    --buildtype=release --wrap-mode=nodownload --strip "$@"
  ninja -C "$project-build" -j "$jobs" install
}

source_tree https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz \
  1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433 ffmpeg
source_tree https://codeload.github.com/mpv-player/mpv/tar.gz/refs/tags/v0.42.0 \
  bcfebbfa2b65a6d88dc97ea18117831072373e38b5785a2afb874ed4df5070dd mpv
source_tree https://codeload.github.com/haasn/libplacebo/tar.gz/refs/tags/v7.387.0 \
  f9e62d3774a9c4cfd198ec3abaa88294aaade2e31c04d5ab02bcf4abc98b1df5 placebo
source_tree https://codeload.github.com/fastfloat/fast_float/tar.gz/refs/tags/v8.1.0 \
  4bfabb5979716995090ce68dce83f88f99629bc17ae280eae79311c5340143e1 placebo/3rdparty/fast_float

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    export LD_LIBRARY_PATH="$prefix/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    source_tree https://codeload.github.com/FFmpeg/nv-codec-headers/tar.gz/refs/tags/n12.1.14.0 \
      2fefaa227d2a3b4170797796425a59d1dd2ed5fd231db9b4244468ba327acd0b headers
    make -C headers PREFIX="$prefix" install
    # VC-1 skipped pictures can be a single byte. They cannot already contain
    # a four-byte start code. Recheck this patch on the next FFmpeg update.
    patch --batch --fuzz=0 -d ffmpeg -p1 <<'PATCH'
--- a/libavcodec/nvdec_vc1.c
+++ b/libavcodec/nvdec_vc1.c
@@ -130 +130 @@
-    marker_size = (size >= sizeof(marker) && AV_RB32(buffer) != marker) ? sizeof(marker) : 0;
+    marker_size = (size < sizeof(marker) || AV_RB32(buffer) != marker) ? sizeof(marker) : 0;
PATCH
    ff_opts=(--disable-programs --enable-gnutls --enable-ffnvcodec --enable-nvdec --enable-nvenc --enable-cuvid
      --enable-vaapi --enable-libdrm --enable-libopus --enable-libvpx --enable-libvorbis
      --enable-libmp3lame --enable-libass --enable-libsoxr --enable-libxml2)
    mp_opts=(-Dcuda-hwaccel=enabled -Dvaapi=enabled -Dalsa=enabled -Dpulse=enabled)
    ;;
  Darwin-x86_64)
    source "$scripts/intel-media-deps.sh"
    ff_opts=(--disable-ffplay --disable-ffprobe --enable-securetransport --enable-videotoolbox --enable-audiotoolbox
      --extra-ldflags=-Wl,-headerpad_max_install_names)
    # GPUI owns the window and clipboard. mpv 0.42's Swift UI needs MetalLayer
    # from its Vulkan backend. Keep only the string helpers needed by CoreAudio
    # and Foundation for the AVFoundation output when omitting that UI.
    python3 - <<'PY'
from pathlib import Path
meson = Path("mpv/meson.build")
source = meson.read_text()
anchor = "if features['coreaudio']\n    dependencies += coreaudio\n"
if source.count(anchor) != 1:
    raise SystemExit("Recheck the libmpv CoreAudio build rules")
meson.write_text(source.replace(anchor, anchor + """    if not features['cocoa']
        sources += files('osdep/utils-mac.c')
        dependencies += dependency('appleframeworks', modules: ['Foundation'])
    endif
"""))
PY
    mp_opts=(-Dcocoa=disabled -Dswift-build=disabled -Dcoreaudio=enabled)
    ;;
  *) echo "Unsupported media runtime target" >&2; exit 1 ;;
esac

(
  cd ffmpeg
  ./configure --prefix="$prefix" --enable-shared --disable-static --enable-gpl --enable-version3 \
    --disable-doc --disable-debug --disable-vulkan --enable-libdav1d \
    --enable-libx264 --enable-libx265 "${ff_opts[@]}" || { tail -80 ffbuild/config.log; exit 1; }
  make -j "$jobs"
  make install
)
# The desktop uses libmpv's sw render API on both platforms. Decode remains hardware capable.
meson_install placebo -Ddemos=false -Dvulkan=disabled -Dopengl=disabled \
  -Dglslang=disabled -Dshaderc=disabled -Dunwind=disabled
meson_install mpv -Dcplayer=false -Dlibmpv=true -Dgl=disabled -Dvulkan=disabled \
  -Dlua=enabled -Djavascript=disabled -Dmanpage-build=disabled "${mp_opts[@]}"
pkg-config --modversion libavcodec libplacebo mpv
