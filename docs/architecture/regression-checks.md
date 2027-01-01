# Native player checks

- **Linux NVDEC and VC-1.** With the default renderer on NVIDIA, play [the public VC-1 sample](https://samples.ffmpeg.org/V-codecs/WVC1/FlightSimX_720p60_51_15Mbps.wmv) after following the [untrusted media checks](#untrusted-media). Check moving frames against software decoding. The AppImage should use `nvdec-copy` without green lines. With an older distribution FFmpeg (6 or 7), VC-1 should use software decoding. Open an H.264 video next and confirm that hardware decoding is still enabled.
- **Linux Vulkan.** For the experimental Intel VA-API and NVIDIA NVDEC options, follow the [native GPU checks](linux-vulkan.md). Verify the selected decoder separately from the renderer and the DMA-BUF path.

Run the Rust tests and Clippy on each target. Use a disposable OS account or profile when validating installation and file associations. The [package workflow](../../.github/workflows/package-validation.yml) exercises installed copies and records evidence for the candidate binaries.

## Untrusted media

Treat user-provided samples, subtitles, playlists and archives as untrusted. Prefer a public test fixture or a locally generated example. Ask for the smallest necessary excerpt and permission to handle it. Never upload samples or hashes to external scanning services or include them in CI artifacts.

1. Prepare a disposable, patched VM with local scanning tools, current signatures and the required player builds before bringing in the file. Disconnect networking and disable shared clipboard, host integrations and GPU passthrough. Use no accounts, credentials, developer checkouts or writable host shares. If using [Windows Sandbox](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file), disable networking, clipboard and vGPU explicitly and expose at most a dedicated read-only input directory. A separate profile, ordinary WSL or a container with host mounts is insufficient for playback.
2. Keep the input out of indexed folders, shell previews and thumbnail providers. Record the byte length and SHA-256 without parsing. Check the expected type and scan offline in isolation. Stop on an alert, type mismatch, stale definitions, size limit, skipped file or scanner error. A negative scan does not establish safety.
3. Only inside the VM, use a low-privilege account, bounded runtime and memory, and current tools first. This includes ffprobe, thumbnails, metadata extraction and remuxing. Reproduce on older builds only inside isolation. For hardware-only failures prefer a public equivalent on a dedicated test machine. Do not grant an untrusted sample access to the development GPU.
4. Retain only necessary sanitized diagnostics. Discard the VM and temporary sample copies after testing. If isolation is unavailable, stop before parsing and request diagnostic text or use a substitute.

## Playback checks

- **Thumbnail decoding.** With the [native runtime](../native-deps/README.md) available, run `cargo test --locked -p openplayer-desktop renders_thumbnail_from_odd_sized_chroma_subsampled_video` against the generated odd-sized YUV fixture.

- **macOS media isolation.** Follow the [worker and hardware checks](macos-isolation.md) on Apple silicon. Check horizontal and vertical 4K output, paused resize, rejected surface offers, and recovery at a smaller size. Separate offscreen throughput from visible frame cadence. Run `cargo test --locked -p openplayer-isolation sandbox_workers -- --nocapture` and `cargo test --locked -p openplayer-isolation full_access_workers -- --ignored --nocapture` separately. Use a generated file and disposable profile for the consent/restart check. Verify a packaged app as well as the developer build.
- **Windows worker permissions.** Run each command in a separate process using a private local temp directory. The first test checks the AppContainer identities and job limits for playback, preview, export and effects. Each worker reads a synthetic fixture by handle. Opening the input by name, reading or writing the neighboring file and creating a new file must return access denied. Playback and export may write the temporary output only after a grant. A new open must fail again after revocation. The second test checks the same operations under ordinary user permissions. The supplied input handle remains read-only in both modes. The local TCP listener is diagnostic only, as loopback policy varies. No user media or external service is involved.

  ```powershell
  rtk proxy cargo test --locked -p openplayer-isolation sandbox_workers -- --ignored --nocapture
  rtk proxy cargo test --locked -p openplayer-isolation full_access_workers -- --ignored --nocapture
  ```

- **Windows access and restart.** Use a fresh test profile and a generated local video. Open Settings → Playback → Media security. Escape and the default Enter action must dismiss the themed confirmation without changing access or closing the player. Accept explicitly and verify that the replacement player restores the selected local file, playback position and pause state. Repeat during a recording, which must finish before restarting. Check that an incognito queue does not add history and that a network stream is never reopened automatically.
- **Windows motion and startup.** Time the first visible window and first visible video pixel separately. Compare the same file and adapter under both policies with no compilers running. With a 60 fps test pattern, compare the source submission intervals while stationary and during sustained movement. Include a cross-monitor move, window snapping and resize. Check a paused frame and subtitles after restoring the player.
- **Windows effects.** Switch between windowed and fullscreen twice during NR with 2× interpolation. Repeat with each supported provider. The decoder should keep playing while effects rebuild, then return to the enhanced output without a black flash. With the cadence test, set `OPENPLAYER_TEST_SOURCE_GAPS=1` to include ordinary and enhanced source submissions across swap-chain changes. These counts exclude generated frames and do not measure physical display scanout.

- **Linux sandbox.** Use an ordinary account with [bubblewrap and user namespaces](README.md#linux-media-isolation). Set `OPENPLAYER_TEST_BWRAP=1` to exercise the actual launcher in tests. The preview test reads a generated WAV through a granted descriptor, checks that reopening by path fails and times out a blocked worker.

  ```sh
  OPENPLAYER_TEST_BWRAP=1 rtk proxy cargo test --locked -p openplayer-isolation --lib
  OPENPLAYER_TEST_BWRAP=1 rtk proxy cargo test --locked -p openplayer-desktop --lib player::isolation:: -- --ignored --skip worker_entry
  OPENPLAYER_TEST_BWRAP=1 rtk proxy cargo test --locked -p openplayer-desktop --lib sandboxed_capture_saves_screenshots_and_recordings -- --ignored
  OPENPLAYER_TEST_BWRAP=1 rtk proxy cargo test --locked -p openplayer-desktop --lib headless_session_switches_seeks_stops_and_reopens
  ```

  On Wayland and X11 or XWayland, use a fresh profile and a generated clip with audio. Check thumbnails, media information, seek previews, local plugin video, audio output and single-file repeat. Capture a screenshot and an original recording to a host-only folder. Confirm that both are readable after stopping and that the worker’s staging directory is removed on normal exit. Switch to a test stream and back. Confirm that a paused local file stays paused after choosing Full access and restarting automatically. Re-enable Sandbox and restart. In a separate test environment without user namespaces, verify that local playback reports the missing prerequisite and keeps the file closed.
- **Linux windows.** At fractional scaling, drag each side and corner of the player and resize Settings, the store and designer. On a contrasting background, check that floating client windows have smooth, transparent corners both when idle and during bright video playback. Maximize, tile and enter fullscreen to verify square corners, then restore the window. Check the desktop ID (`dev.openplayer.app`), work area, maximized, tiled and fullscreen states. In X11 or XWayland, inspect `WM_NORMAL_HINTS` before and after enabling window memory. A fresh profile must have no user position. Resize and move an empty window, close immediately, then reopen and verify size and origin. Under native Wayland the compositor chooses the position.
- **Video orientation and control edges.** The workspace tests use [a silent two-second MOV](../../apps/desktop/native/tests/fixtures/left-white-90.mov) with a white left half and 90° display rotation. Expect black above white in the upright image. With FFmpeg supporting `-display_rotation`, run `cargo test --locked -p openplayer-desktop --lib rotated_movies -- --include-ignored` for the full rotation matrix. Switch between rotated MOVs and landscape videos on Windows D3D11, macOS and Linux (X11 and Wayland). Check plugin video views, covers, scrub previews, paused resize, fullscreen, focus changes and close during playback. Compare the same local clips on the same display using both the drop counter and visible frame cadence. Check the bar, panels and window controls on a bright video at 1x, without an extra outline in fullscreen.

- **Settings.** Open Settings twice while a video plays. Expect one resizable preferences window. Try keyboard navigation, a long-language dropdown and search in a narrow window. Confirm that keys typed in search do not control playback. Switch to the player and verify its shortcuts. Close the player with Settings open and verify both windows close. Reopen and verify the last normal size and page, with no search or undo state restored.
- **Settings and Marketplace.** With both open, search in the marketplace, drag Settings by its title, minimize and restore it, then close it with the caption button. The marketplace should keep its search and the player should keep playing.
- **Picture adjustment on Windows.** Minimize the playing video with Settings open. Choose **Picture → Adjust over video**. The player should return to the foreground with the playback bar hidden. Compare the panel with the configured playback bar opacity. Resize to a narrow window, scroll to the last option and verify that the header stays accessible. Return to Settings, then try **Done** and Escape in separate visits.
- **Video with Settings open.** Use two different window sizes. Switch pages, resize Settings and move the pointer across the playing video. The image must keep its size and continue playing after Settings closes. Reopen Settings, resize the player and verify the video follows the player. On Windows the `settings-video` cadence probe checks callback routing and D3D11 buffer resizes during these transitions. Use a local video longer than 10 seconds.
- **Arrow seeking.** With a generated local clip longer than 60 seconds, compare automatic hardware decoding and software decoding in the default sandbox. From pause, tap Right ten times at roughly 75 ms intervals and then repeat with auto-repeat and a single release. Check that the final position is exactly 50 seconds later and still paused. Reverse direction mid-burst, seek with the pointer, switch files and stop before the timer expires. Check that no pending seek jumps to the previous target. Keep the performance monitor open during a playing burst and verify its input rows stay put.
  On Windows run `tools/benchmarks/windows-effects.ps1 -Media <clip> -Cases seek-monitor` and repeat with `-Cases seek-latency`. Set `OPENPLAYER_BENCH_HOLD=1` for the held-key run. The probe timestamps mpv restart events, which may precede presentation. Use a burned-in frame number and window capture for visible latency.
- **Switching local files.** While playing, drag a second video into the window and check it replaces the first. Repeat from pause and with a normal Open command. Verify the new picture, advancing clock, and both mpv drop counters. On Windows use `-Cases media-drop` with `OPENPLAYER_BENCH_DROP_OFFSET_MS` varied from 0 to 160 to cover different points in the UI sampling interval. Set `OPENPLAYER_BENCH_OPEN_INSTEAD=1` for a normal Open command. The reported advancing interval starts after command dispatch and includes UI polling.
- **Time buttons.** Hover the elapsed and total labels in clock and frame modes. Check the text is centered inside each highlight and the seek bar remains steady across digit changes. Repeat at compact width.
- **Preferences and plugins.** Check that a fresh profile has no modified items. Change a native switch and an enabled plugin option. Find both in Modified, restore one and undo. Edit it again before undo and verify the newer change is kept. Check an older package and one with `settingsUi`. Move and hide a toolbar action, preview the narrow bar, and verify the persisted order and individual reset. Confirm that clearing the media browser cache leaves media, favorites and history intact.
- **Open and browse.** Double-click the empty window. Navigate using the editable address, play from a thumbnail, save a folder and a media favorite, then relaunch. Check the last folder, sort, category, media filter and favorites. Open several media files together and check the playlist.
- **Windows playback edges.** On a Windows 11 desktop, play a solid clip with black letterboxing. Inspect the desktop at native resolution, since a video capture omits the system frame. Check for a one-pixel outline on all four edges with the player focused and unfocused. Toggle fullscreen twice, maximize, snap and restore. Fullscreen must reach all four screen corners. Only the restored window should have rounded corners, and its edges must still resize. Repeat over Remote Desktop to exercise the fallback mask.
- **Open File Location on Windows.** Open several File Explorer windows. Leave the video folder in a background tab with a different file selected. Keep the windows open through installation. From the player's built-in browser, double-click the video and choose Open File Location during playback. Verify the video is the only selection in the displayed folder and the unrelated tab still shows its original directory. Repeat with the folder absent, active and minimized. The Windows `browser-reveal` cadence probe opens `OPENPLAYER_BENCH_MEDIA` through the browser, runs the menu action and reads the Explorer selection back. Use an absolute local path and select a different file before each run.
- **Search and keyboard focus.** Type with the keyboard during playback. Try `arial` and `wryh` (微软雅黑, when installed) in a font picker, `whms` in Settings, and a plugin name in the marketplace. In the media browser use Ctrl+F to search English names and Chinese initials, then Ctrl+L to type a path. Check IME composition, key repeat, editing keys, Enter and Escape. Playback shortcuts must resume after leaving the field. On Windows the studio probe sends keydown and keyup messages through the normal event loop so a swallowed keystroke fails the test even when pasting works.
- **Play.** Try video, pure audio, subtitles and a stream. Verify moving frames, audio, seek, pause, frame stepping, track selection, volume and media properties. Check that narrow controls fit and the pointer and controls hide after inactivity.
- **Timeline previews.** Sweep across the seek bar of a local video, stop, then move up onto the single preview. Confirm that four neighbors appear. Pause playback, move from the first tile to the second and hold still. The second tile should grow and show its own time. Repeat during playback, moving onto the last tile before it has loaded. Check the same behavior with a rotated clip, then disable timeline previews and verify that seeking still works. On Windows the `timeline-hover` cadence probe logs frame availability separately from tile widths. Compare the delay from the last rail movement as well as the wait after entering the preview.
- **Window.** Play portrait and landscape footage, drag-resize, then press Ctrl+H to resume fitting. Check dragging from the stage, fullscreen, titlebar actions, focus and keyboard input. On Linux verify both X11 and Wayland. On macOS also open a file from Finder with the application already running.
- **Update.** Exercise the installed package on an isolated release feed. Verify the original package survives a failed download, bad checksum or cancellation. Install the next fixture and confirm playback, favorites and history after relaunch. Windows uses NSIS, macOS opens the downloaded DMG, and Linux tests both apt and AppImage replacement. [Harness](../../apps/desktop/scripts/run-upgrade-smoke.mjs)

## Local plugin packages

Use a clean test profile and leave AI access off. Prepare trusted `.opplugin` builds of IPTV, Multi-stream Wall, Media Library and Segment Export in one folder. The [Windows drop probe](../../apps/desktop/scripts/test-package-drop.py) needs a visible desktop, pinned libmpv and FFmpeg on PATH. Set `OPENPLAYER_TEST_PACKAGES` to the folder containing `iptv.opplugin`, `multi-stream-wall.opplugin`, `media-library.opplugin` and `segment-export.opplugin`. Run from the repository root.

~~~powershell
cargo test --locked -p openplayer-desktop --lib player::plugin_open::
python apps/desktop/scripts/test-package-drop.py --packages "$env:OPENPLAYER_TEST_PACKAGES"
cargo test --locked --release --manifest-path tools/windows-plugin-preview/Cargo.toml --target-dir target/windows-plugin-preview
./apps/desktop/scripts/test-windows-plugin-shell.ps1
~~~

- **Drag and review.** The probe exercises both the playing video and Settings → Shortcuts. Hover with two packages, leave, drop, cancel and drop again. Check the registry stays unchanged until confirmation. After approval, verify both new plugins are enabled, the clip advances, and the queue, media generation and settings page stay unchanged.
- **Review decisions.** Check names, versions, permissions and AI tools against the manifests. Mix valid, duplicate and malformed packages. Replace a valid file with another build after review. Confirm only eligible, unchanged packages install and inspect each result. Cancel another batch and restart to check that nothing from it was installed.
- **File associations.** On Windows test double-click and **Preview and install with OpenPlayer**, including when a different app owns the default. In Finder and a Linux file manager use **Open With** on one package and then several. Verify the installed Linux desktop entry advertises `application/x-openplayer-plugin`. For AppImage, check desktop integration separately. Include a filename with spaces, Unicode and uppercase `.OPPLUGIN`.
- **Window reuse.** Start with one local package and open another from the same profile. Check the original window shows both entries and no plugin was installed. Repeat with a playing window and verify that playback continues. Launch the desktop executable with a clip between two packages as positional arguments. Only the clip should enter the queue. Check that a different profile never receives the preview and that closing a window removes its preview registration.
- **Explorer preview.** The [handler and NSIS checks](../../tools/windows-plugin-preview/README.md) use an isolated COM test and a temporary registry namespace. Also install in a test account, close OpenPlayer, press **Alt+P** and select a locally built package. Compare metadata and permissions with the manifest. Check that no player starts or plugin files appear. Select a damaged package and verify the previous details disappear. Test a lightweight update with the pane open, then uninstall and verify unrelated defaults remain intact.

## Native plugin cards on Windows

On a visible desktop, restore the pinned libmpv runtime, put ffmpeg on PATH and supply trusted development packages. Each probe uses a separate temporary profile and a generated silent clip. Omit an option to skip that package. Pass `--binary` with the path to a desktop library test executable to reuse a build.

~~~powershell
python apps/desktop/scripts/test-plugin-cards.py --library ./media-library.opplugin --gallery ./example.ui.gallery.opplugin --wall ./multi-stream-wall.opplugin
~~~

Over a shelf, verify that wheel and pixel input on the vertical axis move only the page. Horizontal input and Shift with the wheel should move only the hovered row. Check both ends, the player's volume and playback, and the handoff from nested vertical lists. Open details after scrolling a row, verify the new row starts at the left edge, then check that a refresh within a page preserves position. In the gallery, compare single and double clicks, resize the window and try all four layouts. The wall exercises `SessionRow` with real video sessions.

## Jellyfin library scans

Run `cargo test --locked -p openplayer-sources --test protocols jellyfin` and `cargo test --locked -p openplayer-desktop --lib library::remote::tests`. For the interactive pass, use a test server with two libraries, nested series and enough episodes for multiple pages.

- Import only one library recursively. Check that item requests stay scoped to its parent ID and advance through pages. Compare movie and episode counts, series posters, watched state and resume positions with the server. The other library should remain absent.
- Import the account root with overlapping collections. Check that the recursive query has no parent filter and does not walk each collection. Verify that Jellyfin virtual episodes do not appear as playable titles. An episode backed by a file must remain available even when its duration is unknown.
- Observe progress while the scan runs during playback. Check it never moves backward and reaches 100% only after the catalog is committed. Refresh without changes and check for duplicate episodes.
- Compare gzip and uncompressed item responses. Test a server that rejects the initial recursive query and verify directory traversal still finds the videos. Test a truncated gzip response and an incomplete later page. A failed refresh must preserve the previous catalog and must not mark unseen videos as missing. Retry with a valid response.

## Playback interaction

Run the Windows probe in an elevated terminal with other OpenPlayer instances closed so that `powercfg /requests` identifies this run. Use a local seekable clip of at least 30 seconds. Repeat with an audio-only file.

~~~powershell
./tools/benchmarks/windows-effects.ps1 -DebugBuild -Cases interaction -Width 1280 -Media C:\media\sample.mp4
~~~

- Check that the DISPLAY and SYSTEM requests appear for video, only SYSTEM for audio, and neither after pause, stop, end of playback or closing the last player. Repeat on battery beyond the idle timeout, in a window, fullscreen and with the floating preview. In a video wall, pause all feeds except one, then pause the last feed. Explicit lock and sleep should remain available.
- On a precision touchpad, scroll Settings with two fingers while drifting slightly sideways. Check both the content and navigation at small window heights. Moving over shortcuts or the mouse input area must still scroll. Verify that the underlying volume is unchanged.
- Bind left click to Play / Pause and double click to Fullscreen. Check each once, drag the window, dismiss a popup, then double-click an empty window. Restore shortcuts and confirm Space, double click, middle click and the context menu.
- Hover the transport, slider and volume popup beyond the selected timeout. Move to the picture, let the controls fade out, then move again. Test leaving and re-entering, changing the timeout, disabling hiding and returning to 3 seconds.
- On Windows, click the video to activate a windowed player. Move the pointer off each edge without switching focus. Both the title bar and playback bar should start fading immediately and disappear within a quarter second. Repeat while paused and move back during the fade. With Windows animations disabled, check for a brief fade without sliding. With **Always show** selected, both bars should stay visible.
- On macOS use `pmset -g assertions`. On Linux check the desktop portal on X11 and Wayland. Test pause before the portal responds. A late response must release its request.

The Windows probe dispatches GPUI events in a real player window. It cannot validate the physical touchpad driver or display firmware. The power policy belongs to the host window. [mpv's screensaver option](https://mpv.io/manual/stable/#options-stop-screensaver) depends on the video output and the pinned 0.42.0 and development [libmpv output](https://github.com/mpv-player/mpv/blob/master/video/out/vo_libmpv.c) do not own this window. GPUI Fast 0.1.23, 0.1.24, [main](https://github.com/longbridge/gpui-fast/blob/79323c89a286662a7a94d0bcc32aaa58308cf35d/crates/gpui_platform_windows/src/platform.rs) and [direct upstream](https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform_windows/src/platform.rs) request system idle protection on Windows. Video also needs the [display request](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-powersetrequest). For input, use the existing GPUI Fast single-axis setting. The separate [momentum transfer report](https://github.com/zed-industries/zed/issues/66013) covers moving between panes.

## Text fields on Windows

~~~powershell
./tools/benchmarks/windows-effects.ps1 -Cases text-fields -Media C:/Media/sample.mp4 -DebugBuild
~~~

Use a local clip at least ten seconds long. In an isolated player profile the probe types into the stream and accent fields through the Windows event loop. It checks Ctrl+A, editing in the middle, preservation after a rejected paste or invalid URL, UTF-16 password masking, paragraph breaks, and submitting a short hex color. Composition uses the GPUI input handler directly. Also try choosing a Chinese candidate with the installed IME, changing focus with Tab and Shift+Tab, then using Escape to return to playback. On macOS, check Command+A/C/X/V.

## Playback plugin panels on Windows

Supply a local clip at least ten seconds long. The idle case leaves the queue empty. Point `-Example` at a directory with trusted Windows packages named `lsfg4.opplugin`, `xefg.opplugin`, `dlssnr.opplugin` and `ai-subtitles.opplugin`.

~~~powershell
./tools/benchmarks/windows-effects.ps1 -Cases panel-idle -Example C:\plugins -Media C:\media\sample.mp4 -DebugBuild
./tools/benchmarks/windows-effects.ps1 -Cases panel-open -Example C:\plugins -Media C:\media\sample.mp4 -DebugBuild
~~~

Both probes click the actual toolbar buttons for frame generation, neural rendering and AI subtitles. The video case pauses after the first round. Leave the pointer still after each click. Check that the right popup opens without starting a plugin job, reaches full opacity and keeps its content through fade-out. After dismissal, the popup must unmount without another mouse event. An idle or paused window must also stop the animation timer. With reduced motion, dismissal should be immediate. Compare input and paint times on the same machine. These checks leave effects and speech recognition off.

## Workspace on Windows

Use a trusted sibling media library build and a local test clip long enough for the playback checks. The probe stages the selected clip and package in an isolated cadence profile. It checks docking during playback, expanding a browser folder, scanning, settings, Escape, opening an item and toggling playback with Space.

~~~powershell
$stage = Join-Path (Resolve-Path target) ("library-" + [guid]::NewGuid().ToString("N"))
cargo run --locked -p openplayer-plugin -- package ../openplayer-plugins/native/media-library $stage
./tools/benchmarks/windows-effects.ps1 -Cases workspace310 -Media C:/Media/sample.mkv -Example $stage
~~~

Also resize across the 1024 logical pixel navigation breakpoint, dock and expand a scrolled page, then verify that the current item remains visible and the native title bar remains accessible.

For the Windows test harness, `library-start` takes a fresh, staged cadence profile with an enabled library and the `workspace.start` preference. Exercise it with `OPENPLAYER_BENCH_WIDTH` set to 1280 and 640. It checks the empty workspace, server form and home section preferences. The ignored `seed_independent_catalog_preview` test can stage a development profile from the trusted `media-library.opplugin` under an empty preview directory inside `target`. Use a copy of the generated storage directory for the test.

For a playback comparison, run the isolated `catalog-load` case with a local 4K PQ fixture, and the `views240` case with `OPENPLAYER_WALL_BENCH` pointing to a long silent local clip. Run again with `OPENPLAYER_SCAN_FIXTURE=1` and 10,000 synthetic file entries in the isolated profile's `fixtures` directory. Compare progress, UI timer intervals and submitted frames on the same machine. Timer latency is not a measurement of video frame latency.

## File clipboard on Windows

Use an isolated desktop and a disposable profile. Check the [clipboard permission](../plugins/native-sdk.md#clipboard-writes-in-34), private mode and ownership of completed exports. Paste two exported paths containing spaces and Unicode into Explorer. Verify that a locked clipboard or an invalid request leaves existing content intact. Repeat these checks before replacing the platform adapter with upstream support.

## Windows picture and presentation

- Start with a 10-bit grayscale ramp tagged BT.2020 and PQ. Run the isolated cadence case `picture250` with a quiet, static ramp at least ten seconds long. It checks the RGB10A2 buffer, distinct green-channel codes, SDR mapping and the response to brightness. Use `high-depth` to confirm enhancement stays off for 10-bit material.
- On a physical HDR display, enable Windows HDR and play PQ and HLG clips. Compare the Ctrl+Shift+P source and output lines with the monitor signal. Check near-black levels, highlights, subtitles, SDR-only mode and tone mapping. Move the window to an SDR monitor and back. Repeat paused, resized and fullscreen. Switch to 8-bit SDR and check that settings reset and enhancement eligibility return when requested.
- At 100%, 150% and 200% scaling, drag a slider across other controls and release outside its track. Confirm one seek, unchanged neighboring controls and no stranded drag on focus loss. Test the picture panel during playback and restore saved settings after restarting.

From the repository root, create a reproducible input with a 10-bit x265 build of FFmpeg and run the isolated check in PowerShell 7.

```powershell
New-Item -ItemType Directory -Force target/benchmarks | Out-Null
ffmpeg -v error -f lavfi -i "nullsrc=size=1280x720:rate=30,format=yuv420p10le,geq=lum='64+876*X/W':cb=512:cr=512" -t 12 -c:v libx265 -preset ultrafast -x265-params "pools=5:log-level=error:lossless=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc" target/benchmarks/ramp250.mkv
./tools/benchmarks/windows-effects.ps1 -Cases picture250 -Media target/benchmarks/ramp250.mkv
```

Optionally set `OPENPLAYER_BENCH_SDR` to the absolute path of an 8-bit SDR file before running `picture250` to exercise two round trips between files. For motion tests, run `-Cases presentation250` with a moving clip of at least ten seconds. It records four samples 1.4 seconds apart. Compare decoder and presentation drop counts across samples to distinguish startup drops from sustained losses. Check submission and DXGI rates separately.

## Performance comparisons

For the Windows video wall, run the isolated `views240` cadence probe in release mode with the wall plugin and a silent primary clip. Set `OPENPLAYER_WALL_BENCH` to the absolute path of a quiet local MKV lasting at least 30 seconds to measure four independent sessions of the same file. Use OPENPLAYER_WALL_SECONDS to override the duration (4 to 3600 seconds) with a sufficiently long fixture. After warmup the default probe reports 12 seconds of process CPU time, UI timer intervals, media position deltas and submitted frames per second. Compare identical fixtures, display scaling and window sizes on the same PC. Submitted frames do not measure monitor scanout. No performance number gates releases.

Without that variable, check 2, 4, 9 and 16 views, pause, zoom, synchronized seeking, restoring paused views, closing, reconnecting and software fallback. Check an empty main player as well as a paused video. Verify that moving between tiles reveals the controls and that closing the wall restores the main video. Click both switches on Layout, press F11, then press Escape without clicking a tile. Verify the previous window size, active streams and layout settings. Repeat with F11 to exit, then collapse the sidebar from a focused control. Drag the title area and a tile beyond the movement threshold. Verify the OS window coordinates actually change on both drags. Checking the initial mouse-down alone misses cases where GPUI consumes the native move request. Shift-drag between tiles to swap and verify the window stays put. Middle-click twice to enter and leave full screen. With two paused files, check that Left/Right seek only the selected tile by five seconds, Up/Down adjust only its volume, and Ctrl+arrows change the audio focus. In the seek input, Left/Right must still move the caret.

Before timing a warm folder, check a mix of portrait and landscape clips against individual previews. Repeat after hovering, resorting and relaunching. Check that **Show in folder** selects the requested filename, including spaces and non-ASCII characters.

Open Sort and Category with playback stopped and hold the pointer still. Both menus should be readable immediately. Select files with the same long prefix, switch between grid and list, and check selection, scroll position and filename suffixes. Reopen the browser to check the saved layout. Hover over a long name, an audio file and a damaged file. Check that the name wraps above the available details and that moving to the next item never shows stale metadata. Scrub a thumbnail while the details are open.

Repeat the long-name check in Playlist and Recent. Both ends should remain visible in narrow rows. Hover across files with different resolutions, then select a row with its tooltip visible. Check that hovering over a network stream does not open another connection. On a solid video background, compare Playlist, Tracks and a plugin popover without a manifest override at 0%, 70% and 100% panel opacity. With two frame generation providers installed, verify that the running dot stays centered on its button when switching the interface language.

Click opposite ends of Sort and Category. Each menu should align to its button's left edge with a small gap and follow it when resizing into icon-only mode. Check the right edges of settings and plugin selectors the same way. Reduce the window height until a menu opens above its trigger. Verify the trigger stays visible, Escape dismisses the menu, and selecting an item leaves controls underneath untouched. Right-clicking a file should still open its menu at the pointer.

In list view, select a mix of bookmarked and ordinary files using both the row and the trailing checkbox. Each click should toggle exactly one selection. Double-click the checkbox and confirm the browser stays open with the original count. Check that bookmarks sit beside the checkboxes, thumbnails stay clear, and an unselected row under the pointer stays distinct from selected rows. Repeat in a narrow window.

Include a clip with a long black opening, a portrait encoded using a rotation tag, and a clip with two distinct scenes. Check the duration badge, the first hover frame and both ends of the scrub range. Move quickly to a second card while the first seek runs. No frames should carry over. With reduced motion enabled the cards should remain still. Run `measure_cover_loading` with the same `OPENPLAYER_COVER_SAMPLES` directory on each build. The timing starts after the hover delay. Use the ignored `inspect_sampled_previews` test with a disposable `OPENPLAYER_COVER_OUTPUT` directory to inspect the selected covers and two fixed positions.

For Windows, run the [registration-free probe](../../tools/windows-thumbnail-provider/README.md) against the packaged DLL and the system provider. Keep the first extraction separate from repeated calls. Run `apps/desktop/scripts/test-windows-thumbnails.ps1` to test installation and restoration in a temporary registry namespace. On a test profile, also check fresh Explorer filenames with and without the optional component and after an OTA update.

On Windows, stage the full installer and the smaller update with both checksums. Check the HTTP request log for a matching libmpv and confirm it requests only the smaller package. With a missing or different runtime the client should choose the full installer. Standalone execution of the smaller package must leave the installation unchanged.

For an installed update, throttle the download and check the byte counter, percentage and speed. Interrupt a transfer and corrupt a package separately. Neither failure should launch setup. Retry a valid update, check that exactly one updated player opens and verify the retained settings. Run the interactive installer separately to check the normal finish page.

For 4.4, start with Apple silicon frame delivery, collect a Linux comparison on Bazzite and check Windows for regressions. Follow the [measurement plan](../../tools/benchmarks/4.4.0-plan.md) and [baseline references](roadmap.md#performance-references). A measurement alone never blocks a build, merge or release. Report freezes, failure to release resources and lost playback as separate functional issues.

1. Record the build or commit, OS, CPU, GPU and driver, display refresh, viewport in physical pixels, power mode, media, cache state, active decoder and plugin settings. Use the same machine, media and settings for the released build and the candidate. Keep separate reports for different machines. For context, repeat comparable scenarios in mpv, PotPlayer on Windows and VLC where available.
2. Measure cold launch from process start to the first interactive window. Separately time an open in a running app to the first visible video frame, a browser request to the first visible browser view, and input to visible feedback. Report cold and warm runs separately. Retain sample counts and raw timings, and report medians and tail latency when the sample size supports it.
3. Sample idle, browsing, preview playback, normal playback and the settled state after stop. Use the same settling interval and record it. Compare Windows private working set, process CPU and GPU memory separately. Repeat open, seek, loop and stop to distinguish retained caches from continuing growth. Record the equivalent OS metric by name on macOS and Linux.
4. Compare 1080p, 4K and, where supported, 8K. Record codec, bit depth, source rate and hardware decode status. For effects, separate target rate, submitted base frames, generated frames and visible frame intervals. Note skipped frames, GPU waits and fallback behavior. A playback clock advancing alone cannot demonstrate visible output.

## Published build upgrade

The [automated fixture](../../.github/workflows/package-validation.yml) builds two versions from the same checkout. Also test a real upgrade in a disposable account on each supported package path.

1. Install the matching [previous stable package in the same major series](https://github.com/AreChen/OpenPlayer/releases). Seed known history and resume positions, directory and media favorites, theme, keyboard shortcuts, playback bar visibility and approved API 2 and API 3 plugins. Keep a copy of the isolated profile.
2. Play a different file and stream in Incognito. Turn it off during playback, stop and restart. Confirm the old entries remain visible and neither private item appears.
3. Upgrade in place using the candidate installer or package. Relaunch with the same profile. Check playback, saved state and plugin actions. Unchanged packages should retain approval. Check that a changed plugin asks for approval again.
4. Record the source and destination versions, package type, platform and result. Keep the existing cancellation, checksum failure and next-patch checks as separate evidence.

## CUDA XeMFG and DLSS NR on Windows x64

Use a Windows x64 profile with the verified runtimes, a 60 Hz display and a seekable local SDR clip with audio and an object moving a fixed distance in every source frame. Test a 10 fps clip and a 24 or 30 fps clip. Record the GPU, driver, display refresh, video size and active backend. Compare standard playback, CUDA XeMFG at 2×, 4× and 6×, DLSS NR, and both effects together. [CUDA XeMFG setup](../plugins/native-sdk.md#cuda-xemfg-frame-generation-on-windows-x64) · [DLSS NR setup](../plugins/native-sdk.md#dlss-nr-on-windows-x64)

- Open both effects from the playback bar and from Settings. Hide one control and show a normally hidden plugin control. Relaunch and confirm the choices persist. Resize to a narrow window and open available controls from the overflow.
- Capture the window at the display refresh rate and count the changes in the moving object's position against the capture timestamps. Confirm that the visible object moves through intermediate positions between consecutive source frames. Use a fast camera pointed at the display if desktop capture misses the video plane.
- Compare a detailed video region with **Show original** and **Show enhanced** at the same paused timestamp and output size. Change style, strength, texture detail and local tone independently. Enable the automatic skin mask and change skin detail. Relaunch to verify the saved settings and frame rate limit.
- Test 30 fps media at 4× with NR off and then with NR limited to 15 fps. Verify interpolation targets of 120 and 60 fps respectively, while the media clock keeps advancing at its normal speed. Confirm that GPU pressure can display base frames while recovering. Record the measured display cadence separately from the requested target.
- With 30 fps media at 1280×720, switch NR and XeMFG in this order without reopening the file. Use 15 fps at 2×, 15 fps at 4×, 30 fps at 2×, 10 fps at 2× and finally 15 fps at 6×. After each change, allow one second to settle and measure six seconds of playback. Compare submitted source frames and additional frames queued separately. For the final step, 90 source frames and 450 additional frames describe the target on that timeline. Check for a frozen picture, effect restarts and long DXGI calls even if audio advances.
- Switch between 2×, 4× and 6× in quick succession. Seek backwards and forwards during playback, including while the NR limit is active. Verify the first frame after a seek is a base frame and that interpolation resumes. Resize and disable each effect while the other is active.
- Use two NVIDIA adapters with identical names. Confirm they appear once per physical GPU with distinct PCI addresses. Assign each effect to a different card, relaunch and verify the saved UUIDs and actual execution adapters. Repeat with both effects on the same card.
- Loop a short clip with both effects enabled through several end-of-file boundaries. Verify that enhancement resumes after each boundary and that a stalled GPU queue gets a bounded rebuild while standard playback continues. Loop across two compatible clips and confirm the selected effects carry through the transition.
- Exercise pause, resume, exact seek, seekbar drag, frame stepping, resize, fullscreen, and control and subtitle redraws. Check that GPUI controls remain visible and interactive, and verify that interpolation history resets across seeks and size changes.
- Use a synthetic moving pattern with visible detail in all four quadrants. Switch between a 1280×720 client and a 2560×1440 display with NR at 15 fps and 2× interpolation, first with XeMFG and then with LSFG4. Check the first full-sized frame for an image confined to the upper left or transparent regions. Check the windowed return separately for a cropped frame. Confirm that both effects resume, including after a paused resize and a seek. Record sampling intervals since a window capture can miss a short flash.
- Run LSFG4 at 4× with original resolution and NR off. Enter and leave fullscreen six times at 250 ms intervals, then repeat with 800 ms between changes so the texture size actually changes. End one run in fullscreen. After settling, verify the requested processing size, advancing video and increasing generated-frame count. Check for effect restarts, device removal and new display-driver errors. Repeat with NR limited to 15 fps. On Windows run `rtk cargo test --locked -p openplayer-video-effects warp_resize_fences_the_provider -- --ignored` to exercise the queue drain with a delayed provider.
- Disable each effect and its plugin during playback. Stop, replace media and exit with effects active. Confirm that playback and controls continue when an effect is disabled, and that the runtime files are released when their effect stops.
- Start with missing or mismatched DLLs, an unsupported adapter, HDR, an unknown frame rate or a stream. Confirm that the panel reports the condition and that standard playback is usable. Check the ordinary playback baseline on Windows, macOS and Linux, including X11 and Wayland.
