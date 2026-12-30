# Desktop architecture

[OpenPlayer roadmap](roadmap.md) · [中文路线图](roadmap.zh-CN.md) · [Regression checks](regression-checks.md)

The desktop binary uses a GPUI Fast player window with separate native settings and theme designer windows. The host and plugins use GPUI Kit 1.0's `gpui-base` with the `gpui-fast` feature for switches, menus and progress. Playback controls, settings, the playlist, the file browser and its previews use the same Rust views on each platform. libmpv starts on first playback. Stopping releases the main playback core, and closing the browser releases the preview decoder. [Player sources](../../apps/desktop/native/src/player/)

The [Settings window](../../apps/desktop/native/src/player/player_view/settings_window.rs) is created on demand and holds a weak reference to the player. The player retains ownership of commands, plugin permission checks and preferences. [Setting entries](../../apps/desktop/native/src/player/settings/entries.rs) supply the regular pages, search and the Modified filter. Their search indexes are built on the first query and discarded on invalidation or close. Only the last page and normal window size are persisted as window state. Restoration rechecks live values, with a six-second undo that does not overwrite a subsequent edit. Browser cache cleanup runs on a background executor and only targets recognized disposable files.

The [theme SDK](../plugins/native-sdk.md#static-themes-and-icon-packs-37) describes passive packages. The plugin runtime validates archives and images before installation. The host resolves user overrides, the selected light or dark design and any separate icon pack. Previews are transient. The [window layout policy](../../apps/desktop/native/src/player/window_layout/placement.rs) records manual changes to an empty window when enabled. Playback sizing and per-instance MCP moves do not update that preference.

| Platform | Video presentation | Installed update |
| --- | --- | --- |
| Windows | D3D11 swap chain composed with the GPUI window | The verified NSIS installer closes the matching installation, updates silently and relaunches it on success. |
| macOS | A dedicated software render thread delivers [isolated local frames](macos-isolation.md) to GPUI | The updater stages and checks the bundle, swaps it into a writable location and restarts. Read-only locations fall back to Finder. |
| Linux | The same frame upload in a GPUI X11 or Wayland window | The Debian package uses apt with PolicyKit. The AppImage is replaced atomically. The player restarts after installation. |

The release checker filters the stable GitHub releases by installed major version, architecture and package type. The download is verified against the matching SHA-256 before installation. The Linux and macOS packages ship the unified native interface starting with 2.0.1. [Updater](../../crates/openplayer-updater/src/lib.rs) · [2.0.1 release notes](../releases/v2.0.1.md)

## Windows media isolation

On Windows 4.0 the desktop acts as the broker for local media. [openplayer-isolation](../../crates/openplayer-isolation/src/lib.rs) starts restricted processes by default, [the mpv adapter](../../crates/openplayer-backend-mpv/src/isolated/mod.rs) routes typed commands, and [the desktop](../../apps/desktop/native/src/player/isolation/mod.rs) composes the resulting surfaces and manages captures. Network playback retains its existing path. See the [isolation model and limitations](windows-isolation.md).

## macOS media isolation

The [macOS broker](macos-isolation.md) passes read-only descriptors for local playback, inspection, previews and PCM extraction. Separate Seatbelt policies cover the media workers and external local FFmpeg jobs. These policies do not sandbox the whole desktop or network playback.

## Linux media isolation

On [Ubuntu 24.04](https://documentation.ubuntu.com/release-notes/24.04/), AppArmor may allow the namespace but deny the capabilities bubblewrap needs to initialize its isolated loopback device. If playback fails with `bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted`, ask the system administrator to review the distribution's `bwrap-userns-restrict` profile in the updated `apparmor-profiles` package. It permits namespace setup while denying capabilities to child programs. For an administrator-approved test on a machine without an existing bwrap profile, loading it with `sudo apparmor_parser -a /usr/share/apparmor/extra-profiles/bwrap-userns-restrict` applies until reboot or a policy reload. The policy affects other bubblewrap clients too. Neither installer changes AppArmor settings. Keep the system-wide restrictions enabled.

Linux 4.0 uses [bubblewrap](../../crates/openplayer-isolation/src/bubblewrap.rs) by default for local playback, local video in plugin views, thumbnails, seek previews and media information. The Debian package depends on `bubblewrap` 0.8 or later. AppImage users also need `/usr/bin/bwrap` on the host. System policy must allow unprivileged user namespaces. If the sandbox cannot start, local playback reports an error and leaves the file closed.

The [broker](../../crates/openplayer-isolation/src/linux.rs) passes read-only media descriptors over Unix sockets. The [playback worker](../../apps/desktop/native/src/player/isolation/linux.rs) renders into a host-sized shared buffer. An independent Unix stream carries fixed-size draw requests and one-byte replies so a blocking mpv property query cannot delay the next draw. Aligned frames go straight to the shared buffer. The host reads completed pixels into its own memory before passing them to GPUI.

The AppImage enables VA-API through DRM render nodes and can use the system VA libraries alongside the installed driver. The primary player uses fast color conversion by default. Enable **High-precision color conversion** under **Settings → Playback** to restore the previous chroma and rounding behavior while retaining hardware decode.

For a sandboxed player using the Pulse socket, the broker checks the local server's PID file and process name. When it identifies PipeWire's Pulse server, it passes a boolean hint so mpv uses server timing. Native PulseAudio and unknown servers keep mpv's default timing. This adds no device or filesystem grants.

Linux and macOS local playback share a [software scaler](../../apps/desktop/native/src/player/isolation/scaler.rs). At 50 fps or above, inputs of at least 3840 × 2160 pixels by area use bicubic luma and bilinear chroma when both dimensions shrink. All other sizes and rates keep Lanczos. The worker retains the requested pixel dimensions and color conversion settings. Linux publishes the latest output size to the worker's control thread so that changing the scaler cannot block render acknowledgements. See the [Linux](../../tools/benchmarks/linux-4.1.0.md) and [Mac](../../tools/benchmarks/macos-4.1.0.md) measurements.

The playback worker can access selected GPU devices and the session’s PulseAudio-compatible socket when available. Preview workers do not receive those grants. For local screenshots and original recordings, the playback worker writes to a private staging directory. The host copies from its pre-opened file descriptor and publishes the result in the selected directory. Long recordings can temporarily use space on both filesystems. Network playback, separate transcodes, exports and external tools run outside this sandbox. **Full access** keeps separate workers but removes bubblewrap restrictions. Confirming the change in Settings → Playback → Media security restarts the player automatically once pending tasks finish. Switching back to Sandbox takes effect on the next restart. [Regression checks](regression-checks.md#playback-checks)

## Changing playback code

- On macOS and Linux the [render thread](../../apps/desktop/native/src/player/video_unix/worker.rs) coalesces window resizes and frame notifications without waiting for a GPUI paint. It uses the software context directly for network playback. For local playback on both platforms the worker process owns the context. GPUI owns image lifetimes and consumes only frames that match the current viewport.
- Software contexts disable mpv output rotation before loading because some libmpv versions crop an unrotated buffer using rotated dimensions. Software playback and plugin views use a named video filter before subtitle compositing. The [frame reader](../../apps/desktop/native/src/player/frame_read.rs) reads orientation during preload and rotates scaled pixels, preserving the preview selection filter and paused first frame. Windows D3D11 output keeps native rotation.
- [openplayer-media](../../crates/openplayer-media/src/lib.rs) defines media entries, tracks and clock samples. [openplayer-core](../../crates/openplayer-core/src/lib.rs) owns playback commands, queue navigation, clock decisions, pending seeks, end-of-file transitions and session privacy. Test both with `cargo test --locked -p openplayer-core -p openplayer-media` without GPUI or libmpv.
- [openplayer-backend-mpv](../../crates/openplayer-backend-mpv/src/lib.rs) configures the main mpv instance, translates file options, batches notifications and samples playback properties. It owns [native link discovery](../../crates/openplayer-backend-mpv/build.rs). The desktop still uses mpv directly for playback controls, subtitle selection, capture and previews.
- [PlayerView](../../apps/desktop/native/src/player/player_view.rs) requests the main instance on demand and attaches the renderer before passing the handle to the [controller](../../apps/desktop/native/src/player/controller.rs). Resume a replacement after it loads, as keep-open can still pause the outgoing file. On stop, cancel render notifications and detach the renderer before releasing the playback core. The [render context](../../crates/openplayer-renderer/src/lib.rs) unregisters its callback before freeing the context.
- The queue selection belongs to the playback core. The desktop projects it into the UI and rebuilds playlist labels only on membership changes. Snapshots share unchanged lists and shortcut bindings. Use copy-on-write for binding edits so previous snapshots stay valid.
- Video updates wake GPUI through a single-slot channel. Timeline sampling runs separately. The controller's `poll()` processes playback events and pending writes. Calling `snapshot()` only reads UI state. Use the [Windows benchmark](../../tools/benchmarks/README.md) for same-machine comparisons.
- [openplayer-plugin-runtime](../../crates/openplayer-plugin-runtime/src/lib.rs) discovers packages, hashes approval snapshots, validates Wasm and checks Win64 package headers without loading DLLs, and checks actions and updates. The desktop supplies its catalog. The [CLI](../../tools/plugin-cli/) uses the same host checks without GPUI or mpv.
- [openplayer-renderer](../../crates/openplayer-renderer/src/lib.rs) owns the mpv callback and render calls, D3D11 device creation and Unix aligned software buffers. GPUI retains window composition and image lifetimes. [openplayer-video-effects](../../crates/openplayer-video-effects/src/lib.rs) owns Windows D3D12 queues, adapter resolution and the [native video ABI host](../plugins/video-providers.md). Official provider DLLs handle NR, XeMFG and LSFG4. The [3.4 output plan](video-export-3.4.zh-CN.md) covers recording and export. The [provider contract](../plugins/video-providers.md#enhanced-capture-on-windows) describes texture access.
- On Windows a direct media launch starts a single D3D11 and mpv preparation worker while GPUI opens. An empty launch still waits for a media request. The worker hands off an unused renderer once. Window attachment, file loading and subsequent rendering stay on the window thread. The first local load releases its clock when the first frame or redraw is submitted, when audio-only playback is detected, when a separate presentation path takes over, or at the first poll after 550 ms. User transport commands cancel the automatic resume. Compiled shaders are cached under the local app cache when available.
- [Windows color selection](../../apps/desktop/native/src/player/video/color.rs) checks the source transfer function and bit depth separately from the DXGI output containing the window. The primary surface can use RGB10A2 for SDR or PQ/BT.2020. libmpv handles the output transfer function, primaries, peak and dithering. The 8-bit SDR fallback remains available. The host keeps subtitle surfaces, wall sessions and the 8-bit enhancement pipeline independent. The picture controls use the native settings database and affect only the primary playback handle.
- The window thread draws and signals a D3D11 shared texture. Only the first generated pair transfers ownership of the effects session to a worker. Standard playback continues until the session returns. A fresh base frame restores the enhanced surface, including after a seek. A dropped receiver prevents late attachment. GPU teardown retains runtime and resource leases off the UI thread.
- [Windows presentation](../../apps/desktop/native/src/player/video.rs) and [Unix presentation](../../apps/desktop/native/src/player/video_unix.rs) share the UI. Profile [Windows effects](../../crates/openplayer-video-effects/src/frame_generation.rs) first. Preserve seek, resize and loop recovery as well as ordinary playback on both paths.
- Windows checks the shared input fence before querying DXGI. When NR and XeMFG are both active, one redraw can retry an eligible frame without shifting the NR clock. At 6×, up to four native presents may remain when the next input starts. Timeline and multiplier changes still require a full drain. Set `OPENPLAYER_XEMFG_TRACE=1` to log stages taking at least 2 ms.
- Starting with 2.3.0, a clean desktop profile has zero installed plugins. Opening Discover fetches repository metadata. Only an explicit install fetches plugin code. The host retains shared capture, track styling, stream, service and video APIs. Test packages under crates/openplayer-plugin-runtime/tests/fixtures never ship with the desktop.
- Keep plugin requests behind the [SDK contract](../plugins/native-sdk.md). Validate permissions and arguments in the host, then test both an existing package and the new behavior. The [3.0 control guide](control-3.md) describes the opt-in local server, client registration and saved workflows. See the [acceptance plan](roadmap-3.0.md) for the release checklist.

## Library and background work in 3.2

The [catalog crate](../../crates/openplayer-catalog/src/lib.rs) indexes source counts and newest-first IDs and caches positions for a filtered result. The desktop store owns redb, records and query projection. Reopening still reads the local index. The [background budget](../../crates/openplayer-tasks/src/lib.rs) samples playback and late UI ticks. Scans, poster loading and browser previews check it during a job.

[History writes](../../crates/openplayer-storage/src/playback_store/writer.rs) coalesce in the background and drain on clear or exit. The controller drops stale sidecar searches after a media change. See the [SDK guide](../plugins/native-sdk.md) for the separate local capability and HTTP source contracts.

## Build

Use Rust 1.101.0 from the repository toolchain file. Commands run from the repository root.

| Platform | Prerequisites | Build an installer |
| --- | --- | --- |
| Windows x64 | Restore the pinned libmpv runtime, set PATH, install NSIS. [Windows instructions](../windows-gpui.md) | `./apps/desktop/scripts/build-windows.ps1` |
| macOS arm64 | Xcode tools, Homebrew mpv and pkg-config. [Runtime dependencies](../native-deps/README.md) | The [packaging action](../../.github/actions/build-desktop-packages/action.yml) creates an app bundle, embeds its dylibs, signs it and builds a DMG. |
| Linux x64 | [Distribution development packages](../../apps/desktop/scripts/install-linux-build-deps.sh) and a Vulkan driver | `bash apps/desktop/scripts/build-linux.sh` creates a .deb and an AppImage. |

~~~sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
cargo test --locked --workspace
~~~

## GitHub releases

Pushing a stable `v4.x.y` tag builds four full packages and a lightweight Windows update, then stages a draft. The repository enables `OPENPLAYER_AUTO_PUBLISH`, so the draft publishes automatically once the three installation and upgrade jobs and the matching repository CI pass. For a single release, run the Release workflow on `main` with the matching tag and select `auto_publish`. The workflow compares uploaded files to the validated artifacts. The version in Cargo and the corresponding release notes must match the tag. [Release workflow](../../.github/workflows/release.yml)

GitHub Latest tracks the highest stable version. Maintenance releases for older versions keep their direct downloads. Regular in-app updates stay within the installed major version. OpenPlayer 2.5.1 offers a separate, optional upgrade to 3.x.

For a verification-only build, leave the dispatch options clear. For a separately approved release, stage a draft and then run the existing `publish` option with its candidate run ID and native acceptance URL.

## User data

The last folder opened successfully in the media browser is a preference (`lastMediaBrowserDirectory`). It survives restarts in private mode too. Playing a private file outside the browser does not change that preference or add a history entry.

Hover previews use one on-demand worker so a busy cover queue cannot block pointer requests. After a 95 ms dwell the browser starts a short preview, using the cover's composition if available. Horizontal movement requests a nearby keyframe first. After 90 ms in the same position bucket, the browser requests an accurate frame and cancels that refinement on further movement.

The timeline shares that worker for local videos. Fast sweeps request a provisional keyframe. A short dwell or upward motion toward the preview starts one sequential decode for the precise focus and up to four neighbors. The worker reuses the keyframe's layout and skips cached timestamps. Only the focused image appears on the rail. Entering the preview expands the row without restarting the decode. Hit testing uses the animated widths, including the spaces between cards, and runs again as frames arrive. Windows schedules short animation ticks even when playback is paused.

Returning to the rail collapses the row. Moving to another time cancels the previous batch and reuses nearby images on a shared grid. A hover holds at most 12 accurate frames and one provisional keyframe in memory. Leaving both areas or disabling Settings → Playback → Timeline previews cancels work and releases the images. Only clicking a thumbnail or seeking with the slider changes playback.

The media browser stores disposable files under `<OS cache directory>/<profile>/browser-v1`. Eight slots of up to 4 MiB hold sorted child names and types for folders with at least 256 entries. A changed directory timestamp invalidates the listing. Size and modification date sorts query the filesystem each time a folder opens.

Static covers use a full path hash, source size and modification time. The browser stores 256 × 144 JPEGs at quality 85 with a format marker, duration and SHA-256 checksum. Older covers without timing information are refreshed on demand when visible. All cover files share a 64 MiB budget across 32 subdirectories and the old slots. When the total exceeds the budget, the browser removes the oldest writes first until about 60 MiB remain. This counts file lengths, including headers. Filesystem allocation and directory listings are separate.

Up to two lookup workers serve hits while up to three independent libmpv decoders process visible misses. Render callbacks wake workers as frames arrive. Low-contrast frames at 12% trigger up to two retries at 36% and 64% within one deadline. GPUI receives opaque BGRA pixels. Hover and pointer-selected frames are never written to disk. Private sessions bypass both disk caches and reuse up to 48 covers (6.75 MiB of pixels) in memory until a privacy change or window close. The cache directory can be deleted while the app is closed.

Windows uses the roaming application data directory and Linux uses XDG_DATA_HOME (normally ~/.local/share). Both store data under dev.openplayer.app/storage. macOS retains ~/Library/Application Support/dev.openplayer.desktop/storage. History and playback settings live in playback-history.redb. The native settings database holds theme, language, keybindings and browser preferences. [Playback storage](../../crates/openplayer-storage/src/playback_store/) · [Preferences](../../apps/desktop/native/src/player/controller/preferences.rs)
