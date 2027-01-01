#!/usr/bin/env bash
# From a clean source tree on x86_64 Linux. Use the same version's extracted
# release AppDir and a staged Ubuntu 24.04 root, never the builder's /usr/lib.
set -euo pipefail
app=${1:?extracted OpenPlayer AppDir}
noble=${2:?staged Ubuntu 24.04 root}
dest=${3:?output directory}
here=$(dirname "$0")
version=$(cargo metadata --no-deps --format-version=1 | jq -r '.packages[]|select(.name=="openplayer-desktop")|.version')
[[ $(uname -m) == x86_64 && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ -f $app/usr/lib/libmpv.so.2 && -f $noble/etc/fonts/fonts.conf ]]
cargo build --locked --release -p openplayer-desktop --features snap-store --bin openplayer-desktop
target=$(cargo metadata --no-deps --format-version=1 | jq -r .target_directory)
tree=$(mktemp -d)
trap 'rm -rf -- "$tree"' EXIT
mkdir -p "$dest" "$tree"/{meta/gui,gpu-2404,etc,snap/command-chain}
cp -a "$app/usr" "$tree/"
install -m755 "$target/release/openplayer-desktop" "$tree/usr/bin/"
strip --strip-unneeded "$tree/usr/bin/openplayer-desktop"
install -m644 "$app/openplayer.png" "$tree/meta/gui/icon.png"
install -m644 "$here/openplayer-ai.desktop" "$tree/meta/gui/"
install -m755 "$here/gpu-wrapper" "$tree/snap/command-chain/gpu-2404-wrapper"
sed "s/@VERSION@/$version/" "$here/snap.yaml.in" >"$tree/meta/snap.yaml"
for lib in GLX.so.0 GLdispatch.so.0 harfbuzz.so.0 fribidi.so.0 fontconfig.so.1 \
    pipewire-0.3.so.0 asound.so.2 xcb-dri3.so.0 X11-xcb.so.1 X11.so.6 xcb.so.1 \
    GL.so.1 EGL.so.1 xcb-xfixes.so.0 xcb-xinput.so.0 xcb-randr.so.0 Xinerama.so.1 \
    Xi.so.6 Xcursor.so.1 wayland-egl.so.1 wayland-cursor.so.0 wayland-client.so.0; do
    install -m644 "$noble/usr/lib/x86_64-linux-gnu/lib$lib" "$tree/usr/lib/lib$lib"
done
for data in alsa X11 fontconfig fonts; do
    cp -a "$noble/usr/share/$data" "$tree/usr/share/"
done
cp -a "$noble/etc/fonts" "$tree/etc/"
for link in "$tree"/etc/fonts/conf.d/*; do
    [[ -L "$link" ]] || continue
    src=$(readlink "$link")
    case "$src" in
        /usr/share/fontconfig/conf.avail/*) src="$noble$src" ;;
        ../conf.avail/*) src="$noble/etc/fonts/conf.d/$src" ;;
        *) exit 1 ;;
    esac
    install -m644 "$src" "$link"
done
for pkg in libglx0 libglvnd0 libharfbuzz0b libfribidi0 libfontconfig1 libpipewire-0.3-0t64 \
    libasound2t64 libxcb-dri3-0 libx11-xcb1 libx11-6 libxcb1 libgl1 libegl1 libxcb-xfixes0 \
    libxcb-xinput0 libxcb-randr0 libxinerama1 libxi6 libxcursor1 libwayland-egl1 \
    libwayland-cursor0 libwayland-client0 libasound2-data libx11-data xkb-data \
    fontconfig-config fonts-dejavu-core fonts-dejavu-mono; do
    install -Dm644 "$noble/usr/share/doc/$pkg/copyright" "$tree/usr/share/doc/$pkg/copyright"
done
# Ship the actual application sources including the Snap-only worker policy.
# Use a clean export so that build caches and untracked files cannot leak.
tar -cf "$tree/usr/share/doc/open-player/source.tar" Cargo.toml Cargo.lock LICENSE NOTICE \
    rust-toolchain.toml apps/desktop/native apps/desktop/scripts/snap crates tools/plugin-cli vendor/gpui-fast-apple
# AppImage extraction and mktemp both honor a private build umask.
chmod -R a+rX "$tree"
snap pack --check-skeleton "$tree"
snap pack --compression=xz "$tree" "$dest"
