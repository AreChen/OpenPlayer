# Sourced by build-media-runtime.sh on Intel macOS only.
# The signed support bundle has no development headers or pkg-config files.
# Link only these three ABI-matched libraries and their transitive dependencies.
support=$2
# libplacebo's stub entry points include vulkan.h even with Vulkan disabled.
source_tree https://codeload.github.com/KhronosGroup/Vulkan-Headers/tar.gz/refs/tags/v1.4.321 \
  7c1874f9186d9e7d5245e279cdccaa77a66ed8f52871b428630aeb771dc7623c placebo/3rdparty/Vulkan-Headers
python3 -m venv "$build/tools"
export PATH="$build/tools/bin:$PATH"
python3 -m pip install --disable-pip-version-check meson==1.9.1 ninja==1.13.0 jinja2==3.1.6
command -v pkg-config
fetch https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/macosx/nasm-2.16.03-macosx.zip \
  0d29bcd8a5fc617333f4549c7c1f93d1866a4a0915c40359e0a8585bb1a5aa75 nasm.zip
unzip -qj nasm.zip nasm-2.16.03/nasm -d "$build/tools/bin"
chmod +x "$build/tools/bin/nasm"
export LDFLAGS="-Wl,-headerpad_max_install_names"
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"

pc() {
  cat > "$prefix/lib/pkgconfig/$1.pc" <<EOF
Name: $1
Description: $1 for OpenPlayer
Version: $2
Libs: -L$prefix/lib -l$3
Cflags: -I$prefix/include
EOF
}
for lib in libass.9 libx264.165 libx265.216; do
  test -f "$support/$lib.dylib"
  ln -s "$support/$lib.dylib" "$prefix/lib/${lib%.*}.dylib"
done
source_tree https://codeload.github.com/libass/libass/tar.gz/refs/tags/0.17.4 \
  c287d180d93dc9c9021872574b618ac49027e84cc90e1289318b1ee68bb42251 ass
mkdir -p "$prefix/include/ass"
cp ass/libass/ass.h ass/libass/ass_types.h "$prefix/include/ass/"
pc libass 0.17.4 ass
fetch https://raw.githubusercontent.com/mirror/x264/b35605ace3ddf7c1a5d67a2eb553f034aef41d55/x264.h \
  cec084bdb3cd2330800d0726bdbd99d91112df3fdb6d79f94e15ba67808b715c "$prefix/include/x264.h"
printf '#define X264_BIT_DEPTH 0\n#define X264_CHROMA_FORMAT 0\n' > "$prefix/include/x264_config.h"
pc x264 0.165.3222 x264
fetch https://raw.githubusercontent.com/Multicorewareinc/x265/e444744/source/x265.h \
  cbef2ef491146a2d6c2358e8e89b9548b945782973ab74204bacdc6aad5d18ac "$prefix/include/x265.h"
echo '#define X265_BUILD 216' > "$prefix/include/x265_config.h"
pc x265 4.2 x265

# mpv exposes the osc and ytdl options used by the host only with Lua enabled.
source_tree https://www.lua.org/ftp/lua-5.2.4.tar.gz \
  b9e2e4aad6789b3b63a056d442f7b39f0ecfca3ae0f1fc0ae4e9614401b69f4b lua
make -C lua/src -j "$jobs" MYCFLAGS="-fPIC -DLUA_USE_MACOSX" liblua.a
cp lua/src/liblua.a "$prefix/lib/"
cp lua/src/{lua,luaconf,lualib,lauxlib}.h "$prefix/include/"
pc lua5.2 5.2.4 lua
source_tree https://code.videolan.org/videolan/dav1d/-/archive/1.6.0/dav1d-1.6.0.tar.bz2 \
  5df52713ac44bb3465aa423ff6000974a783ff09d6b0bff4099488ea30bdc061 dav1d
meson_install dav1d -Denable_tools=false -Denable_tests=false -Denable_examples=false
