# shellcheck shell=bash
# Source pins shared by the Windows and Linux libmpv builds.
source_tree https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz \
  1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433 ffmpeg
source_tree https://codeload.github.com/mpv-player/mpv/tar.gz/refs/tags/v0.42.0 \
  bcfebbfa2b65a6d88dc97ea18117831072373e38b5785a2afb874ed4df5070dd mpv
