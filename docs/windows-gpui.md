# OpenPlayer on Windows

The Windows player uses native GPUI Fast windows. libmpv uses D3D11 by default. The [optional Vulkan renderer](architecture/windows-vulkan.md) can also draw local video into a shared texture. Both use DirectComposition for presentation. GPUI Motion respects the Windows animations setting. The [primary surface](architecture/README.md) supports 10-bit output on compatible displays. Video enhancement uses an independent 8-bit SDR path. The two paths share a visual, so the player tracks its position separately from the primary swap-chain buffer size.

With NR or frame generation active, the host hides native text subtitles before libmpv renders the enhancement input. It sends timed text and live translations to a transparent DirectComposition surface above the enhanced video and below GPUI controls. Its OSD-only libmpv context opens no media and decodes no video. The layer is removed when no longer needed. Normal playback uses the existing subtitle path.

During enhancement, ASS/SSA uses plain cue text and the player's subtitle styling. Select normal playback for authored effects. Unsupported visible bitmap tracks fall back to ordinary playback. Captions burned into the source pixels cannot be separated.

When recording enhanced video with subtitles, the player reads back a changed subtitle layer through a reusable D3D11 staging texture. The encoder caches only the span containing visible pixels when it has to scale a layer. A new layer or a change in output dimensions invalidates that cache. For performance comparisons, measure the first frame of a new cue separately from repeated frames and clears.

Offline export without interpolation submits the upload, optional NR processing and readback in one D3D12 command list. The output callback consumes tightly packed rows before unmapping. Padded rows use a reusable buffer. Real-time recording hands owned frames to the encoder thread.

Playback uses the active Windows audio output when available. If Windows has no usable output device, libmpv keeps playback and its timeline running silently.

## Run and package

Use rustup with the x64 MSVC host and PowerShell. Cargo selects Rust 1.101.0 from the project toolchain file. From the repository root:

~~~powershell
./apps/desktop/scripts/restore-windows-mpv.ps1
$env:PATH = "$(Resolve-Path vendor/native/mpv/windows-x64);$env:PATH"
cargo run --locked -p openplayer-desktop --bin openplayer-desktop -- "C:\Media\sample.mp4"
~~~

Use `--adapter INDEX` to select a DXGI adapter. Set `OPENPLAYER_WINDOWS_SMOKE_PROFILE` to a name such as `regression` for isolated playback and preference data. See [native runtime metadata](native-deps/README.md) for the pinned binary and checksums.

Install NSIS 3 (x86 Unicode) and the MSVC x86 build tools. The player and its Shell providers are x64. Only the [native setup pages](../tools/windows-setup/) run in the 32-bit NSIS process. From the repository root, run

~~~powershell
rtk proxy rustup target add i686-pc-windows-msvc
./apps/desktop/scripts/build-windows.ps1
~~~

The installer uses the original OpenPlayer SVG and one gradient across the window. The [setup renderer](../tools/windows-setup/src/paint.rs) draws a premultiplied alpha contour at the current scale. The ordinary GDI window region remains available if the display driver rejects layered windows. These components run only during setup.

After building, run the following checks from PowerShell 7. The first checks all four corners from 75% to 200% scaling. The second drives all nine languages in an isolated wizard with no installation sections that write to the system. Pass `-Makensis <path-to-makensis.exe>` if NSIS is installed at a custom location.

~~~powershell
rtk proxy cargo test --locked --manifest-path tools/windows-setup/Cargo.toml --target i686-pc-windows-msvc --target-dir target/windows-setup
./apps/desktop/scripts/test-windows-setup.ps1
~~~

Windows setup stores libmpv as a separate Zstd level 22 payload. The standalone [packing tools](../tools/windows-mpv-pack/) build with their own lockfile and static CRT. The packer reuses a cached archive under `target/windows-mpv-pack` only after checking the decoded size and SHA-256 against the pinned DLL. Keep NSIS compression non-solid so setup can skip both the archive and the helper when the installed DLL matches. On a clean install or repair, the helper writes a temporary file beside the destination, verifies it and replaces the DLL before setup writes the player. The helper runs only during setup. The build also emits `OpenPlayer_<version>_x64-update-<libmpv-sha256>.exe` for in-app upgrades. Keep the complete installer and both SHA-256 files in each release. The updater accepts a smaller payload only when it matches the installed runtime and the release also has a complete package. A missing or invalid Lite download falls back to the complete installer. Lite setup requires `/UPDATE` and a registered installation. It rechecks the runtime before stopping the player and rejects a mismatch with exit code 23.

The installer is created in `target/release/bundle/nsis/`. The package includes libmpv and uses a statically linked Visual C++ runtime. The finish page offers two independent options. **Launch OpenPlayer now** is selected by default. **Choose default apps in Windows Settings** opens the system settings page. During upgrade and removal, the installer closes the process that is using the files in the selected installation directory.

The Windows packaging script passes [windows-release.toml](../apps/desktop/scripts/windows-release.toml) to Cargo for the player and MCP binaries. The Windows upgrade fixture uses the same settings. This keeps the release profile for macOS, Linux, plugins and the separate Zstd unpacker unchanged. Running with `-SkipBuild` reuses the existing binaries, including their original compiler settings.

The [MCP bridge version](../crates/openplayer-control/Cargo.toml) is independent of the desktop version. Bump it for required bridge fixes, dependency security fixes affecting the bridge or incompatible transport changes. Desktop tools and schemas can change independently. Full and OTA installers reuse the exact payload or a same-version bridge matching its recorded SHA-256. Setup verifies a staged replacement before swapping it into place. A locked file triggers bounded retries and checks each process image against the exact installation path. The Windows upgrade fixture keeps two stdio clients open and verifies that the file and both connections survive a desktop patch.

For the Windows host-exit regression, run `python apps/desktop/scripts/test-control.py --host-exit --bin-dir <directory>` from an unpackaged desktop terminal with 64-bit Python, Explorer and FFmpeg. Place the desktop, MCP executable and pinned libmpv DLL together. This check uses a temporary profile under the current user's roaming data directory. Packaged terminals can redirect that directory to a private cache invisible to Explorer. The test closes a job containing the bridge, reconnects from another client and verifies two independent players. The regular smoke test uses a relocated data directory and checks direct launches and stdio disconnection separately.

## Compare package sizes

After building, adjust the tags to match your local packages. Omit the previous tag to show only current sizes. To compare two builds of the same version, repeat the tag and give the directory containing the earlier packages.

~~~powershell
node apps/desktop/scripts/package-sizes.mjs v3.2.0 target/release/bundle/nsis v3.1.1
node apps/desktop/scripts/package-sizes.mjs v3.2.0 target/release/bundle/nsis v3.2.0 C:\Builds\previous
~~~

The [release validation jobs](../.github/workflows/package-validation.yml) report the actual candidate downloads for each platform. The comparison uses the highest earlier stable version in the same major series. Only the Windows job downloads the previous full installer to inspect the compressed player, MCP and libmpv blocks with 7-Zip. These blocks are already counted in setup. OTA is a separate download. A missing baseline or unavailable 7-Zip leaves the remaining measurements visible. Sizes are informational and do not block releases. Ordinary CI runs the [report tests](../apps/desktop/scripts/package-sizes.test.mjs) without building extra packages.

## Default player

Open **Settings → File associations** to see all supported extensions. A play icon marks formats that already open with OpenPlayer. Hover over an extension to see its current handler. Choose **All**, **Common**, **Video**, **Audio**, **Other apps** or **Unset** to replace the selection while keeping the full list visible. Adjust individual checkboxes and click **Apply**.

OpenPlayer registers the selected formats as supported types for the current user. It can supply a file class when both the effective handler and the registered class are missing. Existing classes and Windows user choices are preserved. If confirmation is needed, Settings opens once for the remaining formats. Returning to OpenPlayer refreshes the counts and keeps only unresolved items checked. **Change in Windows** opens Settings directly.

The direct Windows installer adds two File Explorer commands. Open **Settings → Interaction → Context menu** and choose **Customize** beside **File Explorer context menu**. Use **+** to add a command or **−** to hide it. The preview updates after each successful change. This leaves the player's menu and default app settings alone. Windows controls the order and may show the commands under **Show more options** on Windows 11.

- Select media files or folders and choose **Play with OpenPlayer** to open one new playlist. When OpenPlayer is already the default for every selected file, use the usual **Open** command. Windows keeps your double-click defaults.
- **Add to OpenPlayer playlist** appends local media to the frontmost available player without interrupting playback. With no player open it starts one. Folder selection includes supported files in that folder, skipping subfolders. Ordinary launches still create independent windows.

The [selection handler](../tools/windows-plugin-preview/src/selection.rs) receives the complete selection from Windows in one call. Setup [updates both current and legacy file associations](../apps/desktop/scripts/openplayer-explorer.nsh) without writing UserChoice. No plugin code runs in Explorer.

On supported Windows 11 builds OpenPlayer opens its [Default Apps page](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-default-apps-settings). When only one type remains, it uses UI Automation to locate that row in the foreground Settings window. The row identifiers can change across Windows builds. If navigation is unavailable, select the format manually on the Windows page. [Windows requires user confirmation](https://learn.microsoft.com/en-us/windows/apps/develop/windows-integration/default-apps-platform) and OpenPlayer never selects an app or confirms the dialog for you.

File Explorer preview registration is independent of default apps. During full interactive setup, select **Show video thumbnails in Explorer** to use the [optional provider](../tools/windows-thumbnail-provider/) for MP4, M4V, MOV, MKV and WebM. It is off by default. Updates keep the selection. Run full setup again and clear the checkbox to restore the previous handlers. The installer leaves third-party providers alone.

Windows loads the [COM DLL](../tools/windows-thumbnail-provider/) in the standard thumbnail host. Media Foundation tries first. On a decode failure the DLL can serve bounded stream reads to an isolated preview process from this installation. It does not open a player window. If Windows Media Foundation is missing, setup leaves the option unavailable. Windows ignores per-user COM registration for an administrator with UAC disabled. Setup then retires any old OpenPlayer thumbnail registration and leaves Windows or another provider in charge. It never changes UAC or writes a machine-wide class. See [Microsoft’s description of the merged Classes view](https://learn.microsoft.com/en-us/windows/win32/sysinfo/merged-view-of-hkey-classes-root).

Explorer caches static images, so use a fresh filename to compare frame choices. OpenPlayer's media browser has its own cache and uses libmpv independently of this option. Hover for a short preview or move horizontally across the picture to scrub. Reduced motion disables both interactions.

## Search

Use the search field at the top of Settings to jump to a setting, shortcut or plugin page. Discover has a separate filter for plugin names, authors, tags and repositories. All three searches, including the file browser, accept multiple words in any order, Chinese characters, pinyin or initials. Matching ignores case, common Latin accents and character width and matches hiragana to katakana. File search stays local and matches file and directory names. Matches appear as the scan runs. Open a result immediately or select multiple files while the footer tracks progress. The browser appends new matches and applies the selected sort when the scan finishes, preserving selections by full path. The result limit is 1,000. Narrow the query if the limit is reached.

## File browser

Use **Sort** to order folders and files by name, file type, modified date, or size. Choose ascending or descending in the same menu. **Category** lets you show all items, video, audio, or folders. **Only media** starts off for new preferences. Turn it on to show playable video and audio files. Selecting **Folders** turns it off. These controls apply to search results, and the search still scans subfolders.

The browser remembers its last folder, sort order, category, and **Only media** setting between sessions. Opening a local video sets its folder as the starting location for the next browse.

## Window fitting

In windowed mode, OpenPlayer fits the window to the video's aspect ratio within the available display area. Dragging a window edge pauses automatic fitting for the session. Press **Ctrl+H** or choose **Fit Window to Video** from the right-click menu to resume it. In narrow windows, secondary playback actions are available under **More playback controls**. In fullscreen, **Fit** shows the entire image and **Fill** covers the display by cropping it.

## Updates

OpenPlayer 2.x checks the GitHub release list in the background. To check immediately, open **Settings → About → Check for Updates**. Choose the available update to download, verify and silently install it. Setup closes the running player and launches the updated version. Clients predating 2.3.0 still download the full installer. Settings, playback history and favorites are stored outside the installation directory.

GitHub **Latest** follows the highest stable version. The in-app checker selects compatible releases within the installed major version. OpenPlayer 2.5.1 offers a separate, optional upgrade to 3.x. [Release workflow](../.github/workflows/release.yml)
