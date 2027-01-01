#!/usr/bin/env bash
# Exercise a real Flatpak remote without touching the normal user installation.
set -euo pipefail
if [[ $# -ne 3 ]]; then
  echo "Usage: bash test-upgrade.sh OLD_BIN_DIR NEW_BIN_DIR MEDIA_PREFIX" >&2
  exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
old=$(realpath "$1")
new=$(realpath "$2")
media=$(realpath "$3")
if cmp -s "$old/openplayer-desktop" "$new/openplayer-desktop"; then
  echo "Expected two distinct OpenPlayer builds" >&2
  exit 2
fi
app=io.github.AreChen.OpenPlayerLab
ref=$app//lab
remote=openplayer-lab
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
export HOME=$lab/home FLATPAK_USER_DIR=$lab/flatpak FLATPAK_SYSTEM_DIR=$lab/system
export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share XDG_CACHE_HOME=$HOME/.cache
export XDG_RUNTIME_DIR=$lab/run TMPDIR=$lab/tmp
mkdir -m700 "$HOME" "$FLATPAK_USER_DIR" "$FLATPAK_SYSTEM_DIR" "$XDG_RUNTIME_DIR" "$TMPDIR"
unset DBUS_SESSION_BUS_ADDRESS
flatpak --user remote-add flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak --user install --noninteractive --no-related flathub org.freedesktop.Platform//25.08

run() {
  dbus-run-session -- flatpak run --user "$@"
}
verify() {
  local source=$1 actual expected
  expected=$(LD_LIBRARY_PATH="$media/lib" "$source/openplayer-desktop" --version)
  actual=$(run "$ref" --version)
  [[ $actual == "OpenPlayer "* && $actual == "$expected" ]]
  [[ $(flatpak --user info --show-origin "$ref") == "$remote" ]]
  [[ $(flatpak --user info --show-commit "$ref") == "$(flatpak --user remote-info --show-commit "$remote" "$ref")" ]]
  echo "$actual via $remote at $(flatpak --user info --show-commit "$ref")"
}

# Only the private, temporary file remote is unsigned. The Platform is verified.
(
  unset OPENPLAYER_FLATPAK_ISOLATION_TEST OPENPLAYER_FLATPAK_DESKTOP_TEST
  bash "$here/export-local.sh" "$lab/repo" "$old" "$media"
)
flatpak --user remote-add --no-gpg-verify "$remote" "$lab/repo"
flatpak --user install --noninteractive --no-related --no-deps "$remote" "$ref"
verify "$old"
first=$(flatpak --user info --show-commit "$ref")
run --command=sh "$ref" -es <<'SH'
  test "$FLATPAK_ID" = io.github.AreChen.OpenPlayerLab
  mkdir -p "$XDG_CONFIG_HOME"
  echo preserved > "$XDG_CONFIG_HOME/update-test"
SH
bash "$here/export-local.sh" "$lab/repo" "$new" "$media"
flatpak --user update --noninteractive --no-related --no-deps "$ref"
verify "$new"
[[ $(flatpak --user info --show-commit "$ref") != "$first" ]]
run --command=sh "$ref" -es <<'SH'
  test "$(cat "$XDG_CONFIG_HOME/update-test")" = preserved
SH
echo 'Same-origin upgrade and app configuration retention passed.'

# Only generated media enters the sandbox. Normal installations and user files
# are outside the private Flatpak data directory.
data=$HOME/.var/app/$app/data
mkdir -p "$data"
ffmpeg -nostdin -loglevel error -f lavfi -i testsrc2=size=480x270:rate=10 \
  -t 3 -an -c:v libx264 -preset ultrafast "$data/fixture.mp4"
run "$ref" --openplayer-thumbnail "$data/fixture.mp4" "$data/thumbnail.png" 256
file "$data/thumbnail.png" | grep 'PNG image data'

if [[ -n ${OPENPLAYER_FLATPAK_ISOLATION_TEST:-} ]]; then
  run --command=openplayer44-isolation-test "$ref" --test-threads=1 --nocapture
  run --command=openplayer44-isolation-test "$ref" --ignored --nocapture \
    --exact linux::tests::flatpak_sandbox_workers | tee "$lab/worker.log"
  grep -Fq 'test result: ok. 1 passed' "$lab/worker.log"
fi
if [[ -n ${OPENPLAYER_FLATPAK_DESKTOP_TEST:-} ]]; then
  run --env=OPENPLAYER_TEST_BWRAP=1 --command=openplayer-desktop-test "$ref" \
    --test-threads=1 --ignored --nocapture sandboxed_playback_resizes_and_seeks_while_paused \
    distribution::tests::packaged_flatpak_detects_source \
    worker_reads_only_the_granted_fixture_and_releases_on_timeout \
    live_caption_clock_matches_individual_queries | tee "$lab/desktop.log"
  grep -Fq 'test result: ok. 4 passed' "$lab/desktop.log"
fi
