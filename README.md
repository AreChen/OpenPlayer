<p align="center">
  <a href="https://player.playones.com/"><img src="docs/assets/readme/openplayer-orbit.webp" alt="OpenPlayer" width="100%"></a>
</p>

<p align="center">
  <strong>A high-performance, AI-native, extensible media player for Windows, macOS and Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Download-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Download"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/Website-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="Website"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/Plugins-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="Plugins"></a>
  <a href="docs/architecture/README.md"><img src="https://img.shields.io/badge/Docs-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Docs"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/Issues-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Issues"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/%E2%9C%93_English-7753C5?style=flat" alt="✓ English" height="24">
  <a href="README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## Highlights

| Feature | What you can do |
| --- | --- |
| **Native playback** | Play local files with libmpv and a native Rust interface built on GPUI Fast. Step through frames or scrub with thumbnail previews. |
| **Picture quality** | On Windows, play in HDR or add frame generation with LSFG4 or XeFG and neural rendering with DLSS NR on compatible hardware. |
| **Media library** | Install the library plugin to browse local folders, Jellyfin, OpenList and WebDAV. Pick up an episode where you left off. |
| **Extensions** | Install individual plugins for IPTV, recording and clip export, or build your own with Rust and WebAssembly. |
| **AI controls** | Connect an assistant over MCP to search subtitles, arrange playlists and control individual player windows. |
| **Multi-stream wall** | Watch up to 16 videos and live streams together. Click a tile to listen to it or double-click to enlarge it. |

## Inside OpenPlayer

![OpenPlayer playing Arctic Passage with the playback bar visible](docs/assets/readme/playback.webp)

<details>
<summary>Browse folders with video previews</summary>

![Browse folders with video previews](docs/assets/readme/media-browser.webp)

</details>

## Download

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Download_latest_release-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Download latest release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

In the release page’s **Assets** list, choose the installer by its filename ending.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg` · Intel `x64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

The macOS disk images are ad hoc signed and have not been notarized by Apple.

Check for updates in **Settings → About**. On Windows, the player selects **Lightweight update** when the installed libmpv checksum matches. macOS and Linux download the full package.

## Plugin ecosystem

Open **Settings → Plugins → Discover**, select a plugin and review its permissions. New installations start enabled. The catalog filters by platform and architecture.

Try **Media Library** for a Jellyfin server, **AI Subtitles** to transcribe a video on your device, or **Video Export** to save a clip as a GIF with FFmpeg.

[Official plugins](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](docs/plugins/native-sdk.md) · [Plugin CLI](tools/plugin-cli/README.md)

## AI assistants

AI access is off by default. In **Settings → AI access**, enable access and choose Codex, Claude Code, OpenCode or Pi. Pi needs a compatible MCP adapter.

> Turn the videos in my course folder into a playlist in lesson order.

> Read this episode’s subtitles and give me a summary with timestamps.

> Find four news channels in my IPTV list and open them in a 2 × 2 wall.

Connected assistants can access local media and history. Your client may send content to a cloud model. [MCP & Agent Skills](docs/architecture/control-3.md)

## Development

Install the pinned Rust toolchain and the libmpv development files for your platform. Run the following command from the repository root.

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[Build guide](docs/architecture/README.md#build) · [Roadmap](docs/architecture/roadmap.md) · [Contribute](CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## Contributors

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer" alt="Contributors"></a>

[All contributors](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Help translate](CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a href="https://github.com/TuXEKRO"><img src="https://avatars.githubusercontent.com/u/25120872?s=64&amp;v=4" width="24" height="24" align="absmiddle" alt="TuXEKRO"></a> Thank you to [TuXEKRO](https://github.com/TuXEKRO) for our first external pull request, [#9](https://github.com/AreChen/OpenPlayer/pull/9), which added the Spanish translation and language selector.

<a href="https://github.com/takagen99"><img src="https://avatars.githubusercontent.com/u/53655239?s=64&amp;v=4" width="24" height="24" align="absmiddle" alt="takagen99"></a> Thanks to [takagen99](https://github.com/takagen99) for fixing window resizing, dock icons and window position restoration on Linux in PR [#13](https://github.com/AreChen/OpenPlayer/pull/13).

<a name="stars"></a>

## Star history

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="Star history · AreChen/OpenPlayer">
  </picture>
</a>

## License

[GPLv3](LICENSE)
