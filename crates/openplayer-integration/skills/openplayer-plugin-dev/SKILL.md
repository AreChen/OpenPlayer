---
name: openplayer-plugin-dev
description: Design, validate, test and package a native OpenPlayer Rust SDK 3 plugin or maintain a compatible API 2 plugin.
---

Check OpenPlayer's available tools and installed plugin capabilities first. Reuse a suitable existing provider when possible. Read the [offline SDK guide](references/sdk.md) and its local examples for the schema and CLI workflow.

Use a fresh project directory, bilingual labels and the minimum host permissions. Keep the host's authorization checks in place. Include static plugin documentation and examples for each AI tool. Cross-check the package with the local SDK and test idle and loaded states. Build only trusted projects. Cargo can execute build scripts and tests.

Report the result of each check and any missing platform or hardware validation. Show the staged files, permissions, new providers and data sharing to the user. When installation is requested, inspect the local .opplugin with plugin_catalog, then call plugin_install with the same path, id and version. Only enable when requested. Verify the result through plugin_list. Enabled API 3 tools are available whenever the global AI switch is on.
