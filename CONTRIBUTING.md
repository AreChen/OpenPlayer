# Contributing to OpenPlayer

Translations, small fixes and reproducible bug reports are welcome. For UI changes, include the operating system, interface language and window size you tested. Remove personal paths, server addresses and credentials from logs and screenshots.

## Translating the desktop

1. Find the relevant label in [en-US.json](apps/desktop/native/src/player/locale/en-US.json). Edit the same key in [your language](apps/desktop/native/src/player/locale/). For a new UI string, add the key in every supported locale. The [registry](apps/desktop/native/src/player/locale.rs) also drives the language picker and MCP validation.
2. Translate the meaning in context. Keep placeholders such as `{count}` and `{version}`, product names, keyboard shortcuts and file extensions intact. You can move placeholders to fit the grammar. Keep the language choices in their native spelling so users can find their way back.
3. Run `python3 apps/desktop/scripts/verify-locales.py` from the repository root. On Windows, use `python` if needed. The check detects duplicate keys, missing or extra entries, blank text and altered placeholders. It also checks [Windows Setup translations](apps/desktop/scripts/openplayer-locales.nsh) against the English installer strings. Keep [Explorer preview labels](tools/windows-plugin-preview/src/manifest.rs) aligned with the SDK locale keys.
4. In Settings → Appearance, switch to the language and back. Check narrow windows, the plugin center, search and a field with unsaved text. Mention any layout issues or platform checks you could not run in the pull request.

## Translating the README

Keep the [English](README.md) and [Simplified Chinese](README.zh-CN.md) editions at the repository root. Other translations use the player locale name in [docs/readme](docs/readme/). Highlight the current language and link the other badges to their translations. Link downloads to the [latest release](https://github.com/AreChen/OpenPlayer/releases/latest) so new releases require no README edits. Run `python3 apps/desktop/scripts/verify-readmes.py` to check the language switcher, local links and download targets.

## Translating plugins

The [SDK localization guide](docs/plugins/native-sdk.md) covers locale keys, fallback order and view refresh. Translations for [official plugins](https://github.com/AreChen/openplayer-plugins/tree/main/native) live in that repository. Keep plugin IDs, action IDs, option indices and user content unchanged.

## Submitting changes

Follow the [build instructions](docs/architecture/README.md) and [regression checks](docs/architecture/regression-checks.md) for your changes. Submit a focused pull request against `main` with the change, your test results and any remaining limitations.

OpenPlayer is distributed under [GPL-3.0-only](LICENSE) starting with 3.6.0. Submit contributions under those terms and retain all applicable third-party notices. The [original MIT notice](NOTICE) remains with the earlier code. We preserve contributor attribution in Git. The [contributor list](https://github.com/AreChen/OpenPlayer/graphs/contributors) comes from the repository history. Release notes highlight community contributions.
