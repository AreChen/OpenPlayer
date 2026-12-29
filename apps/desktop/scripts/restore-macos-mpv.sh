#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -sm)" != "Darwin arm64" ]]; then
  echo "Expected an Apple Silicon macOS runner" >&2
  exit 1
fi

unset HOMEBREW_NO_INSTALL_UPGRADE
brew install mpv ffmpeg libplacebo pkg-config
echo "OPENPLAYER_MPV_DIR=$(brew --prefix mpv)" >> "$GITHUB_ENV"
