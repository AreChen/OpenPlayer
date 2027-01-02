# OpenPlayer Rust SDK 3 offline guide

## Queue controls in OpenPlayer 4.2

Opt into the SDK 3.10.0 `queue` feature. Declare API 3, `minimumHostVersion: "4.2.0"` on package and view, `nativeView`, `queueRead` and, for edits, `queueWrite`. Return `ViewCommand::Queue` from a user click only. Never request queue grants for a tool. Parse `QueuePage` from `Completed.text`, use `QueueRequest::List` for visible or upcoming entries, and pass a fresh revision and stable entry IDs to `QueueRequest::Edit`. Refresh stale pages and pending sorts. Test private playback rejection. Keep local paths and stream addresses in the host.

## Native UI in 3.5

Set the plugin and view minimum host versions to `3.5.0` with API 3 and `nativeView` when using these additions. Use `Search` with dedicated submit and optional clear click IDs, `TextArea` for paragraphs, `FormScope` for a stable record ID and `FieldError` for recoverable validation. Use `IconTabs` for two to five sections. Pin at most four actions in `ActionBar`, with one primary and a reason for each unavailable action. `TimeRange` references two input IDs and a submit action. Supply duration and minimum in milliseconds and recheck before export. None of these components grants new access.

In OpenPlayer 4.5.1, use `Widget::Slider { value, min, max, step }` for the shared track, step buttons and editable value, or `Widget::NumberInput` to omit the track. Keep units in localized labels. Accept signed integers aligned to the step from the minimum. Read the committed string from `ViewRequest.fields` on the control's click event. The host previews drags locally and commits changed values on release. No new permission is required.

Keep typing, slider previews and validation local. Only submit a committed edit, let the host handle IME and keyboard focus, and never expose secret fields to a guest. Leave `panelOpacity` unset to follow the global setting (default 70%). Test an empty form, a delayed reply while typing, Unicode credentials in the host, a short window and a cancelled task. The repository includes an offline example in `tools/plugin-cli/examples/ui-gallery`. Build it separately with the plugin CLI.

## Start with a manifest

Use [Smart capture](examples/smart-capture-v3.opplugin.json) as a complete API 3 example. Copy it into a new project as `manifest.json` and place [the matching guide](examples/smart-capture-skill.md) at `skills/smart-capture/SKILL.md` inside that project. Its one command saves the current screenshot using the player's capture settings. The tool example uses an empty input object and a boolean `saved` result. Only report success after checking the real outcome.

- Set `apiVersion` to 3 and `minimumHostVersion` to the full required player version, for example `3.0.0`. Keep package `version` and capability versions independent. Use a stable plugin ID and localized `en` and `zhCn` names and action labels.
- Declare `ai` explicitly. Use `{"supported":false}` for a plugin without assistant access. For AI support, include the relative Skill path, a static Markdown file and typed tools. In OpenPlayer 3.1, new plugins installed through Discover or confirmed local imports start enabled. AI access remains a separate user choice and starts off. Existing API 2 manifests retain their action entry point and have no default AI exposure.
- Map each tool's `action` to a declared action. Check the command's permission in both plugin and tool grants. Define closed input and output objects with `properties` and `additionalProperties: false`. Mark mandatory keys in `required`. Include matching input and output in `examples`. Test rejection of malformed values, unknown properties and unauthorized calls.
- Use `provides` to associate a named, versioned capability with a tool. A consumer may declare `"requires": [{"capability":"example.frame.save","version":"^1.0"}]`. Check the selected provider, both grants and the current media before invoking. Handle revocation, timeouts and cancellation. Keep plugin data isolated. Never switch to a cloud provider on local failure without consent.

## Media workspaces in 3.1

Use API 3, a `3.1.0` minimum for both the package and its `openView` action, and `placement: "workspace"`. Declare `nativeView`, `mediaList`, `storage` and `playbackRead` on the package and each catalog tool. A scan needs `browserSelection`. Playback needs `browserSelection` and `openStream`. Grant `network` for remote browsing, imports, server operations, remote playback and TMDB. Keep credentials, connection setup, imports of backup files and file pickers in the native interface.

For example, create a `CatalogRequest` with `CatalogAction::Read` and a `CatalogQuery` using `section: Section::Browse`, `order: "flat".into()`, `limit: 20` and the remaining defaults. Put it in `ViewCommand::Catalog { request: Box::new(request) }`. Interactive requests receive a `CatalogPage` in `Completed.text`. An assistant request returns `ToolResult::Accepted` with the command and the host maps the result to the declared tool schema. A guest cannot choose its own permission scope. Keep IDs opaque, cap each page and exclude paths, media URLs and credentials from results.

Validate the current official media library against the sibling player SDK. Test a recursive local scan, episode pagination, season zero, protected edits, a revoked root, interrupted matching and separate records for the same title on two servers. External metadata and server tests should use local fixtures before testing authorized live connections.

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
