# Video thumbnails in the file manager

A file association decides which app opens a video. The desktop picks a thumbnail provider separately and may cache a previous result. These integrations never add an item to the playlist or playback history.

## Windows File Explorer

On an interactive install, enable video thumbnails on the first page. OpenPlayer can handle MP4, M4V, MOV, MKV and WebM where the slot is free or uses the Windows property handler. Setup leaves other providers in place. Updates retain the selection. Uninstall restores the previous user entry when OpenPlayer still owns it.

If an administrator runs Windows with UAC disabled, Windows ignores per-user COM registrations in that context. Setup explains that Windows will handle previews and restores the previous handler on upgrade. It never registers the DLL machine-wide. On such a system a codec unsupported by the Windows provider may still show an icon.

The [stream provider](../../tools/windows-thumbnail-provider/README.md) tries Media Foundation first. When decoding fails it can send bounded ranges of the same stream to a dedicated AppContainer preview worker. The worker gets no file path or sibling access. The provider limits requests to 256 KiB per block and 32 MiB in total, with a 2.5 s worker watchdog. A failure to start the sandbox leaves the fallback unavailable. Media Foundation and Explorer caching run outside that worker.

To check the result, use large icons with thumbnails enabled and a newly named local file. An in-process provider test verifies decoding and cannot establish which component Explorer chose. See the [Microsoft description of per-user class registration](https://learn.microsoft.com/en-us/windows/win32/sysinfo/merged-view-of-hkey-classes-root).

## Linux

KDE Dolphin can use its installed video preview plugin. Enable video previews in Dolphin and check the local file size limit. The Bazzite check uses the system's KIO thumbnail service. OpenPlayer installs no KDE plugin.

On desktops that read freedesktop thumbnailer entries, run the installed application once with the desired command. For an AppImage, use its stable absolute path in place of `openplayer-desktop`. Remove the entry before moving the executable.

```sh
openplayer-desktop --openplayer-thumbnailer install
openplayer-desktop --openplayer-thumbnailer remove
```

The [registrar](../../apps/desktop/native/src/player/shell_thumbnail/linux.rs) writes only `$XDG_DATA_HOME/thumbnailers/dev.openplayer.app.thumbnailer` (normally under `~/.local/share`). It preserves edited registrations. Debian and AppImage bundles include an example, with no automatic takeover. To test the generator in a fresh temporary directory, use a locally generated silent sample.

```sh
out=$(mktemp -d)
openplayer-desktop --openplayer-thumbnail "$PWD/test.mkv" "$out/test.png" 512
```

The PNG keeps the picture's aspect ratio. Request a positive size in pixels. The helper caps the longest edge at 1024. The [frame selector](../../apps/desktop/native/src/player/shell_thumbnail.rs) used here and by the Windows fallback tries 12% into the video, then 37% and 68% if needed to avoid a dark opening. Linux uses the sandboxed preview worker even with full access enabled for playback. A file manager that blocks the worker's namespace or cannot access the executable may decline this thumbnail. The helper never disables isolation to work around that.

## Finder

Finder keeps its native support for formats such as MP4. The [optional MKV Quick Look extension](../../apps/desktop/native/macos/quicklook/README.md) uses the bundled libmpv in an app-sandboxed extension. It requests a frame at 12% and rejects unrelated input. It requires a separately signed opt-in build and a matching system file type. The standard test DMG contains **no extension**. A standalone image or sandbox test does not verify Finder registration.
