# OpenPlayer on Windows

The Windows executable and NSIS installer use one native GPUI Fast window. libmpv renders video through D3D11 and DirectComposition without a WebView dependency. GPUI Motion respects the Windows animations setting. The current video composition path targets 8-bit SDR.

With NR or frame generation active, the host hides native text subtitles before libmpv renders the enhancement input. It sends timed text and live translations to a transparent DirectComposition surface above the enhanced video and below GPUI controls. Its OSD-only libmpv context opens no media and decodes no video. The layer is removed when no longer needed. Normal playback uses the existing subtitle path.

During enhancement, ASS/SSA uses plain cue text and the player's subtitle styling. Select normal playback for authored effects. Unsupported visible bitmap tracks fall back to ordinary playback. Captions burned into the source pixels cannot be separated.

Playback uses the active Windows audio output when available. If Windows has no usable output device, libmpv keeps playback and its timeline running silently.

## Run and package

Use rustup with the x64 MSVC host and PowerShell. Cargo selects Rust 1.100.0 from the project toolchain file. From the repository root:

~~~powershell
./apps/desktop/scripts/restore-windows-mpv.ps1
$env:PATH = "$(Resolve-Path vendor/native/mpv/windows-x64);$env:PATH"
cargo run --locked -p openplayer-desktop --bin openplayer-desktop -- "C:\Media\sample.mp4"
~~~

Use `--adapter INDEX` to select a DXGI adapter. Set `OPENPLAYER_WINDOWS_SMOKE_PROFILE` to a name such as `regression` for isolated playback and preference data. See [native runtime metadata](native-deps/README.md) for the pinned binary and checksums.

Install NSIS and run the package script from the repository root:

~~~powershell
./apps/desktop/scripts/build-windows.ps1
~~~

Windows setup stores libmpv as a separate Zstd level 22 payload. The standalone [packing tools](../tools/windows-mpv-pack/) build with their own lockfile and static CRT. The packer reuses a cached archive under `target/windows-mpv-pack` only after checking the decoded size and SHA-256 against the pinned DLL. Keep NSIS compression non-solid so setup can skip both the archive and the helper when the installed DLL matches. On a clean install or repair, the helper writes a temporary file beside the destination, verifies it and replaces the DLL before setup writes the player. The helper runs only during setup. The build also emits `OpenPlayer_<version>_x64-update-<libmpv-sha256>.exe` for in-app upgrades. Keep the complete installer and both SHA-256 files in each release. The updater accepts a smaller payload only when it matches the installed runtime and the release also has a complete package. A missing or invalid Lite download falls back to the complete installer. Lite setup requires `/UPDATE` and a registered installation. It rechecks the runtime before stopping the player and rejects a mismatch with exit code 23.

The installer is created in `target/release/bundle/nsis/`. The package includes libmpv and uses a statically linked Visual C++ runtime. The finish page offers two independent options. **Launch OpenPlayer now** is selected by default. **Choose default apps in Windows Settings** opens the system settings page. During upgrade and removal, the installer closes the process that is using the files in the selected installation directory.

## Default player

Open **Settings → Playback → Default Player** to check how many supported file types currently open with OpenPlayer. Choose **Open Windows Default Apps**, then select OpenPlayer for the file types you want. The File Explorer preview controls register thumbnails and media metadata for the selected formats.

## Search

Use the search field at the top of Settings to jump to a setting, shortcut or plugin page. Discover has a separate filter for plugin names, authors, tags and repositories. All three searches, including the file browser, accept multiple words in any order, Chinese characters, pinyin or initials. Matching ignores case, common Latin accents and character width and matches hiragana to katakana. File search stays local and matches file and directory names. Matches appear as the scan runs. Open a result immediately or select multiple files while the footer tracks progress. The browser appends new matches and applies the selected sort when the scan finishes, preserving selections by full path. The result limit is 1,000. Narrow the query if the limit is reached.

## File browser

Use **Sort** to order folders and files by name, file type, modified date, or size. Choose ascending or descending in the same menu. **Category** lets you show all items, video, audio, or folders. **Only media** starts off for new preferences. Turn it on to show playable video and audio files. Selecting **Folders** turns it off. These controls apply to search results, and the search still scans subfolders.

The browser remembers its last folder, sort order, category, and **Only media** setting between sessions. Opening a local video sets its folder as the starting location for the next browse.

## Window fitting

In windowed mode, OpenPlayer fits the window to the video's aspect ratio within the available display area. Dragging a window edge pauses automatic fitting for the session. Press **Ctrl+H** or choose **Fit Window to Video** from the right-click menu to resume it. In narrow windows, secondary playback actions are available under **More playback controls**. In fullscreen, **Fit** shows the entire image and **Fill** covers the display by cropping it.

## Updates

OpenPlayer 2.x checks the GitHub release list in the background. To check immediately, open **Settings → About → Check for Updates**. Choose the available update to download, verify and silently install it. Setup closes the running player and launches the updated version. Clients predating 2.3.0 still download the full installer. Settings, playback history and favorites are stored outside the installation directory.

Stable 2.x releases are marked **Latest** on GitHub. The 2.x checker selects compatible stable releases from the releases list. The published 1.6.10 About page can display the latest 2.x release and opens its download link when clicked. [Release workflow](../.github/workflows/release.yml)
