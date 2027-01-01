<p align="center">
  <a href="https://player.playones.com/"><picture><source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/readme/openplayer-cinema.webp"><img src="docs/assets/readme/openplayer-cinema.gif" alt="OpenPlayer home — City of Glass at dusk" width="100%"></picture></a>
</p>

<p align="center">
  <strong>OpenPlayer is a high-performance, AI-native open-source media player for Windows, Mac and Linux. It’s built for safer playback and easy customization through plugins.</strong>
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
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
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

## Why we’re building OpenPlayer

We started OpenPlayer to learn how media players work. Along the way, we decided to build the one we’d want to use every day.

**Nobody likes waiting.** If you skip back five seconds to catch a line, you want to hear it right away. That’s why we keep working on faster starts, smoother playback and quicker jumps.

**A little extra protection.** Even a tiny preview means opening a video. Since 4.0, local playback and previews run in separate processes with limited permissions by default. That helps protect your other files if something goes wrong. It can’t guarantee that a video is safe.

**Your player should fit you.** Keep it simple, add a plugin or ask an AI assistant to help you build one. We’re still learning. [Tell us what’s missing](https://github.com/AreChen/OpenPlayer/issues) or [help us build it](CONTRIBUTING.md).

## Inside OpenPlayer

[![OpenPlayer playing Light Years with the playlist open](docs/assets/readme/openplayer-film.webp)](docs/assets/readme/openplayer-film.mp4)

[▶ Watch the OpenPlayer short film · 38 seconds](docs/assets/readme/openplayer-film.mp4)

<details>
<summary>Browse folders with video previews</summary>

![Browse folders with video previews](docs/assets/readme/media-browser.webp)

</details>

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

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="Contributors"></a>

[All contributors](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Help translate](CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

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
