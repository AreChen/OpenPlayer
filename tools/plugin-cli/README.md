# OpenPlayer plugin CLI

Run from the OpenPlayer checkout with Rust and the `wasm32-unknown-unknown` target installed. The executable uses the same manifest parser and Wasmi limits as the desktop. It does not need GPUI or libmpv.

~~~sh
rustup target add wasm32-unknown-unknown
cargo build --locked -p openplayer-plugin
target/debug/openplayer-plugin new example.stream example-stream
target/debug/openplayer-plugin build example-stream
target/debug/openplayer-plugin check example-stream/target/openplayer/example.stream.opplugin.json
target/debug/openplayer-plugin test example-stream
target/debug/openplayer-plugin package example-stream example-stream-release
~~~

On Windows the binary is `target/debug/openplayer-plugin.exe`. Use a fresh directory for each new project and release. The generated Cargo manifest points to the SDK in the checkout. Replace the absolute path with a relative path or a pinned git dependency before sharing the project.

- `new` generates an API 3 Rust workspace and a bilingual stream action with `ai.supported` set to false. Run `new example.stream example-stream --ai` for an example guide and a tool declaration.
- `build` reads `manifest.json` and builds the optional Rust guest as a release cdylib. For a manifest-only package omit the runtime property. Output goes to `target/openplayer` inside the project.
- Use `check` on a single package to validate the manifest, permissions, size limits, WebAssembly imports and entry point without running a project build.
- `test` runs guest unit tests and invokes the action selector with idle and loaded snapshots. The host validates each selected command without dispatching it. A guest can skip a snapshot.
- `package` runs the same tests and stages the manifest, optional guest and declared Markdown guide, a checked `.opplugin` ZIP and matching SHA-256 files. For local installation, open the ZIP in the player. For a release, use a tag matching the manifest version. Upload the guide as `<manifest-stem>.SKILL.md` alongside the manifest and guest. [Install and update](../../docs/plugins/native-sdk.md)

Only build, test or package trusted source projects. Cargo can run build scripts and native tests. A Wasm package is reviewed separately under **Settings → Plugins** before the player executes it.

## Windows service example

Use `openplayer-plugin new-service example.service clock` to create a standalone Rust executable. Run `openplayer-plugin package clock clock-out` and `openplayer-plugin check clock-out/example.service.opplugin.json`. The [Service protocol](../../docs/plugins/services.md) describes the request format and trust requirements.
