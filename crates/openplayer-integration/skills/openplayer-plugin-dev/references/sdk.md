# OpenPlayer Rust SDK 3 offline guide

## Start with a manifest

Use [Smart capture](examples/smart-capture-v3.opplugin.json) as a complete API 3 example. Copy it into a new project as `manifest.json` and place [the matching guide](examples/smart-capture-skill.md) at `skills/smart-capture/SKILL.md` inside that project. Its one command saves the current screenshot using the player's capture settings. The tool example uses an empty input object and a boolean `saved` result. Only report success after checking the real outcome.

- Set `apiVersion` to 3 and `minimumHostVersion` to the full required player version, for example `3.0.0`. Keep package `version` and capability versions independent. Use a stable plugin ID and localized `en` and `zhCn` names and action labels.
- Declare `ai` explicitly. Use `{"supported":false}` for a plugin without assistant access. For AI support, include the relative Skill path, a static Markdown file and typed tools. End users must enable the plugin and authorize AI separately. Existing API 2 manifests retain their action entry point and have no default AI exposure.
- Map each tool's `action` to a declared action. Check the command's permission in both plugin and tool grants. Define closed input and output objects with `properties` and `additionalProperties: false`. Mark mandatory keys in `required`. Include matching input and output in `examples`. Test rejection of malformed values, unknown properties and unauthorized calls.
- Use `provides` to associate a named, versioned capability with a tool. A consumer may declare `"requires": [{"capability":"example.frame.save","version":"^1.0"}]`. Check the selected provider, both grants and the current media before invoking. Handle revocation, timeouts and cancellation. Keep plugin data isolated. Never switch to a cloud provider on local failure without consent.

## Optional Rust guest

For a Wasm action selector, compare [the API 2 manifest](examples/smart-capture.opplugin.json) with [its Rust guest](examples/smart_capture.rs). The guest receives an action index and playback context. It returns the declared action to run or `None` to skip. Keep indices aligned when changing action order. The host validates and dispatches the command. Manifest-only commands need no guest.

## Local CLI workflow

Run in a trusted OpenPlayer checkout with Rust and the Wasm target available. An offline build also needs the pinned dependencies cached locally. These commands create a fresh sample project. On Windows append `.exe` to the CLI path.

~~~sh
cargo build --locked -p openplayer-plugin
target/debug/openplayer-plugin new example.stream example-stream --ai
target/debug/openplayer-plugin build example-stream
target/debug/openplayer-plugin check example-stream/target/openplayer/example.stream.opplugin.json
target/debug/openplayer-plugin test example-stream
target/debug/openplayer-plugin package example-stream example-stream-release
target/debug/openplayer-plugin check example-stream-release/example.stream.opplugin
~~~

Omit `--ai` for a project without assistant tools. Inspect the generated manifest and adapt it to the intended API version. Use `check` on a single package before testing trusted source. Test idle and loaded snapshots and review the staged release files and SHA-256 values. Verify each declared Skill path and permission against its package. Check platform availability on the target host and ask before installing. Do not enable AI automatically.
