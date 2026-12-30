#!/usr/bin/env bash
# Shared libraries for the AppImage. The deb uses system libmpv.
set -euo pipefail
prefix=$1
sources=$(cd "$(dirname "$0")" && pwd)/linux
mkdir -p "$prefix/lib/pkgconfig" "$prefix/include"
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cd "$build"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
jobs=$(getconf _NPROCESSORS_ONLN)
fetch() {
  local url=$1 digest=$2 file=$3
  curl --fail --location --retry 3 --retry-all-errors --output "$file" "$url"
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
    # The local playback worker has DRM render nodes but no X11 or Wayland
    # socket. Require mpv's standalone VA display, not just FFmpeg's VA codec.
    mp_opts=(-Dcuda-hwaccel=enabled -Dvaapi=enabled -Ddrm=enabled -Dvaapi-drm=enabled
      -Dalsa=enabled -Dpulse=enabled)
    ;;
  *) echo "Unsupported media runtime target" >&2; exit 1 ;;
esac

vk=disabled
vk_ffmpeg=--disable-vulkan
if [[ ${OPENPLAYER_BUILD_VULKAN:-1} == 1 ]]; then
  # Ubuntu 24.04 ships older headers than mpv and FFmpeg require. Build a
  # matched SDK for linking only. Package the distro loader, never the ICD.
  python3 -c 'import jinja2'
  source_tree https://codeload.github.com/KhronosGroup/Vulkan-Headers/tar.gz/refs/tags/v1.4.337 \
    13845b9dc873758cdc1f2be6219f7fc99afea0a2c80586043b5bb435b99e590b placebo/3rdparty/Vulkan-Headers
  source_tree https://codeload.github.com/KhronosGroup/Vulkan-Loader/tar.gz/refs/tags/v1.4.337 \
    54190037642f503e6e2c0b6e1f6e8c6647dcab55c469bd067ba285eb35472ed1 loader
  sdk="$build/sdk"
  for src in placebo/3rdparty/Vulkan-Headers loader; do
    cmake -S "$src" -B "$src-build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
      -DCMAKE_PREFIX_PATH="$sdk" -DCMAKE_INSTALL_PREFIX="$sdk" -DCMAKE_INSTALL_LIBDIR=lib \
      -DBUILD_TESTS=OFF -DUPDATE_DEPS=OFF
    cmake --build "$src-build" --parallel "$jobs" --target install
  done
  export PKG_CONFIG_PATH="$sdk/lib/pkgconfig:$PKG_CONFIG_PATH"
  pkg-config --print-errors --exists 'vulkan >= 1.4.309' glslang
  # FFmpeg 9.1 requests device-maximum video sessions even for small
  # pictures. Restrict the change to RADV and SPS-sized frame pools.
  patch --batch --fuzz=0 -d ffmpeg -p1 < "$sources/ffmpeg-vulkan-extent.patch"
  patch --batch --fuzz=0 -d mpv -p1 < "$sources/mpv-vulkan.patch"
  cp "$sources/openplayer-vulkan.c" mpv/video/out/vulkan/openplayer.c
  # A workstation with libmpv-dev may pull in optional backends absent from
  # the release image. Match its native FFmpeg HTTPS and audio backends.
  # GPUI owns Wayland. libmpv uses the render node, never its own display.
  ff_opts+=(--disable-libcurl)
  mp_opts+=(-Dlibcurl=disabled -Dcdda=disabled -Ddvdnav=disabled -Ddvda=disabled
    -Dcaca=disabled -Dsixel=disabled -Djack=disabled -Drubberband=disabled
    -Dwayland=disabled)
  vk=enabled
  vk_ffmpeg=--enable-vulkan
fi
(
  cd ffmpeg
  ./configure --prefix="$prefix" --enable-shared --disable-static --enable-gpl --enable-version3 \
    --disable-doc --disable-debug "$vk_ffmpeg" --enable-libdav1d \
    --enable-libx264 --enable-libx265 "${ff_opts[@]}" || { tail -80 ffbuild/config.log; exit 1; }
  make -j "$jobs"
  make install
)
# The stock build retains hardware decoding and the software render API.
meson_install placebo -Ddemos=false -Dvulkan="$vk" -Dopengl=disabled \
  -Dglslang="$vk" -Dshaderc=disabled -Dunwind=disabled
meson_install mpv -Dcplayer=false -Dlibmpv=true -Dgl=disabled -Dvulkan="$vk" \
  -Dlua=enabled -Djavascript=disabled -Dmanpage-build=disabled "${mp_opts[@]}"
pkg-config --modversion libavcodec libplacebo mpv
