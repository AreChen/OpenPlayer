---
name: openplayer-plugin-dev
description: Design, validate, test and package a native OpenPlayer Rust SDK 3 plugin or maintain a compatible API 2 plugin.
---

Check OpenPlayer's available tools and installed plugin capabilities first. Reuse a suitable existing provider when possible. Read the [offline SDK guide](references/sdk.md) and its local examples for the schema and CLI workflow.

Use a fresh project directory, bilingual labels and the minimum host permissions. Keep the host's authorization checks in place. Include static plugin documentation and examples for each AI tool. Cross-check the package with the local SDK and test idle and loaded states. Build only trusted projects. Cargo can execute build scripts and tests.

For a 3.1 media workspace, use the SDK's typed `CatalogRequest`, host-issued IDs and a bounded page. Keep connections, credentials, local locators, image downloads and playback resolution in the host. Return `ToolResult::Accepted` with a catalog command when the host still needs to execute it. Test the command against each tool's own grants and validate the final projected output against its declared schema. Include privacy, cancellation, stale IDs, manual field protection and separate progress across accounts in the checks.

Report the result of each check and any missing platform or hardware validation. Show the staged files, permissions, new providers and data sharing to the user. When installation is requested, inspect the local .opplugin with plugin_catalog, then call plugin_install with the same path, id and version. New plugins are enabled by default. Pass `"enable": false` if the user wants the plugin to stay disabled. Check `enabled` in the reply and verify the result through `plugin_list`. Leave the global AI access setting unchanged. Enabled API 3 tools are available whenever the global AI switch is on.
