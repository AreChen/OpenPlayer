<p align="center"><img src="docs/assets/readme/openplayer-orbit.webp" width="100%" alt="OpenPlayer beside a violet ringed planet"></p>

<p align="center"><strong>An open-source desktop player for video and audio, built with Rust and libmpv.</strong></p>
<p align="center"><a href="https://github.com/AreChen/OpenPlayer/releases/tag/v3.5.0">Download OpenPlayer</a> · <a href="https://player.playones.com/">Website</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="docs/architecture/README.md">Architecture</a> · <a href="docs/architecture/roadmap.md">Roadmap</a> · <a href="LICENSE">GPLv3</a></p>

## Watch

Open a film and the window fits its frame, including portrait footage. Move the pointer out of the picture and the controls disappear. Bring it back to scrub, switch tracks or step through individual frames.

On Windows, open **Settings → Picture** while watching to adjust brightness, contrast, saturation, hue, gamma and sharpening. HDR output follows the display by default. You can also choose SDR only. Press **Ctrl+Shift+P** to compare the source format with the player’s output.

![OpenPlayer playing Arctic Passage with its compact transport and elapsed-time display](docs/assets/readme/playback.webp)

## Browse

Double-click the empty window to browse. Jump straight to a path, pin a folder, or save individual titles to Media favorites. Videos have thumbnails and silent hover previews. Search includes subfolders, and the browser remembers your last folder, sorting and filters.

![The English media browser showing two folders and three Arctic Passage video previews](docs/assets/readme/media-browser.webp)

Both screenshots show the released Windows player running in English. The cover and the sample footage were created for this project. [Image credits](docs/assets/readme/credits.md)

## Plugins

Open **Settings → Plugins → Discover** to search by name or category. Review the permissions before installing. In OpenPlayer 3.1, new plugins from Discover and local `.opplugin` packages you confirm are enabled by default. You can disable them in **Settings → Plugins**. AI access stays off by default. If you used bundled plugins in an earlier version, install them here once.

Install [Media Library 3.1.1](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.1.1) to browse local folders, Jellyfin, OpenList and WebDAV. On Windows x64, AI Subtitles can transcribe the selected audio track of Jellyfin videos locally.

Install [Multi-Stream Wall](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0) to watch up to 16 local videos and streams together. Click a view to listen or double-click to enlarge or restore it. In windowed mode, drag a view to move the window or hold Shift and drag to swap views. Use Left/Right to seek and Up/Down to change volume. Middle-click or press F11 for full screen.

On Windows x64, **AI Subtitles** can translate text tracks with a Responses-compatible service you configure. **Save on device** stores your key in Windows Credential Manager. **Reset service** clears the URL, model and key. For local recognition, select CPU or CUDA in the subtitle studio, then download a runtime and model. Audio stays on your device. Translating existing text tracks requires neither download. Update [AI Subtitles](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.1.1) and [Subtitle Typography](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0) in the plugin center after updating OpenPlayer.

In **Settings → Plugins**, install or update [Video Export and Capture Tools 3.4.0](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.4.0). With FFmpeg installed, you can export a whole video or a selected range as MP4, MKV, GIF or animated WebP. On Windows, you can also capture original video or include supported NR and LSFG4 effects.

In the IPTV sidebar, load an M3U URL, browse groups and search channels. Select a channel again to cycle through its sources. Add Video Export and IPTV to the playback bar in **Settings → Playback bar**.

Right-click the player to open Capture Tools. In **Settings → Shortcuts**, assign a key to save a PNG screenshot. On Windows x64, press **Ctrl+Shift+P** during playback to inspect frame rates and GPU timings.

Build your own tools with the [Rust SDK 3](docs/plugins/native-sdk.md), [plugin CLI](tools/plugin-cli/README.md) and [official examples](https://github.com/AreChen/openplayer-plugins/tree/main/native).

## Use an AI assistant

AI access starts off. In **Settings → AI access**, enable it and select Codex, Claude Code, OpenCode or Pi. Pi needs a compatible MCP adapter. Starting with 3.4.0, connected assistants can launch OpenPlayer, control playback, read local media and history, extract subtitles and frames, install plugins and call enabled plugins. Clients may send content to cloud models. On Windows, playback continues when the assistant exits. After reconnecting, the assistant can find each open window by its original instance ID.

Ask your assistant to turn a course into a playlist or find four IPTV channels and open them in Multi-Stream Wall. With the Media Library plugin, you can also save episode summaries based on subtitles. See [setup and examples](docs/architecture/control-3.md) and the [official 3.0.0 plugins](https://github.com/AreChen/openplayer-plugins/releases/tag/v3.0.0).

## Get OpenPlayer 3.5.0

| Platform | Download |
| --- | --- |
| Windows x64 | [Windows installer](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_x64-setup.exe) |
| macOS | [Apple Silicon DMG](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_arm64.dmg) · [Intel DMG](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_x64.dmg) |
| Linux x64 | [Debian package](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_amd64.deb) · [AppImage](https://github.com/AreChen/OpenPlayer/releases/download/v3.5.0/OpenPlayer_3.5.0_amd64.AppImage) |

Both 3.5.0 and 2.5.1 use ad hoc signatures on macOS and have not been notarized by Apple.

In **Settings → About**, regular updates stay within the current major version. OpenPlayer 2.5.1 offers a separate, optional upgrade to 3.x using the full installer. OpenPlayer shows progress and speed, then verifies the SHA-256 before installation. Starting with 2.3.0, Windows downloads a smaller update when the installed libmpv matches the next release. Linux may request authorization. If OpenPlayer cannot replace the macOS app, it opens the disk image for manual installation. [Release notes and checksums](https://github.com/AreChen/OpenPlayer/releases/tag/v3.5.0)

## Get OpenPlayer 2.5.1

| Platform | Download |
| --- | --- |
| Windows x64 | [Windows installer](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_x64-setup.exe) |
| macOS | [Apple Silicon DMG](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_arm64.dmg) · [Intel DMG](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_x64.dmg) |
| Linux x64 | [Debian package](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_amd64.deb) · [AppImage](https://github.com/AreChen/OpenPlayer/releases/download/v2.5.1/OpenPlayer_2.5.1_amd64.AppImage) |

[OpenPlayer 2.5.1 installers and checksums](https://github.com/AreChen/OpenPlayer/releases/tag/v2.5.1) · Earlier 2.x versions can update to 2.5.1 in the player.

## Play from source

Build the companion with `cargo build --locked -p openplayer-control --bin openplayer-mcp` to test integrations alongside the debug player.

On `main`, Windows, macOS and Linux share a GPUI Fast interface written in Rust. Windows presents video through D3D11. The macOS and Linux builds use libmpv's software render API to place frames in the GPUI scene.

Install Rust 1.100.0 and the libmpv development files for your platform, then run this from the repository root. [Build prerequisites](docs/architecture/README.md#build)

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/your/video.mp4"
```

[Rust plugin SDK](docs/plugins/native-sdk.md) · [Official plugins](https://github.com/AreChen/openplayer-plugins/tree/main/native) · [Playback and window checks](docs/architecture/regression-checks.md) · [Native dependencies](docs/native-deps/README.md) · [Report an issue](https://github.com/AreChen/OpenPlayer/issues)

## Contributors and license

Thank you to [TuXEKRO](https://github.com/TuXEKRO) for OpenPlayer’s first external pull request, [Spanish language support (#9)](https://github.com/AreChen/OpenPlayer/pull/9). See [all contributors](https://github.com/AreChen/OpenPlayer/graphs/contributors) or [help translate OpenPlayer](CONTRIBUTING.md).

Starting with 3.6.0, OpenPlayer is distributed under the [GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`). Commercial use and sale are permitted. If you distribute a version covered by the GPL, including a modified build, you must preserve the applicable notices and provide recipients with the corresponding source under the GPL.

[Release archives](https://github.com/AreChen/OpenPlayer/releases) include the source for each tag. Earlier MIT releases retain their terms. See [NOTICE](NOTICE) for the original copyright and permission notice. [Native dependencies](docs/native-deps/README.md) and separately distributed plugins have their own licensing information.
