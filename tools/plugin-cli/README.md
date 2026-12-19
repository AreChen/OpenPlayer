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

Use `build`, `test`, `pair` and `package` only with trusted source projects. Cargo can run build scripts and native tests. A Wasm package is reviewed separately under **Settings → Plugins** before the player executes it.

## Test two local plugins together

With the CLI built, run this from the checkout root.

~~~sh
target/debug/openplayer-plugin pair tools/plugin-cli/examples/time-consumer tools/plugin-cli/examples/time-provider
~~~

The [consumer](examples/time-consumer/src/lib.rs) declares a requirement for `example.time.format` version `^1.0`. Its **Convert** button sends 83,000 milliseconds to the [provider](examples/time-provider/src/lib.rs), which returns `{"time":"01:23"}`. The CLI checks that the output matches the declared example, passes it back to the consumer and validates the resulting view. Both examples use only `nativeView`, with assistant access disabled.

`pair <consumer-project> <provider-project> [button-id]` builds and tests the two projects in a temporary registry. It opens the first consumer view with default text fields and clicks one button. Supply the button ID when the view has more than one. The first view must be ready without any other host command. The CLI checks both revoked approvals, enforces the five-second provider deadline and rejects chained commands. It leaves the player profile and installed plugins untouched.

The consumer needs API 3 with `minimumHostVersion` set to `3.2.0` or later on both the package and the view. Declare `requires` on the consumer and a matching versioned `provides` tool on the provider. Local tools accept a closed JSON object, run in a fresh Wasm instance and return a schema-checked object. The provider gets the input and interface language. The host withholds playback, saved preferences and caller fields, and rejects attempts to save state or run host commands. Handle `Completed`, `Failed` and `Cancelled` in the consumer.

## Test a read-only media source

The [HTTP source](examples/http-source/src/lib.rs) uses the [3.2 source contract](../../docs/plugins/native-sdk.md#read-only-http-json-sources-in-32). The guest declares how to map a server API to a catalog. The host handles HTTP and playback. Run these commands from the checkout root with the native playback dependencies installed.

~~~sh
target/debug/openplayer-plugin test tools/plugin-cli/examples/http-source
cargo test --locked -p openplayer-desktop --lib independent_wasm_source_end_to_end -- --ignored
target/debug/openplayer-plugin package tools/plugin-cli/examples/http-source http-source-out
~~~

The test starts a temporary loopback server and verifies connection, browsing, playback URL resolution and revocation. For manual testing, install the sample from the output directory, enable it and open **Browse server**. Supply an anonymous test server with the following GET routes under its base path.

| Route | Expected result |
| --- | --- |
| `collection?folder=&size=20&start=0` or `collection?q=text&size=20&start=0` | `{"count":1,"videos":[{"id":"movie-7","title":"Sample"}]}` |
| `media/movie-7` | `{"id":"movie-7","title":"Sample"}` |
| `play/movie-7` | Media bytes |
| `poster/movie-7` | Image bytes |

## Windows service example

Use `openplayer-plugin new-service example.service clock` to create a standalone Rust executable. Run `openplayer-plugin package clock clock-out` and `openplayer-plugin check clock-out/example.service.opplugin.json`. The [Service protocol](../../docs/plugins/services.md) describes the request format and trust requirements.
