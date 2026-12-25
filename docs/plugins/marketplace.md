# Marketplace and cache guide

## Browse and inspect

Open Settings → Plugins → Plugin Marketplace, or run the desktop executable with `--market`. An installed Windows build can register `openplayer://market/plugin/org.example.demo`. The link opens a detail view. Installation still requires an action.

Installed shows local packages even when the directory is offline. Filter by category or search, then open a card for its installed version, permissions and management actions. A matching directory entry supplies preview images. Wide detail views show a single preview beside the plugin information. With multiple previews, click an adjacent image or a thumbnail to switch. Narrow windows keep the thumbnails below the main image. Click the main image to enlarge it, use the left and right arrow keys to switch, and press Escape to return. Trying a theme temporarily changes the player until you end the trial, leave the detail view or close the marketplace.

Check the repository, author, platform, declared permissions, runtime and AI guide. Third-party code, including native services, can affect local data. Review and scanning cannot guarantee safety. Only install packages from publishers you trust. A custom repository is a separate subscription. It does not receive marketplace review by being added.

The testing and stable directories have separate public keys, replay protection and expiration. A failed signed download never triggers a downgrade to legacy discovery. Official builds pin the public keys of [OpenPlayer Market](https://github.com/AreChen/openplayer-market). A custom build can explicitly disable the signed channel with an empty OPENPLAYER_MARKET_STABLE_KEYS at compile time and use the older official v5 release index. Catalog v6 includes the display category, availability, localized summaries, up to six preview hashes and a digest for the full listing. The desktop retrieves images on demand and checks the selected release again before installing.

## Developer workflow

Build only projects you trust. Use the CLI from this workspace with `cargo run --locked -p openplayer-plugin --` followed by the arguments below, or invoke an installed binary.

```sh
openplayer-plugin doctor
openplayer-plugin new org.example.demo demo --ai
openplayer-plugin test demo
openplayer-plugin package demo dist
```

Before packaging, set the real repository and asset names, stable version, API 3, English description, translations, platform list, permissions and AI declaration. Provide the Skill when AI is enabled. Use a fresh output directory. The default SDK dependency resolves the matching OpenPlayer release tag. When working before that tag exists, point `OPENPLAYER_SDK_PATH` at an absolute checkout of `crates/openplayer-plugin-sdk`.

Run `openplayer-plugin verify <file.opplugin>` to inspect a local archive. Keep the matching release manifest, module and Skill beside it. Run `openplayer-plugin submit <file.opplugin> <SPDX-license> <40-hex-commit> <YYYY-MM-DD>` to create the review JSON. Use the UTC date of first publication. The command writes a file locally and never submits a PR. Put the descriptor under `entries/<id>.json` in the market repository. Include all service platform variants in the review record. Upload preview assets to the corresponding GitHub release with their lowercase SHA-256 as filename. List their hashes in display order in `previews`. Each must be static PNG or WebP up to 512 KiB and 1920 × 1200. Keep source, release artifacts and original artwork licensing available for review.

## Temporary plugin storage

Host 3.8 introduced `ViewCommand::Cache`. Declare `nativeView` and `storage` and require host 3.8 for a view that sends it. Use a click event with no other command. Private playback does not grant this operation. The host derives the namespace from the plugin ID. Keys are opaque UTF-8 strings of 1–128 bytes without control characters. Values are UTF-8 up to 16 KiB.

```json
{"type":"cache","request":{"type":"put","key":"recent-query","value":"studio"}}
```

Requests include `get`, `put`, `remove`, `clear` and `usage`. The completion text carries a JSON string or null for a read, true for changes and a byte count for usage. Handle eviction and busy locks. Each plugin has a 16 MiB budget. The shared market cache has 64 MiB. Each retains at most 1,024 items, with expiration after 30 days of inactivity. Use ordinary storage for preferences. Keep credentials and durable user data out of the cache.

## Assistant calls

Use `plugin_catalog` with `open=true` and optional `id` to navigate the selected channel. Omit testing, source and path when opening a window. Signed summaries use zero-based pages. Request an exact ID to inspect full permissions and check `requiresRiskAcceptance`. Preserve the same channel, path or source when installing. Local and third-party packages require user approval, `acceptRisk=true` and a matching version. Testing is explicit through `testing=true` for inspection and installation. Opening a link never grants consent.
