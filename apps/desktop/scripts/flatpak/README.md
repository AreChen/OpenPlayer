# Linux private Flatpak tests

These scripts test the installed application, its media workers and upgrades on
a local filesystem. They use `io.github.AreChen.OpenPlayerLab` on branch `lab`
with separate app data. The player runs offline. The desktop entry forwards
selected files through the document portal. The package grants no home or host
filesystem access and cannot run host commands. Test media should be generated
locally.

Use trusted Linux x86-64 builds of `openplayer-desktop` and `openplayer-mcp`
from the same build environment. The scripts inspect the binaries with `ldd`.
Point `MEDIA_PREFIX` at a [project media runtime](../build-media-runtime.sh)
containing `lib/libmpv.so.2`. The export checks the versions of libmpv and
FFmpeg inside the Freedesktop Platform. Host dependencies copied into the
private package are specific to the build environment.

## Test a same-origin upgrade

Run from the repository root on Linux with Flatpak, the Flatpak Spawn portal,
`dbus-run-session`, FFmpeg with libx264, `file` and standard GNU tools.
The script downloads the signed Freedesktop Platform 25.08 to a temporary
user installation and removes the test installation on exit. The application
remote is unsigned, private and local to this test.

```bash
bash apps/desktop/scripts/flatpak/test-upgrade.sh "$OLD_BIN_DIR" "$NEW_BIN_DIR" "$MEDIA_PREFIX"
```

The script installs A, exports B to the same remote, runs `flatpak update`,
checks the commit, origin, executable version and a saved configuration marker,
then creates a thumbnail from a synthetic H.264 clip.

For the worker and desktop integration tests, also run
`cargo test --locked --no-run --lib -p openplayer-isolation -p openplayer-desktop`
on B and export the two resulting executable paths as
`OPENPLAYER_FLATPAK_ISOLATION_TEST` and `OPENPLAYER_FLATPAK_DESKTOP_TEST`,
respectively. Only B in the upgrade test gets the test binaries.

## Build a standalone test bundle

Use a scratch repository and an installed Freedesktop Platform 25.08. An output
filename ending in `.flatpak` creates the bundle and a SHA-256 file. This mode
excludes test binaries.

```bash
bash apps/desktop/scripts/flatpak/export-local.sh "$PRIVATE_REPO" "$NEW_BIN_DIR" "$MEDIA_PREFIX" OpenPlayerLab.flatpak
sha256sum -c OpenPlayerLab.flatpak.sha256
flatpak install --user ./OpenPlayerLab.flatpak
flatpak run --user io.github.AreChen.OpenPlayerLab//lab --version
flatpak run --user --file-forwarding io.github.AreChen.OpenPlayerLab//lab @@ "$PWD/fixture.mp4" @@
```

The bundle has no public update remote. It requires the platform and the
appropriate graphics extensions on the destination system. A user installing
this private bundle receives no automatic updates from the GitHub release
channel. Remove the test installation with
`flatpak uninstall --user io.github.AreChen.OpenPlayerLab//lab`.

## Opening user files

This private test needs a working desktop file chooser, document portal with its FUSE mount, Flatpak Spawn portal and a kernel supporting [Landlock ABI 3](../../../../crates/openplayer-isolation/src/flatpak/landlock.rs). Open the media browser and choose a file or grant a folder explicitly. A file grant does not include siblings. Preview and playback receive read-only input descriptors. The [worker launcher](../../../../crates/openplayer-isolation/src/flatpak.rs) requests another sandbox without network access. A missing isolation prerequisite must leave media closed.

Under **Settings → Storage & cache → Transfer settings**, use a new JSON file to transfer language, built-in appearance and shared shortcuts. Confirm in the receiving profile. Playback history, folders, permissions, service credentials and plugin packages stay in their original profile. The lab bundle is for local tests only. See the [distribution plan](../../../../docs/architecture/roadmap-4.4.md#6-windows-and-linux-store-rollout) before starting any public submission.
