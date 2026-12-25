---
name: openplayer-plugin-dev
description: Design, validate, test and package a native OpenPlayer Rust SDK 3 plugin or maintain a compatible API 2 plugin.
---

For live testing, check `player_instances` and use `player_launch` when needed. Pass the returned `instanceId` to each tool. Refresh `tools/list` or use `plugin_list` and `plugin_call` with a cached catalog. Use `player_close` only for an authorized shutdown of the chosen instance. Leave the player closed for offline SDK work. Check OpenPlayer's available tools and installed plugin capabilities before implementing a new feature. Reuse a suitable existing provider when possible. Read the [offline SDK guide](references/sdk.md) and its local examples for the schema and CLI workflow.

Use a fresh project directory, bilingual labels and the minimum host permissions. Keep the host's authorization checks in place. Include static plugin documentation and examples for each AI tool. Cross-check the package with the local SDK and test idle and loaded states. Build only trusted projects. Cargo can execute build scripts and tests.

For a 3.1 media workspace, use the SDK's typed `CatalogRequest`, host-issued IDs and a bounded page. Keep connections, credentials, local locators, image downloads and playback resolution in the host. Return `ToolResult::Accepted` with a catalog command when the host still needs to execute it. Test the command against each tool's own grants and validate the final projected output against its declared schema. Include privacy, cancellation, stale IDs, manual field protection and separate progress across accounts in the checks.

For form and media UI, follow the native 3.5 component guide in [the offline SDK reference](references/sdk.md). Use host-rendered controls and include keyboard, small-window and delayed-response checks.

For marketplace submissions use openplayer-plugin doctor and verify, then submit with the license, pinned source commit and first UTC listing date. This only creates a review descriptor. Never submit a PR or upload files without permission.

Report the result of each check and any missing platform or hardware validation. Show the staged files, permissions, new providers and data sharing to the user. When installation is requested, inspect the local .opplugin with plugin_catalog, explain the risk, then call plugin_install with the same path, id and version. If requiresRiskAcceptance is true, send acceptRisk=true only after the user approves the inspected package. New plugins are enabled by default. Pass `"enable": false` if the user wants the plugin to stay disabled. Check `enabled` in the reply and verify the result through `plugin_list`. Leave the global AI access setting unchanged. Enabled API 3 tools are available whenever the global AI switch is on.

For a 3.7 theme, use MCP theme_list and theme_design to build a passive, installable .opplugin. Export a fresh file and reimport it to verify colors and slots. Check asset licenses. A theme declares API 3, runtime theme, minimumHostVersion 3.7.0, ai.supported false and empty permissions and actions. Include plugin.optheme alongside plugin.opplugin.json. The payload is a ZIP containing theme.json (schemaVersion 1), icons/ and logos/ assets. Prefer a stable plugin:<id>:toolbar or plugin:<id>:icon key. Keep SVG self-contained, within 512 KiB for icons and 2 MiB for logos. For executable plugins use Widget::ColorPicker { rgb } for a native picker.
