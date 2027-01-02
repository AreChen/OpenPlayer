# Rust plugin SDK 3

[SDK 3.12 shared media menus](media-menu-3.12.md) let a Wasm action receive the paths of one or more selected files from the browser or playlist after user approval.

[Marketplace submission, preview images and the host-managed cache](marketplace.md) · [SDK 3.11 proposal](sdk-3.11-plan.md)

OpenPlayer 4.5.0 uses [Rust SDK 3.12.0](../../crates/openplayer-plugin-sdk/Cargo.toml) and accepts API 2 and API 3. Keep the lowest host version that provides the capabilities a package actually uses. No plugin rebuild is needed to opt into [Windows media isolation](../architecture/windows-isolation.md). The existing native video ABI remains available in the effects process.

For native GPU interpolation, see the [video provider contract](video-providers.md#interpolation-providers-in-33). Select `API_VERSION_3` explicitly for API 3 packages. `API_VERSION` is 2, and API 2 packages have no AI tool access. When updating Rust source that constructs a manifest or view response with a struct literal, supply the new fields or append `..Default::default()`.

## Numeric controls

In OpenPlayer 4.5.1, a native view's `Widget::Slider` shares the numeric control used for wheel sensitivity and skip distances. Existing plugins get the new interface when the host updates. The message format, minimum host requirements and permissions stay the same. Use `Widget::NumberInput` for the same editor without a track.

```rust
use openplayer_plugin_sdk::{Component, Control, Widget};

let gain = Component::Control(Control {
    id: "gain".into(),
    label: "Gain (dB)".into(),
    tooltip: "Adjust the level in steps of 2 dB".into(),
    widget: Widget::Slider { value: 0, min: -12, max: 12, step: 2 },
});
```

Use a localized label for units. Values must be integers on the grid `min + n × step` within the declared bounds. The host previews the value while dragging, then sends one `ViewEvent::Click` on release if it changed. Read `ViewRequest.fields["gain"]` as a signed decimal string and validate it before applying it. Arrow keys and the −/+ buttons use the declared step. Click the value to type, press Enter to apply or Escape to cancel. The player’s 100% snap point only applies to its sensitivity setting.

Try the [offline UI Gallery](../../tools/plugin-cli/examples/ui-gallery/src/lib.rs) to see both controls.

## Licensing

The SDK crate in OpenPlayer 3.6.0 uses [GPL-3.0-only](../../LICENSE), as does the host. The [original MIT notice](../../NOTICE) remains with earlier contributions. When distributing a plugin that incorporates SDK code, check the terms for the combined work, including source availability and third-party licenses. An entry in the plugin catalog does not grant a license to redistribute external models, drivers or vendor libraries.

## Platform compatibility

Since OpenPlayer 3.6, API 2 and API 3 manifests accept an optional `platforms` array. The table lists recognized manifest values. OpenPlayer 4.5.0 distributes desktop builds for `windows-x64`, `macos-arm64` and `linux-x64`. Use each target at most once, with the exact spelling shown below.

| OS | x64 | ARM64 |
| --- | --- | --- |
| Windows | `windows-x64` | `windows-arm64` |
| macOS | `macos-x64` | `macos-arm64` |
| Linux | `linux-x64` | `linux-arm64` |

Omit `platforms` to support every target allowed by the runtime. The SDK omits an empty list when serializing. `manifest.supports_platform("linux-x64")` checks both the declared targets and runtime limits. Native DLLs and legacy services require Windows x64. Services can opt into explicit Linux and macOS targets with matching [service modules](services.md). Hosts before 3.6 reject the new key. Set `minimumHostVersion` to at least `3.6.0` for API 3 packages that declare it.

## Localized manifest text

OpenPlayer 3.6 accepts one or more translations per [`LocalizedText`](../../crates/openplayer-plugin-sdk/src/manifest.rs) in API 2 and API 3 packages. Each name, description, action label, setting label, video tooltip and tool description can supply a different set of translations. For example, a plugin can declare `"name": {"ja":"字幕"}` and an action can declare `"label": {"en":"Open","zhCn":"打开","zhHant":"開啟","ja":"開く"}`.

| JSON key | Player locale |
| --- | --- |
| `en` | `en-US` |
| `zhCn` | `zh-CN` |
| `zhHant` | `zh-Hant` |
| `ja` | `ja-JP` |
| `ko` | `ko-KR` |
| `es` | `es-ES` |
| `ptBr` | `pt-BR` |
| `fr` | `fr-FR` |
| `de` | `de-DE` |

`text.for_locale("zh-Hant")` first looks for `zhHant`, then `zhCn`. Simplified Chinese uses the reverse order. Other locales look for their exact key. If a match is unavailable, the first translation in table order wins, regardless of JSON key order. `text.translations()` iterates only supplied values in that same order. `VideoSetting::control_for_locale` resolves labels and tooltips independently. For a select or segmented control, supply one `localizedOptions` entry per base option in the same order. Each entry is a `LocalizedText`. Option names must remain distinct in every language. Without this array, both Chinese scripts use `zhOptions` when supplied.

Omit unavailable translations. The manifest validator rejects unknown keys, empty objects, blank strings and control characters. Each translation can use up to 256 UTF-8 bytes, or 768 for the plugin description and 512 for native video labels and tooltips.

`LocalizedText::new(en, zh_cn)` keeps the original two-key JSON shape. `get(false)` and `get(true)` select English and Simplified Chinese respectively with the same fallback rules. When constructing a value in Rust, use `LocalizedText { fr: "Ouvrir".into(), ..Default::default() }` to omit the other keys. Hosts before 3.6 require both `en` and `zhCn` and reject extra keys. For an API 3 package that uses the extended format, set `minimumHostVersion` to at least `3.6.0`.

### Responding to language changes in Wasm views

To receive the current UI language in a [view request](../../crates/openplayer-plugin-sdk/src/view.rs), set `localized` on each participating `openView` action. Its view requires a minimum host of 3.6.0 and the existing `nativeView` permission.

~~~json
{
  "type": "openView",
  "view": { "minimumHostVersion": "3.6.0", "localized": true }
}
~~~

Use `label.for_locale(request.language())` for manifest text. A guest with its own translation table can use `request.language_index()` as the zero-based index in the table above. When the UI language changes, handle `ViewEvent::LanguageChanged` by returning the current view with translated text. Keep field IDs and user input stable. Treat this as a read-only refresh and avoid starting commands or saving preferences. The host can combine several changes while the view is busy.

Views that omit `localized` continue to receive the original `chinese` flag without a `locale` field or language change events. The flag is true for both Chinese scripts. Without a locale, `request.language()` returns `zh-CN` or `en-US` according to that flag.

## API 3 manifests and tools

Start with the [capture example](../../crates/openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json) and its [bundled guide](../../crates/openplayer-plugin-sdk/examples/skills/smart-capture/SKILL.md). For a new Wasm project run `openplayer-plugin new example.stream example-stream --ai`. Omit `--ai` to create a plugin with AI support disabled.

Every API 3 manifest declares `"apiVersion": 3`, a stable `minimumHostVersion` such as `"3.0.0"` and an explicit boolean in `ai.supported`. The loader compares the largest of the package and action minimums using semantic version precedence. The following declaration keeps a local capability available without exposing a plugin guide to an assistant.

~~~json
{
  "ai": { "supported": false },
  "requires": [{ "capability": "example.frame.save", "version": "^1.0" }]
}
~~~

For `"supported": true`, supply a relative `ai.skill` such as `SKILL.md` or `skills/example/SKILL.md` and at least one tool. The guide must be a single nonempty UTF-8 Markdown file up to 64 KiB. Use forward slashes and portable directory names. Links through the filesystem, parent components, script attachments and undeclared ZIP entries are rejected. Installation, activation and permission to share content with an assistant are separate decisions. A guide never authorizes access. The host must withdraw tools and guides on disable, revocation or uninstall.

The [tool contract](../../crates/openplayer-plugin-sdk/src/tools.rs) supports up to 32 entries each in `tools`, `provides` and `requires`. Use lowercase IDs with dot-separated segments starting with a letter. Digits and hyphens are allowed after the initial letter. A tool has a unique `id`, a declared `action` ID, localized `description`, `permissions`, `inputSchema`, `outputSchema` and 1–8 examples with `input` and `output`. Include the action permission and any other permissions needed by that tool. Every permission must appear in the package manifest.

Both schemas are closed JSON objects. Supply `type: "object"`, `properties` and `additionalProperties: false`. List mandatory fields in `required`. Field types include `boolean`, `number`, `integer`, `string` (optional `enum` and `maxLength`), `array` (required `items`, optional `maxItems`) and nested closed objects. The [validator](../../crates/openplayer-plugin-sdk/src/tool_schema.rs) limits depth to eight levels below the root, properties to 64 per object, strings to 65,536 characters, arrays to 512 items and each encoded input or output to 256 KiB. It rejects unknown keywords and references.

Each provider declares a `capability`, interface `version` and local `tool`. A consumer declares the same capability and a Cargo-style version requirement. Pass a `CapabilityRequest` with the capability, input and optional one-time provider ID. The host supplies the chosen provider and both active package approvals to `PluginRegistry::resolve_capability`. This checks the requirement and input before creating a `ToolRequest`. A changed provider, stale approval or mismatched version stops resolution. The caller must check grants, media scope, cancellation and deadlines before dispatch and delivery. Never substitute a remote provider after a local failure.

`resolve_tool` checks the action selector and rejects redirects. It resolves an action without executing it. For a Wasm view, `dispatch_tool_view` accepts an approved `ViewEvent::Tool { request }` targeting that action. Only the tool's permissions apply. Return `ViewResponse.result` with a `ToolResult` tagged by `status`. Use `accepted` for a pending host command, `succeeded` with schema-validated `output`, `cancelled`, or `failed` with a short `message`. A successful tool response can save state with `storage`. The ordinary view dispatch path rejects tool events.

## Native pages and media

The [page model](../../crates/openplayer-plugin-sdk/src/pages.rs) supports a virtual list, a grid with 1–16 requested columns or a responsive poster grid. The host reduces the number of columns in narrow sidebars. Return a single `Component::Page { page }` with `nativeView`. Supply the page ID, title, layout, zero-based offset, total count and up to 256 visible items. Each item has a unique click ID across the view, title and optional detail, image handle and child page ID. An item sends its child page ID in `ViewEvent::Click` if provided, otherwise its own ID. Use ordinary buttons for back, previous and next, and return the requested window. A `PageRequest` specifies the exact window to validate.

### Playback queues in OpenPlayer 4.2

Enable the `queue` Cargo feature in SDK 3.10.0. Use API 3 and set `minimumHostVersion` to `4.2.0` on the package and on each participating Wasm view. Request `nativeView` and `queueRead`, adding `queueWrite` for changes. After the user approves and enables the plugin, return a [queue command](../../crates/openplayer-plugin-sdk/src/queue.rs) only from a button click. These permissions cannot be granted to plugin tools. Private playback blocks both reads and edits.

~~~json
{"type":"queue","request":{"type":"list","offset":0,"upcoming":true}}
~~~

`Completed.text` holds a JSON `QueuePage` with up to 100 entries. Omit `upcoming` to read the visible playlist. Each entry has an ID, its zero-based **visible** index and a local filename or a generic stream label. The host keeps paths and stream addresses private. IDs belong to this player instance and survive reordering. Refresh on a changed `queueRevision` before combining pages or retrying an edit.

~~~json
{"type":"queue","request":{"type":"edit","queueRevision":42,"change":{"action":"mode","shuffle":true,"end":"all"}}}
~~~

| Change | Behavior |
| --- | --- |
| `mode` | Set both `shuffle` and `end`. Use `through` to finish the queue, `off` to stop after the current item, `one` to repeat it, or `all` to repeat the queue. |
| `select`, `playNext`, `move`, `remove` | Supply an entry `id`. For `move`, include the destination index `to`. The current item cannot be removed. |
| `sort` | Supply a `QueueSort` key in `by` and optionally `descending`. Sorting changes the visible order once. If `sortPending` is true, offer a refresh button. `recent` and `unplayed` also require `playbackRead`. |
| `append` | Supply 1–256 local library `ids` with `mediaList`, `browserSelection` and `storage`. The host resolves these IDs. |
| `save`, `restore` | With `storage`, keep a single snapshot of 1–256 local files for this view session. Restore rechecks the files and starts playback. Closing the view discards the snapshot. |

The host uses the same queue on Windows, macOS and Linux. [SDK tests](../../crates/openplayer-plugin-sdk/tests/queue.rs) cover grants, version gates and request formats. The Windows `test-control.py --queue` smoke test exercises the shared host operations via MCP. Validate a real Wasm view separately on each target.

### Native forms and actions in SDK 3.5

Declare API 3, `nativeView`, `minimumHostVersion: "3.5.0"` on both the plugin and its `openView` view. Existing views keep their schema. The new components grant no media, network, credential, storage or export access. The host validates the response and checks each resulting command against the existing permissions.

| Component | Behavior |
| --- | --- |
| `FormScope { id }` | Change the opaque ID when switching records. Keep it stable across refreshes so a slow response cannot replace a newer edit. Do not use a credential or full path. |
| `Search { id, label, value, submit, clear }` | Enter or the search button sends a single `Click` with the submit ID. The optional clear ID is a separate action. Do not redeclare either as a button. Typing stays in the host. |
| `TextArea { id, label, value }` | Use for plain multiline text such as descriptions. Keep addresses single-line. Credentials still belong in a host-managed secret field. |
| `FieldError { field, message }` | Attach a localized message to a field. A click can return only errors referencing submitted fields, without a command or save. Never echo credentials or signed URLs. |
| `IconTabs { items, active }` | Two to five tabs with unique click IDs, localized labels and approved theme icons. The active index is zero-based. |
| `TimeRange { start, end, submit, duration_ms, minimum_ms }` | Reference two existing input IDs and a button or footer action. In JSON use `durationMs` and `minimumMs`. Validation is local. Check the range again when executing an export. |
| `ActionBar { items }` | One to four actions and at most one primary. Use `disabledReason` for unavailable actions. Keep the primary and cancel controls reachable in short windows. |

**Confirmation buttons (OpenPlayer 4.0+).** Enable the SDK Cargo feature `confirm-button` and declare API 3, `nativeView` and `minimumHostVersion: "4.0.0"` on the view. This feature adds a `Component` variant only when enabled. Existing plugin builds can keep their exhaustive matches.

```rust
response.confirm_button("forget", "Remove item", "Remove this item from your list?");
```

Use a unique action ID and localized plain text. The label is limited to 48 characters and the explanation to 512 UTF-8 bytes. The host displays the plugin ID and supplies the buttons. Cancel is focused initially. Cancel, Escape and dismissal send no event. Only explicit confirmation sends the usual `ViewEvent::Click` for that ID, subject to the existing command and permission checks. This control cannot grant host permissions, run a command directly or open a prompt during rendering.

The host handles focus, IME and editing. Tab and Shift+Tab move between fields. Escape leaves a field before dismissing its panel. A number can be typed or stepped. Color accepts `#RRGGBB`. Dragging previews locally and commits on release. Avoid network calls from the render path and per-frame guest polling. Use a known percentage only for measured progress. Buttons in a busy view must not retain active feedback.

The [offline UI Gallery](../../tools/plugin-cli/examples/ui-gallery/src/lib.rs) 3.5.1 runs on hosts from 3.5.0. It uses only `nativeView`. The bilingual sample exercises 18 of the 19 component variants, all 11 widgets and the four page layouts (list, grid, posters and landscape). The remaining component, `SessionRow`, needs a real video session. Test it with Multi-stream Wall using the [Windows probes](../architecture/regression-checks.md#native-plugin-cards-on-windows). Run the following from the repository root with the Wasm target installed.

```sh
cargo test --locked --manifest-path tools/plugin-cli/examples/ui-gallery/Cargo.toml
cargo run --locked -p openplayer-plugin -- package tools/plugin-cli/examples/ui-gallery target/gallery
```

Install the resulting `example.ui.gallery.opplugin` in a development profile. Open **UI Gallery** from the player menu. Click a cover for details, then double-click it to simulate playback. The demo leaves the real player alone. Change the layout and density, resize the window and test scrolling over a row. Submit an empty description, type during a refresh, enter an out-of-range number, filter the profile list and reverse the range endpoints. Verify both languages and reduced motion. This fixture is excluded from the player installer and plugin catalog.

### Panel background opacity in 3.1

In-player plugin panels share **Settings → Appearance → Playback and plugin panel opacity** with the playlist, history and playback menus. Without a user or theme override, these panels follow the playback bar opacity (70% by default). All official plugins must omit the top-level manifest field `panelOpacity` so users can adjust them together.

Third-party plugins should inherit the setting unless a panel needs a fixed background for readability. For a fixed 75% background, add `"panelOpacity": 0.75` at the manifest root and set `minimumHostVersion` to `"3.1.0"` or later. The [manifest validator](../../crates/openplayer-plugin-sdk/src/manifest.rs) accepts numbers from `0` (transparent) through `1` (opaque), inclusive. The override requires no additional permission.

Only the panel background changes. Text, buttons and posters retain their own opacity. Detached windows use their own window styling, and the collapsed sidebar arrow follows the title bar. The Media Library sidebar and playback flow have been tested on Windows with D3D11.

### Workspace and posters in 3.1

Declare `nativeView` and set `minimumHostVersion` to `"3.1.0"` in the API 3 manifest and in the `openView` action's `view`. Set `view.placement` to `"workspace"` (`Placement::Workspace`). The [host](../../apps/desktop/native/src/player/player_view/plugins/views.rs) opens the workspace expanded when no media is loaded or the browser launches it. Otherwise it opens in the sidebar. Use **Fill player window** or **Dock to sidebar** to switch without reopening the view. Esc docks an expanded workspace. A successful `PlayMedia` request collapses it into the sidebar.

Return `PageLayout::Posters { density }` with an explicit `PosterDensity` value, for example `{"type":"posters","density":"standard"}`. Choose `comfortable`, `standard` or `compact` for progressively smaller posters. The [renderer](../../apps/desktop/native/src/player/player_view/plugins/views/panel.rs) calculates the column count from the available width. In an expanded workspace at least 1024 logical pixels wide, `Component::Tabs` appears on the left. Elsewhere the tabs form a row above the content.

Use `Component::Choices` to present up to twelve `ActionChoice` items. Include a localized title, description, click ID and theme icon per choice. The host arranges one to three columns. The [validator](../../crates/openplayer-plugin-sdk/src/view.rs) defines the supported icon names.

`Component::Spotlight` presents a featured item. `Component::Shelf` presents up to 24 cards. Use a nonblank `PageItem.title`, progress between 0 and 100 and an optional badge of at most 40 UTF-8 bytes. Use an opaque image handle from the host. Omit it for a placeholder with a title initial. With separate `page` and `play` destinations, clicking a cover opens details and double-clicking it or using the play button requests playback.

Vertical scrolling over a shelf moves the containing page. Use horizontal scrolling, Shift with the mouse wheel on Windows, or the row arrows to move one shelf. A nested vertical list passes scrolling back to the page at either end.

Keep `Shelf.id` stable for the same logical row even when rows change order. Keep `FormScope.id` across refreshes and change it on navigation to a different record so the new view starts with fresh scroll and form state. Change `NativePage.page` for a different result set, such as a new search, sort order or season. Keep it for density or layout changes. Use opaque IDs without paths, credentials or raw queries.

For an API 3 catalog use [CatalogRequest](../../crates/openplayer-plugin-sdk/src/catalog.rs) and handle the resulting JSON `CatalogPage` in `ViewEvent::Completed`. Return `Read` on open. The host requires a click or an authorized tool request for mutations. `PlayGroup` plays an indexed series, a season or a collection in order or shuffled. `Inspect` requests technical metadata on demand. Reserve the input ID `catalog-secret` for a masked host credential field. Never place a credential in a regular field, view state or tool input.

### Media source declarations

An API 3 Wasm package can declare up to 32 [media sources](../../crates/openplayer-plugin-sdk/src/sources.rs). Require a 3.1.0 host, an `openView` action and the `network`, `mediaList`, `nativeView`, `storage` and `playbackRead` permissions. An example manifest fragment follows.

~~~json
{
  "mediaSources": [
    { "id": "team-videos", "name": { "en": "Team videos", "zhCn": "团队视频" }, "protocol": "webdav" }
  ]
}
~~~

Each ID is unique within the package. Put the declaration ID in `CatalogAction::Connect.protocol`. Built-in transports are `jellyfin`, `openlist`, `openlist-media` (experimental) and `webdav`. SDK 3.2 also accepts `plugin` for a custom read-only server. `local` is reserved. The four transport names can be IDs only for their matching protocol. Store the login in the host credential service and keep endpoints and secrets out of declarations.

For browser integration add `browserSelection`. A connection owner can grant read-only navigation to another authorized plugin using `Configure` with the account connection ID as `target`, `share` as `key` and the receiving plugin ID as `value`. Use `unshare` with the same IDs to revoke it. The recipient uses `Read` in `Section::Remote` with an empty `query.source` to discover shares, then passes the shared ID as `query.source` and a returned directory ID as `query.group` to browse. Page with `offset` and `limit`. The receiving plugin does not get the credentials. Recheck access when either package is disabled or an approval changes.

### Read-only HTTP JSON sources in 3.2

Use an API 3 Wasm package with a 3.2.0 minimum host. See the [example manifest](../../tools/plugin-cli/examples/http-source/manifest.json) for the catalog permissions and the additional `browserSelection` and `openStream` grants used by the sample. Install the package, review the grants in **Settings → Plugins**, then open its view and connect to a user-specified server.

Declare `{"id":"shows","name":{"en":"Video","zhCn":"视频"},"protocol":"plugin"}`. Export `export_source!(plan)` in the same module as `export_view!`. The host creates a bounded Wasm instance for each [SourceRequest](../../crates/openplayer-plugin-sdk/src/source_plan.rs). Map list, search, metadata, poster and playback resolution to a relative path under the server base, up to 16 query fields and JSON pointers for the returned records. Keep IDs to one plain path segment. Absolute URLs, traversal, percent escapes and redirects are rejected. The host issues GET requests, handles credentials and returns opaque item IDs to the view.

The [independent sample](../../tools/plugin-cli/examples/http-source/src/lib.rs) uses an anonymous server. Windows tests cover a loopback fixture, playback address resolution and revocation. Test actual servers and playback separately. This transport does not implement arbitrary network protocols.

### Local capability calls in 3.2

Install, approve and enable both plugins. The API 3 Wasm consumer sets `minimumHostVersion` to at least `3.2.0` on the package and the calling view. Declare `requires` and send `ViewCommand::CallCapability` from a button click. A separate API 3 Wasm provider must advertise a matching version in `provides` and expose a tool whose only permission is `nativeView`. Assistant access can stay disabled. Specify a provider, set a preferred provider or keep exactly one eligible provider enabled.

The provider receives only the validated input object and UI language. It cannot save preferences or trigger another command in this call. Handle the JSON result in `ViewEvent::Completed { text }` as well as `Failed` and `Cancelled`. The host bounds execution to five seconds and checks both approvals before delivery. The [CLI pair test](../../tools/plugin-cli/README.md#test-two-local-plugins-together) exercises both guests without editing the installed profile.

### Media library requests and permissions

The 3.1 [catalog protocol](../../crates/openplayer-plugin-sdk/src/catalog.rs) transports typed actions and a page query. The [official library guest](https://github.com/AreChen/openplayer-plugins/tree/main/native/media-library) owns navigation and presentation. The host indexes records, enforces permissions, resolves playback and caches images. Return a command for a single window of data.

~~~rust
use openplayer_plugin_sdk::{CatalogAction, CatalogQuery, CatalogRequest, Section, ViewCommand};

let request = CatalogRequest {
    action: CatalogAction::Read,
    query: CatalogQuery {
        section: Section::Browse,
        order: "flat".into(),
        offset: 0,
        limit: 20,
        ..Default::default()
    },
};
let command = ViewCommand::Catalog { request: Box::new(request) };
~~~

An interactive request receives a `CatalogPage` in `ViewEvent::Completed.text`. Read `items`, `total`, `sources`, `feature`, `shelves` and `seasons` as appropriate to the section. Each entry in `shelves` pairs a stable `catalog_shelf` identifier with its items. Use the identifier for ordering and control IDs, and localize the heading in the guest. Keep `source`, `group` and `item` IDs opaque. Use `Section::Episodes` with the returned group ID and optional season, including zero for specials. A zero limit selects the native default of 36. The SDK accepts limits up to 128, search text up to 512 UTF-8 bytes and a request up to 32 KiB. The official plugin's assistant calls impose smaller limits.

| Permission | Scope |
|---|---|
| `nativeView`, `storage`, `mediaList`, `playbackRead` | Required on every catalog request. The index is independent of view state and preference size limits. |
| `browserSelection` | Select and scan a folder, locate a file, remap a root, choose artwork or restore a library. |
| `browserSelection` and `openStream` | Play an indexed item by ID. Supply `network` as well for server playback. |
| `network` | Remote browsing, connection setup, discovery, remote imports and refreshes, synchronized favorites, and TMDB configuration, lookup and matching. |
| `frameRead` | Allow fallback thumbnails from eligible local video. Saving screenshots still needs `capture`. |
| `export` | Save a library backup through the native folder chooser. |

Register a `browserFolder` contribution to start from a selected folder. Preserve native image handles and supply the source ID for scoped queries. A `Read` action is available on open, browser open and playback events. Mutations need a click or an authorized tool. The native interface handles secrets, discovery, file pickers, source removal, configuration, backups and cache clearing. A tool cannot request these actions.

The [host store](../../apps/desktop/native/src/player/player_view/plugins/views/library/store.rs) uses a dedicated `.catalog.redb` per plugin, with records in `media` and configuration in `preferences`. 3.1 starts empty and leaves old snapshots, original files and player history alone. A record belongs to a source and a locator. A title or TMDB ID never joins progress across libraries. Reauthorize roots after restoring a backup and reconnect remote sources. A backup may contain filenames, notes, folder paths and any optional history, artwork or server settings selected by the user.

The [metadata crate](../../crates/openplayer-metadata/src/lib.rs) can parse filenames and adjacent NFO without network access. Keep explicit edits and local artwork ahead of external results. For TMDB matching, provide the credential in the player and select a language or follow the interface. Only the host makes authenticated requests. The client can use English for a missing overview. Ambiguous matches and unmapped absolute episode numbers require review. Use the [TMDB attribution requirements](https://developer.themoviedb.org/docs/faq) when presenting its data. The shared decoded thumbnail budget is 64 MiB. The disk budget defaults to 2 GiB. Clearing the cache preserves manually selected images.

For a catalog tool, return `ToolResult::Accepted` and the command together. The host executes it and projects the final result into the tool's closed output schema. See the [3.1 media library tools](media-library-tools.md) for pagination, sample calls, batch recovery and content permissions.

External library calls require AI access and an enabled plugin. Local media paths are checked for unsupported types, nonlocal prefixes and parent traversal. Background scans check cancellation and the original session before saving. Private sessions and residual private queues block assistant requests.

Use `plugin_catalog` to inspect the official catalog, a configured `source` or a local `path`. Call `plugin_install` with the returned `id`, optional pinned `version` and the same source or path. In OpenPlayer 3.1, `enable` defaults to `true`. Pass `"enable": false` to install a plugin and leave it disabled. Check the returned `enabled` value. This direct operation cannot run inside a saved plan and does not replace existing packages. Check the `installed` array in `plugin_list` before retrying.

Run `cargo test --locked -p openplayer-metadata` for file, cache and loopback HTTP fixtures. For the desktop integration check, set `OPENPLAYER_TEST_LIBRARY` to the independently built media library package and run `cargo test --locked -p openplayer-desktop --lib -- views::library:: --include-ignored`. Verify a recursive scan, paging, protected edits, playback and revocation in an isolated profile.

A previous Windows check on an RTX 3080 Ti used a temporary profile to load a 3.1 Wasm development build, change poster density and play a selected item. Validate the current catalog separately on each target. Loopback responses cannot verify real accounts, network playback or online TMDB matching.

## Installation and discovery

OpenPlayer 2.0.1 introduced native plugins. This guide covers the API in the current player source. Expand a row in **Settings → Plugins** to see its description, source, permissions and actions. [Release notes](../releases/v2.0.1.md)

Since 2.3.0 the desktop ships the SDK host and no plugin packages. Open **Settings → Plugins → Discover** to fetch compatible stable releases from [the official repository](https://github.com/AreChen/openplayer-plugins/releases). Review the permissions before installing a package. On upgrade, reinstall the former bundled tools you use. Saved preferences and runtime directories remain in place. Inspector belongs to the CLI examples and test suite.

In OpenPlayer 3.1, the player enables new plugins installed from Discover or imported from a local `.opplugin` after user confirmation. Users can disable a plugin in **Settings → Plugins**. Updates, rollbacks and manual folder rescans follow their existing approval rules. AI access is a separate setting and starts off.

Discover checks the latest stable release for `catalog-v4.json` first. A missing index or an empty set of compatible packages triggers a check for `catalog-v3.json`, then `catalog-v2.json`. If none supplies a catalog, the player checks individual release manifests. Schemas 4 and 3 carry API 3 manifests. Schema 2 carries API 2 manifests. An invalid digest or identity fails validation. The player checks source, stable tag, manifest hash, unique ID and asset metadata. For AI-enabled packages the entry includes `skill` with `name`, byte `size` and `sha256:`-prefixed `digest`. The release guide asset for `example.opplugin.json` is `example.SKILL.md`. Installation verifies module and guide bytes before writing them. Keep the ZIP's internal guide at the declared relative path. See the [catalog parser](../../crates/openplayer-plugin-runtime/src/updates/catalog/index.rs).

For an update, the plugin ID, owner, repository and manifest filename must match. The plugin version must be newer and match its stable release tag. The installed package is checked again before applying the update. A changed guide, manifest or executable invalidates the prior approval. Rollback restores the previous package and its guide. Search tags never grant permissions.

| Optional plugin | Actions |
| --- | --- |
| [Segment Export](https://github.com/AreChen/openplayer-plugins/tree/main/native/segment-export) | Select a range, compare encodes and queue video or animation exports. |
| [IPTV](https://github.com/AreChen/openplayer-plugins/tree/main/native/iptv) | Load a direct M3U URL, search groups and channels, then click the current channel to cycle sources. |
| Network Stream | Open the player's stream URL dialog and play a network source. |
| Capture Tools | Save PNG, JPEG or WebP screenshots and record the current media as MKV, MP4 or TS. The camera button opens the capture panel. |
| Subtitle Typography | Extend **Tracks & Subtitles** with font, size, scale, letter spacing, position, color, outline and shadow controls. A Rust guest also offers three quick scale presets in **Settings → Plugins**. |
| XeMFG | Open the player's CUDA XeMFG settings on Windows x64. |
| DLSS NR | Open the player's neural rendering settings on Windows x64. |

## Session and caption views in 2.4

Set `minimumHostVersion` to `2.4.0` on an API 2 Wasm view. The [typed commands](../../crates/openplayer-plugin-sdk/src/view.rs) and [session types](../../crates/openplayer-plugin-sdk/src/sessions.rs) use the existing view buffer and event exports. A sidebar can collapse without losing its active view. Drag its left edge to resize it. The host remembers width per plugin outside private sessions. Keep `state` ephemeral and use `save` only for non-sensitive preferences.

| Permission | Request | Behaviour |
|---|---|---|
| `nativeView`, `videoSessions` | `ViewCommand::Sessions` | Only a sidebar can own viewports. `PickFiles` opens a native picker and never shares paths with the guest. The limit is 16 active sources per view. |
| Also `openStream` | `SessionCommand::Add` | Accepts HTTP(S), RTSP(S) and RTMP(S) addresses. Use a space-separated list in the official wall. |
| `playbackRead`, `playbackSeek` | `Seek` | Seek the current media in milliseconds within its duration. |
| `subtitleRead` | `Transcript` | Returns a JSON array of `TranscriptLine` in `Completed.text` for local video. Select an external SRT/VTT or use current live cues. |

`Layout` with 0 (automatic) or 1–4 columns can run on open. `Configure` may also run on open with the same columns, plus the booleans `gapless`, `statistics` and `subscribe`. Other commands require a click. For example, a click can return the following command.

```json
{"type":"sessions","command":{"op":"add","urls":["https://example.org/live.m3u8"]}}
```

Use `Subscribe` to receive `ViewEvent::Sessions` with IDs, states, selected audio, position, dimensions, source FPS, video bitrate and buffered milliseconds. A regular snapshot is coalesced to at most once per second. Changes to membership or ordering may trigger an immediate refresh. Treat unavailable metadata as zero. No filenames, URLs, headers or keys are included. Use IDs only for the current view. A null ID on Focus mutes all, on Zoom restores the grid, and on Pause, Seek or Close applies to the group. Group seeking skips streams. Swap takes two IDs. Retry restarts a single source. Statistics toggles native labels.

The 2.4 view protocol adds three optional components.

- `Tabs { items, active }` pins a single row of two to five localized tabs above the scroll area. Each item is a pair of click ID and label. The active index is zero-based. Return the next tab and its body in response to the click.
- `TextBlock { id, text }` displays up to 16 KiB of text with line breaks and a native copy button. Only the user can initiate a copy.
- `SessionRow { id, session, detail }` requires `videoSessions`. Pass a current session ID and localized status. The host renders the audio indicator, display name, resolution and time, and returns only the click ID. Guest code must handle a session closing before a click arrives.

Closing a view, disabling its plugin or entering or leaving private playback ends its sessions.

## Build and install a plugin

Use the [Rust CLI](../../tools/plugin-cli/README.md) to create a project, build it, run guest tests, validate a package and generate release checksums.

The [official plugin workspace](https://github.com/AreChen/openplayer-plugins/tree/main/native) contains the package generator, the source of the subtitle guest and its build commands. The [SDK crate](../../crates/openplayer-plugin-sdk) defines the package format and guest entry point.

1. Give the package a unique ID and declare its localized name, actions and required permissions in a `PluginManifest`. Generate the `.opplugin.json` file with the SDK. An action can directly invoke a typed player command.
2. For behavior that depends on playback state, build a Rust `cdylib` for `wasm32-unknown-unknown`. Export a callback using `openplayer_plugin_sdk::export_plugin!`. It receives the chosen action index and a snapshot containing loaded/paused state, position, duration and subtitle scale. Return the index of the declared command to invoke, or `None` to skip it.
3. In **Settings → Plugins**, open the plugins folder. Keep `your-plugin.opplugin.json` and its matching `your-plugin.wasm` (if required) together in this folder or one direct subfolder such as `plugins/ins/`. OpenPlayer scans the root first and skips deeper directories.
4. Choose **Rescan plugins**. Review the listed permissions and enable your plugin. OpenPlayer asks you to enable an external package again after its manifest or code changes.

The native host executes guest code with Wasmi. It limits memory and execution fuel. OpenPlayer validates each action against the package's permissions and handles native commands on behalf of the plugin. [Package and permission definitions](../../crates/openplayer-plugin-sdk/src/manifest.rs)

## SDK 2.3

For local distribution, create a ZIP with the `.opplugin` extension. Put `plugin.opplugin.json` and the declared module (`plugin.wasm`, `plugin.dll` or `plugin.exe`) at its root. A manifest-only package needs just the JSON. Drop one archive into the player to review and install. The host reads up to 18 MiB of archive data, applies the existing per-module limits and does not extract arbitrary paths. Upgrades must match the existing repository and have a newer stable version. Check the source before enabling. Local packages do not authenticate the author. Use the platform-specific filename for a Unix service executable. Wasm remains portable.

[AI Subtitles](services.md) is an optional Windows x64, Linux and macOS plugin. The player installer contains no translation worker, speech engine or model.

The [Service runtime](services.md) adds a platform-specific process with bounded JSON messages. Use the plugin center for discovery, installation, updates and rollback. API 2 Wasm views and native video providers keep their existing contracts.

## SDK 2.2

See [video providers and shared controls](video-providers.md) for the Win64 DLL contract, trust model, developer example and the controls available to API 2 views.

### Launch surfaces

The [Inspector manifest](../../tools/plugin-cli/examples/inspector/manifest.json) and [Rust guest](../../tools/plugin-cli/examples/inspector/src/lib.rs) demonstrate a single action available from multiple surfaces. Use a unique entry per slot in `panelContributions`. Each entry lists its declared action IDs in display order. Older hosts reject new slots, so retain prior API 2 packages for those users.

| Slot | Behavior |
| --- | --- |
| `titlebar` | A button in windowed mode. The tooltip includes the plugin name and localized action. |
| `playerMenu` | An optional player action. Users enable individual entries in Settings → Context menu. Hiding an entry leaves shortcuts and file browser actions intact. A configured shortcut appears at the right. |
| `browserMedia`, `browserFolder` | A context menu item for playable files or folders. Requires the `browserSelection` permission and a Wasm view requiring 2.2.0 or later. |
| `shortcuts` | An unbound row in Settings → Shortcuts. The user picks the chord. Binding IDs use the plugin ID and action ID. Disabling the plugin removes the entry and stops dispatch. |
| `tracks` | Existing track panel contributions remain supported. |

When invoked through the browser, the initial event is `ViewEvent::BrowserOpen { path, folder }` instead of `Open`. The guest receives the selected path once. There is no filesystem handle or directory listing. The runtime checks the resolved action and matching selection slot, even when the Wasm selector redirects a call. The initial event cannot request a job or save a preference. Respect the sensitivity of paths. Keep the value in temporary view state only when necessary.

Use `placement: "window"` and `minimumHostVersion: "2.2.0"` for an independent GPUI window. There is one active guest view per player. Opening another supersedes the previous session. Closing, disabling or rescanning releases the session and cancels its work. A window creation error falls back to the inline panel.

An optional manifest-level `iconPath` draws a theme-colored stroke on a 24 × 24 grid. Separate commands and coordinates with spaces. Use absolute M, L, H, V, Q, C and Z commands, repeat each command explicitly, and keep the path within 1024 bytes. The SDK accepts coordinates from 0 to 24. Markup, URLs and scripts are rejected.

Build from the player root. On Windows, the optional isolated probe automatically enables the locally built example in its own temporary profile.

```powershell
cargo run --locked -p openplayer-plugin -- package tools/plugin-cli/examples/inspector target/inspector
cargo run --locked -p openplayer-plugin -- check target/inspector/example.inspector.opplugin.json
./tools/benchmarks/windows-effects.ps1 -Cases extensions -Example target/inspector -Media C:/test/clip.mp4
```

## Native views in SDK 2.1

Use the [view protocol](../../crates/openplayer-plugin-sdk/src/view.rs) with the SDK's `manifest` feature. Keep `apiVersion` at 2 and export both `export_plugin!(invoke)` and `export_view!(render)`. The first selects an action as before. The second takes a `ViewRequest` and returns a `ViewResponse`. The [segment manifest](https://github.com/AreChen/openplayer-plugins/blob/main/native/segment-export/manifest.json) shows how to declare a button and its minimum player version.

```json
{
  "type": "openView",
  "view": {
    "minimumHostVersion": "2.1.0",
    "placement": "sidebar",
    "events": ["loaded", "ended"]
  }
}
```

Use `panel` for a centered form or `sidebar` for a list. GPUI renders labels, text inputs, buttons and rows in order. Give every input, button and row its own lowercase ID. Each click includes the latest field values. A view may render up to 128 components including eight inputs. Return the next transient state with every response. The host supplies the selected action, language and most recent permitted preference.

| Permission | Available behavior |
| --- | --- |
| `nativeView` | Open a Wasm view. Render locally translated strings using `request.chinese`. |
| `playbackRead` | Read loaded, paused, position and duration. Subscribe the open view to `loaded`, `play`, `pause`, `seek`, `tracksChanged` or `ended`. |
| `network` | Request `FetchText` from an existing HTTP(S) input on click. Direct responses only, UTF-8 up to 512 KiB. |
| `openStream` | Request `PlayStream` with an HTTP(S) URL on click. |
| `export` and `playbackRead` | Request `Export` with start and end milliseconds and a recording format. The player validates the current video and selects the output path. An SDK 3.4 host also accepts `ExportVideo` with [typed options](../../crates/openplayer-plugin-sdk/src/export.rs). |
| `storage` | Save up to 16 KiB on click. Preferences belong to the approved package. Explicit settings persist during private playback. Never store playback history or media paths in settings. |

The host checks commands after each call. Use clicks for ordinary mutations. The SDK validates API 3 catalog events and approved tool requests separately. A job returns a completion, failure or cancellation event. The panel shows progress and the cancel button. Closing the view, disabling the plugin or rescanning the registry drops subscriptions and cancels outstanding work. A new Wasm instance handles each event, with no imports, up to 24 MiB memory, 100 million fuel units and 2 MiB per JSON message. Keep state under 512 KiB and the Wasm file within 1 MiB. The original selector keeps its smaller budget. A manifest without views keeps its SDK 2.0 behavior.

### Clipboard writes in 3.4

A view may request `writeClipboard` only in response to a click with `nativeView` and `clipboardWrite`. The host checks the approval again and rejects requests from private sessions. There is no read command. No official plugin requests this permission.

| Content | Limits |
| --- | --- |
| `{"kind":"text","text":"Example"}` | Nonempty UTF-8, 64 KiB maximum, no NUL bytes |
| `{"kind":"png","base64":"…"}` | Base64 up to 256 KiB, decoded PNG up to 2048 × 2048 pixels |
| `{"kind":"files","exportIds":[1,2]}` | Windows only, also requires `export`. Use up to 16 distinct IDs for successful jobs from this plugin. |

Pass the object as `content`. A `videoExport` view with clipboard permission receives a JSON array of available job IDs in `fields.savedExports`. Removing an entry revokes its handle. Arbitrary paths are rejected. On other platforms the host returns an error for file lists.

### Live stream buffers in 3.4

For a non-seekable stream, a view with `nativeView`, `playbackRead` and `export` can issue one `streamCache` request per click. The guest cannot specify an input, output path or cache size.

~~~json
{"type":"streamCache","request":{"op":"acquire"}}
~~~

Use `query` to refresh. The completed event returns an array of `{startMs,endMs}` ranges as JSON text. They exclude unread future packets and gaps. Use `release` to relinquish a buffer. The last lease restores previous libmpv settings. Closing a view, changing sources and disabling the plugin end its access. The demuxer uses memory with a 16 MiB back buffer and 12 MiB forward limit. No disk ring is configured.

~~~json
{"type":"streamCache","request":{"op":"save","startMs":1250,"endMs":4100}}
~~~

Saving consumes the view's lease and rechecks coverage. Select 100 ms to 30 seconds within a single reported interval. A moving window may expire before saving. Source packets go to MKV on keyframe boundaries, so duration can exceed the selection. The player reports failure for unavailable ranges. In the official panel, the separate Record from now action requires `capture` and uses the current stream.

### Video export in 3.4

A native view with placement `videoExport` requires host 3.4.0, `nativeView`, `playbackRead` and `export`. A click may return the following command. Omit `endMs` for the end of a seekable video. The minimum interval is 100 ms.

~~~json
{"type":"exportVideo","options":{"startMs":1000,"endMs":5000,"format":"webp","width":480,"fps":12,"quality":80,"loopCount":0}}
~~~

On Windows set `enhanced` to `true` in `videoExport` placement to snapshot the active effects. The default is original video. An isolated worker loads only enabled provider snapshots with matching approval keys. It processes SDR frames in timestamp order, applies NR before texture interpolation and returns the resulting sequence to the encoder. An explicit `fps` resamples this sequence. A swap-chain-only provider cannot participate. Failure never substitutes the unprocessed video.

The sidebar receives `fields.videoExport` set to `"true"`. It can use the original `Export` action to pass a range to the host profile. A sidebar can declare both `start` and `end` text inputs to share the current video’s range with the expanded editor. Use seconds or `HH:MM:SS.mmm`. The editor validates the interval before expanding and writes it back on collapse. Imported clips remain in the draft while the same panel and playback generation are active. The expanded view uses a host-owned input list, scrubber and range controls. The split comparison encodes up to 350 ms at the cursor without audio, soft subtitles, chapters or file size limits. The comparison image is never added to the export queue. Changing settings or moving the playhead clears it. A preset preserves the range and priority, and preserves a compatible explicit encoder device. Track indices count internal streams of that kind from zero. Batch jobs apply the same indices to each input. A browser contribution additionally needs `browserSelection`. The host keeps selected paths, relay headers and destination names outside the guest. Network inputs require a seekable source. Time-based selection and repeated output frames at a fixed rate do not imply optical flow.

The host uses system FFmpeg for advanced formats. MP4 and MKV support H.264, HEVC and AV1 when an encoder is available. Use track selection `"all"`, `"none"` or `{"index":0}` in the Rust view contract. Text burn-in takes a zero-based `burnSubtitle` index. GIF and animated WebP are silent. A `maxBytes` cap fails the export if the output cannot fit. An explicit `nvencDevice` is a CUDA ordinal and precludes software fallback. Priority controls process scheduling. The default is `playback`.

The official Video Export plugin returns a job ID on submission. Call its `queue` tool with that ID and wait for `saved` before reporting success. Closing the view keeps queued jobs running. The host restores unfinished local jobs held for manual resume. It excludes private and network sources from recovery. Disabling the owner or changing its approval key cancels its queue.

When the user closes the player with unfinished exports, OpenPlayer 4.0 shows a themed confirmation in the player window. The default action keeps the jobs running. This protection applies automatically to jobs submitted through the host queue. Plugins do not receive a confirmation token or permission to change local media access. The host owns the wording, actions, focus and result of [sensitive confirmations](../../apps/desktop/native/src/player/widgets/confirmation.rs).

Run `openplayer-plugin test PROJECT` to execute Rust tests and exercise the exported functions with idle and loaded states. On Windows the [isolated playback probe](../../tools/benchmarks/windows-effects.ps1) also accepts `-Cases plugins` with a local video longer than 10 seconds. It exports a clip and loads a loopback M3U into the GPUI sidebar.

### Verify the official guests

The [2.1.0 plugin release](https://github.com/AreChen/openplayer-plugins/releases/tag/v2.1.0) supplies the two manifests, their matching modules and `SHA256SUMS`. The first player build embedded Wasm compiled on Windows. The standalone packages were built on Linux from the same guest sources. Rust includes build paths in diagnostic strings. Use the release assets for byte comparisons with the updated catalog on main.

To reproduce the standalone files, use the plugin repository at `v2.1.0` on Linux with its pinned toolchain. Run these commands from `native/` with the default Cargo home.

```sh
export RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/home/runner/.cargo"
cargo build --locked --release --target wasm32-unknown-unknown -p iptv -p segment-export
sha256sum target/wasm32-unknown-unknown/release/{iptv,segment_export}.wasm
```

## Repository metadata and updates

A manifest can declare an `author` string, a localized `description` and a public GitHub `repository`. Expand its row in **Settings → Plugins** to see this metadata and check for an update.

```json
{
  "author": "OpenPlayer contributors",
  "description": { "en": "Save video frames.", "zhCn": "保存视频画面。" },
  "repository": {
    "owner": "AreChen",
    "name": "openplayer-plugins",
    "manifest": "capture-tools.opplugin.json"
  }
}
```

Upload the named manifest to a stable GitHub Release with a tag matching the manifest's version, such as `v2.0.0`. Upload the matching `.wasm` asset if the package uses a guest. OpenPlayer checks the package ID, repository, release version, asset sizes and SHA-256 when GitHub or a release checksum provides it. Installing a release stores a single validated replacement in the profile and the new version requires approval in **Settings → Plugins**. [GitHub Releases API](https://docs.github.com/en/rest/releases/releases)

## Playback bar controls

Add `playbackControl` to a manifest to offer a control in the player's playback bar. A single supported `openView` or native panel action opens directly. Clicking a docked sidebar’s playback button again collapses or restores it without resetting the view. When the control lists multiple supported actions, the player presents them in the declared order.

```json
{
  "playbackControl": {
    "icon": "camera",
    "actions": ["open-capture"],
    "defaultVisible": true
  }
}
```

`actions` must list at least one declared action ID, with each ID appearing once. `icon` accepts `plugin`, `frames`, `sparkles`, `subtitles`, `typography`, `camera` or `stream` and defaults to `plugin`. `defaultVisible` defaults to `false`.

Users manage player and plugin buttons together in **Settings → Playback bar**. OpenPlayer saves their choices in the current profile and moves enabled buttons that do not fit into **More playback controls**. Plugin controls are available for enabled plugins on supported platforms. The Capture Tools button starts visible. XeFG and DLSS NR start visible on Windows x64. Subtitle Typography offers an optional shortcut to its track panel.

## Native panel contributions

`openPanel` requests a host-rendered panel. It uses the same command and permission whether invoked from the playback bar, a panel contribution or **Settings → Plugins**. The single-action controls of Capture Tools, XeFG and DLSS NR use it to open their settings.

| `panel` | Permission | Surface |
| --- | --- | --- |
| `capture` | `capture` | Screenshot, recording and destination settings |
| `subtitleStyle` | `subtitleStyle` | Typography section in **Tracks & Subtitles** |
| `frameGeneration` | `frameGeneration` | XeFG settings on Windows x64 |
| `neuralRendering` | `neuralRendering` | DLSS NR settings on Windows x64 |

Add `panelContributions` to expose declared actions within a native panel. Use `slot: "tracks"` for **Tracks & Subtitles**. Each plugin can contribute one ordered action list per slot. Contributions use the same icon names and action ID rules as the playback bar. The host owns the layout, theme and action invocation.

```json
{
  "apiVersion": 2,
  "id": "com.example.subtitle.panel",
  "version": "1.0.0",
  "name": { "en": "Subtitle Style", "zhCn": "字幕样式" },
  "permissions": ["subtitleStyle"],
  "actions": [
    {
      "id": "edit-style",
      "label": { "en": "Edit subtitle style", "zhCn": "编辑字幕样式" },
      "command": { "type": "openPanel", "panel": "subtitleStyle" }
    }
  ],
  "panelContributions": [
    { "slot": "tracks", "icon": "typography", "actions": ["edit-style"] }
  ]
}
```

## Capture commands

All capture commands require the `capture` permission. The capture panel defaults to the system Downloads folder. The user can choose a different folder for screenshots and recordings.

| Command `type` | Arguments and behavior |
| --- | --- |
| `captureFrame` | SDK 3.4. Supply `format` and `output` for one screenshot. |
| `recordVideo` | SDK 3.4. Supply `format`, `encoding` and `output` for one recording. |
| `captureScreenshot` | Saves a PNG of the current video frame. |
| `captureScreenshotAs` | Saves the frame with `format` set to `png`, `jpg` or `webp`. |
| `startRecording` | Records the current media with `format` set to `mkv`, `mp4` or `ts`. |
| `startRecordingEncoded` | Selects a container and an `encoding` with `codec` set to `original`, `h264` or `hevc` and `acceleration` set to `automatic`, `hardware` or `software`. |
| `stopRecording` | Finishes the active recording and saves it. |

SDK 3.4 adds per-command output settings. These overrides do not change user preferences. Existing commands follow the panel settings.

```json
{"type":"captureFrame","format":"webp","output":{"source":"enhanced","subtitles":true}}
```

```json
{"type":"recordVideo","format":"mp4","encoding":{"codec":"h264","acceleration":"automatic"},"output":{"source":"automatic","subtitles":true,"maxFps":60}}
```

- `source` defaults to `automatic`, which follows active video effects. Choose `original` for source capture or `enhanced` to require an active provider. Windows NR and texture sequence providers expose output frames. A proxy swap chain such as XeMFG cannot supply generated textures and the host rejects those requests.
- `subtitles` defaults to true. Enhanced capture uses the rendered video plus its isolated caption layer and excludes player controls. Hide embedded ASS before requesting a clean enhanced image. Original recording preserves the source workflow described below.
- `maxFps` applies to enhanced recordings only. Omit it to follow output or specify 1 through 240. Frames may be skipped when the encoder falls behind. The host never pads missing frames by duplicating them. Enhanced recording uses FFmpeg from PATH. Original codec selection resolves to H.264 when recording enhanced pixels.
- The Capture Tools MCP actions accept the same output fields directly. Empty input follows user settings. The `stop` reply acknowledges finalization. Check its outcome separately.

Original mode remuxes the current media's encoded streams. Seekable sources save the buffered interval between the start and stop positions when that full range is available, with cuts aligned to keyframes. Longer recordings keep the continuously written file if the start has left the cache. This file can include packets already buffered ahead of the playback position. Live sources use incoming packets. The selected container must support the source codecs. MKV is the default. [mpv recording and cache commands](https://mpv.io/manual/master/#options-stream-record)

H.264 and HEVC encode the recorded clip in the background after stop. Automatic mode tries hardware before software. Hardware mode uses a supported platform encoder, such as NVENC on Windows. The available encoders depend on libmpv, the graphics driver and any installed FFmpeg. OpenPlayer reports the encoder used and retains the original clip if encoding fails. [NVIDIA hardware encoding](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/ffmpeg-with-nvidia-gpu/index.html)

## Declarative settings

This API 2 extension requires a host that understands the optional `settings` array. Upgrade the host first. Older packages can omit the array. A package can declare up to 32 ordered fields. Each has a unique ID, localized label, string default and typed widget. A field can use `when` to depend on an earlier toggle with the same binding.

```json
{
  "settings": [
    {
      "id": "custom",
      "label": { "en": "Customize", "zhCn": "自定义" },
      "default": "false",
      "widget": { "kind": "toggle" }
    },
    {
      "id": "gain",
      "label": { "en": "Gain", "zhCn": "增益" },
      "when": "custom",
      "default": "0",
      "widget": { "kind": "decimal", "min": -12, "max": 12, "step": 0.1, "unit": "dB" }
    }
  ]
}
```

| Binding | Permission and behavior |
| --- | --- |
| `preference` (default) | Requires `storage` and a service or native view. The plugin detail panel edits values. Read them as `settings.gain` in service options or Wasm view fields. Values are scoped to the plugin ID and checked against the current schema. |
| `subtitleStyle` | Requires `subtitleStyle`. Use a property name from the table below as the ID. The tracks panel reads the current shared style and revalidates each change. |
| `suggestions` | Caption services provide localized choices for `source`, `target`, `mode` and `dual`. Speech mode requires `audioRead`. |
| `presentation` | A service with `subtitleWrite` can expose one toggle for alternate cue text. See [service protocol](services.md). |

Widgets include `toggle`, `decimal`, `font` (searchable native family grid with independent scrolling and typed names), `color` (optional array of up to eight hex `presets`), and `choices` (up to 32 `items` with a string `value` and localized `label`). A decimal step controls the buttons. Manual input accepts values within the declared limits. The host resolves bindings and permissions again when committing a change. Store secrets only through a dedicated credential flow. Preferences are ordinary, unencrypted settings.

### Settings presentation in SDK 3.9

Use [`settingsUi`](../../crates/openplayer-plugin-sdk/src/settings_ui.rs) to group preferences on a player settings page or add hints to declared fields. This optional manifest object requires API 3 and a stable 3.x package minimum of at least `3.9.0`. It grants no permissions. The host still checks the binding, stored value, `when` condition and required permissions. Static themes cannot declare it.

This manifest fragment adds a profile to **Settings → Playback**. Merge it into a service or Wasm view that already declares `storage` and its matching action. After enabling the plugin, choose a profile there and read `settings.profile` from the service options or view fields.

```json
{
  "apiVersion": 3,
  "minimumHostVersion": "3.9.0",
  "ai": { "supported": false },
  "settings": [{
    "id": "profile",
    "label": { "en": "Profile", "zhCn": "预设" },
    "default": "film",
    "widget": {
      "kind": "choices",
      "items": [
        { "value": "film", "label": { "en": "Cinema", "zhCn": "影院" } },
        { "value": "live", "label": { "en": "Live", "zhCn": "直播" } }
      ]
    }
  }],
  "settingsUi": {
    "section": "playback",
    "fields": [{
      "id": "profile",
      "help": { "en": "Choose the default profile.", "zhCn": "选择默认预设。" },
      "density": "compact",
      "variant": "accent",
      "radius": 8,
      "choices": [{
        "value": "film",
        "description": { "en": "For movies and series", "zhCn": "适合电影和剧集" },
        "icon": "frames"
      }]
    }]
  }
}
```

Supply a `section`, a nonempty `fields` list, or both. A section requires at least one `preference` setting. Choose `playback`, `appearance`, `subtitles` or `picture`. Omit the section to retain the existing placement. Subtitle style, caption suggestions and presentation toggles keep their original bindings and controls.

| Field | Accepted values |
| --- | --- |
| `id` | An existing `settings` or `videoSettings` ID, at most once. The declaration determines order and value. Dynamic view controls keep the host style. |
| `help` | [Localized text](#localized-manifest-text) up to 256 UTF-8 bytes per translation. |
| `density`, `variant` | Density accepts `standard` or `compact`. Variant accepts `standard`, `subtle` or `accent`. Both default to `standard`. The host chooses colors from the active theme. |
| `radius` | An integer from 0 through 20 logical pixels. Omit to follow the theme. |
| `choices` | One annotation per declared choice value, up to 32. Include a localized `description` up to 128 UTF-8 bytes per translation, an `icon`, or both. Icon names are `plugin`, `frames`, `sparkles`, `subtitles`, `typography`, `camera` and `stream`. External assets and custom drawing are unsupported. |

Use the exact `items[].value` string as the key for a `choices` widget. For a Windows x64 [video provider](video-providers.md), `select` and `segmentedControl` use the zero-based option index as a decimal string such as `"0"` or `"1"`. Keep these indices stable across languages. Other widget types reject choice annotations.

API 2 and earlier API 3 manifests retain their wire format when this key is omitted. For Rust struct literals, use `settings_ui: None` or `..Default::default()`. Hosts before 3.9 reject the unknown key. Include the correct minimum version in [marketplace submissions](marketplace.md). For legacy GitHub catalogs, publish 3.9-only packages through a separate compatible source. A client reading a shared snapshot parses every manifest before filtering by host version, so one unknown key can invalidate the entire snapshot.

## Subtitle style commands

All style commands require the `subtitleStyle` permission. Use `setSubtitleStyle` with a typed `setting` containing `property` and `value`, for example `{"type":"setSubtitleStyle","setting":{"property":"fontSize","value":42}}`.

| `property` | Value |
| --- | --- |
| `font` | Nonempty system font family name up to 128 bytes |
| `fontSize` | Base font size from 12 to 96 |
| `scale` | Size multiplier from 0.25 to 4 |
| `letterSpacing` | Extra spacing between characters from −10 to 10 |
| `lineSpacing` | Additional space between explicit lines, −80 to 80. Negative values tighten the lines while preserving their order |
| `background` | Enable the shared text background (off by default) |
| `backgroundColor` | Fill color as `#RRGGBB` |
| `backgroundOpacity` | 0–100%, where 100 is opaque |
| `backgroundPadding` | Inset around the text, 0–64 |
| `backgroundRadius` | Corner radius, 0–80, limited by the box dimensions |
| `position` | Vertical position from 0 to 100% |
| `textColor` | Hex color as `#RRGGBB` |
| `outline` | Outline thickness from 0 to 12 |
| `shadow` | Shadow offset from 0 to 12 |
| `assOverride` | Legacy API 2 boolean. The 3.0 host accepts it for compatibility and ignores it. Omit it from new forms. |

For ASS and SSA, send only the property the user edited. The player keeps the original script and changes only the selected style attributes. Explicit selections such as white or zero shadow are remembered even when they match the editor defaults. Inline tags still take precedence. Scale, position and line spacing use native playback controls. Enabling a background uses a rectangular libass box. Padding and corner radius apply to plain text and generated captions. Reset clears the saved edits and restores the script styles.

`resetSubtitleStyle` restores the defaults. Existing `setSubtitleScale` commands accept a numeric `scale` from 0.25 to 4. Bitmap subtitles retain their encoded appearance. The host measures the shared text block with libass when drawing a background. Explicit line breaks include the boundary between the source and translated text. The AI caption panel can replace Unicode punctuation with spaces at display and export time. It keeps the original cues for translation and does not alter music symbols.

## Compute GPU controls

Both Windows video effects have a **Compute GPU** control. Devices are listed by NVIDIA hardware UUID and matched to the current Windows adapter. The PCI address distinguishes cards with the same name. Each effect saves its own selection in the current profile. Automatic selection keeps the effects on one adapter when possible. Different explicit selections exchange frames through D3D12 shared buffers and GPU fences. [D3D12 cross-adapter sharing](https://learn.microsoft.com/en-us/windows/win32/direct3d12/shared-heaps#sharing-heaps-across-adapters)

## CUDA XeMFG frame generation on Windows x64

The `frameGeneration` permission authorizes `openPanel` with `panel: "frameGeneration"`. Existing packages can continue using `openFrameGeneration`. The host controls activation, media frames, graphics devices and DLL loading. The official catalog emits the `xefg.opplugin.json` manifest. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the XeFG button on the playback bar and open its runtime folder. The same controls are available under **Settings → Plugins → Open XeFG settings…**. The folder is `storage/video-runtimes/xefg` under the current profile.
2. Copy `libxess_fg.dll` and `libxell.dll` from your existing CUDA XeMFG runtime into that folder. The XeMFG provider verifies the byte lengths and SHA-256 hashes of the pair listed below. [Runtime verification](https://github.com/AreChen/openplayer-plugins/blob/main/native/gpu/xefg/src/runtime.rs)
3. Play a seekable local 8-bit SDR video with a known frame rate and choose **2×**, **4×** or **6×**. The target is the rate entering frame generation multiplied by the selected factor. A 30 fps input with 4× selected targets 120 fps. If NR is limited to 15 fps, the same multiplier targets 60 fps. The panel shows the screen refresh separately. Switching multipliers drains submitted frames and reuses the active swap chain. A late input can still be presented as a base frame, and interpolation resumes when timely inputs return. If a graphics queue stalls, playback continues and the panel reports the failing stage.
4. Under **Processing resolution**, choose **Original**, **1080p** or **720p**. Original is the default and uses the playback area's physical pixel size. The other options fit the picture within 1920 × 1080 or 1280 × 720 in landscape and swap the limits in portrait. This setting also applies to DLSS NR when both effects are active. OpenPlayer remembers the selection.

| Runtime file | Bytes | SHA-256 |
| --- | ---: | --- |
| `libxess_fg.dll` | 6,684,160 | `2ae29529f926036708e5908dc5a902f4db05578ae860c4958e39600659a8e415` |
| `libxell.dll` | 415,368 | `d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7` |

The player shares libmpv's D3D11 video frames with D3D12 on the same adapter and uses GPUI for the controls. The compositor scales capped output to the current viewport. A window capture of a 720p10 clip on an RTX 3080 Ti and a 60 Hz display measured 10.1 moving frames per second with the effect off, 20.0 at 2×, 40.1 at 4× and 59.6 at 6×. Pixel samples confirmed intermediate positions between source frames. [Player regression checks](../architecture/regression-checks.md#cuda-xemfg-and-dlss-nr-on-windows-x64)

## DLSS NR on Windows x64

The official catalog emits `dlssnr.opplugin.json` with package ID `dev.openplayer.dlssnr`. The `neuralRendering` permission authorizes `openPanel` with `panel: "neuralRendering"`. Existing packages can continue using `openNeuralRendering`. The player controls GPU eligibility and activation. The provider validates the runtime. [Host action](../../crates/openplayer-plugin-sdk/src/manifest.rs)

1. Choose the DLSS NR button on the playback bar or open the same controls under **Settings → Plugins**. Copy the compatible `nvngx_dlssnr.dll` into the profile's `storage/video-runtimes/dlssnr` directory. OpenPlayer uses the Standard preset for the original runtime and automatically chooses Small (preset 2) for the verified RTX 30 optimized runtime. [Runtime verifier](https://github.com/AreChen/openplayer-plugins/blob/main/native/gpu/dlssnr/src/nr/abi.rs)
2. Open a seekable local 8-bit SDR video with a known frame rate and choose **On**. Select **Standard**, **Natural** or **Cinema** style. Adjust **Strength**, **Texture detail** and **Local tone**, or enable **Automatic skin mask** to tune **Skin detail**. The settings accept 0–100% and persist in the profile. Pause and choose **Show original** or **Show enhanced** to compare the same decoded frame.
3. Set the NR frame rate limit to 10, 15, 20, 24, 30 fps or the source rate. The default is 15 fps. The player advances libmpv at the current media speed and holds the last enhanced picture between admitted frames. It skips the GPU render and NR evaluation for excluded frames. Enable XeFG to interpolate between the admitted NR frames.

| DLSS NR runtime | SHA-256 |
| --- | --- |
| Standard | `e67dee209320cdafe0e93e45675d7aa34323a53acc57a72b2e40a181581c989a` |
| RTX 30 optimized | `749daadb43f11b2fc0bf39d92a67809978f27b9e96150b631d50fc8d1ec9e3ca` |

The Windows implementation calls NGX API `0x15`, feature ID `18` from Rust. Rendering and presentation share GPU resources on the playback adapter. A paused RTX 3080 Ti test measured changes in 6,644 of the 20,566 sampled pixels after enabling NR at the same timestamp and output size.

## Static themes and icon packs (3.7)

Open **Settings → Appearance** to create a copy of an installed theme or select light and dark themes. Export a copy as an installable ZIP with exactly two root files, `plugin.opplugin.json` and `plugin.optheme`. The first contains the [SDK manifest](../../crates/openplayer-plugin-sdk/src/manifest.rs).

```json
{
  "apiVersion": 3, "runtime": "theme", "ai": {"supported": false},
  "minimumHostVersion": "3.7.0", "version": "1.0.0",
  "id": "dev.example.slate", "name": {"en": "Slate", "zhCn": "岩灰"},
  "permissions": [], "actions": []
}
```

The second is a ZIP with UTF-8 `theme.json`, referenced artwork directly under `icons/` or `logos/` and optional `LICENSE` and `preview.webp`. No program, Skill, external fonts or network fetches run when applying a theme.

```json
{
  "schemaVersion": 1, "kind": "complete", "appearance": "dark",
  "colors": {"surface": "#151920", "text": "#edf3ff", "accent": "#6cd3e8"},
  "controls": {"radius": 10, "panelOpacity": 0.88},
  "icons": {"play": "icons/play.svg", "plugin:dev.example.notes:toolbar": "icons/pen.png"},
  "multicolor": ["plugin:dev.example.notes:toolbar"], "license": "MIT"
}
```

For a source project, place the manifest in `manifest.json` beside `theme.json`, `icons/`, `logos/` and any license notice. Run `cargo run --locked -p openplayer-plugin -- package <project> <output-directory>` from the workspace root. The CLI validates the project and builds the two-file package without a Rust guest or Skill.

Include both named files when using this example. A palette can omit artwork. Use `colors` for a palette only, `icons` for artwork only, `complete` or `mixed` for a combined design. The [theme types](../../crates/openplayer-plugin-sdk/src/theme.rs) define the exact color tokens and metric ranges. Colors accept #RGB, #RRGGBB and #RRGGBBAA. A separate icon pack takes precedence over the same slots in the active theme. For plugin buttons the host looks up `plugin:<id>:toolbar`, then `plugin:<id>:icon`, then the plugin's 24×24 SVG path or built-in fallback. List slots with MCP `theme_list`. The host tints alpha masks except for keys in `multicolor`. Global plugin panel opacity applies unless a plugin declares its own value.

Use SVG, PNG or WebP. Keep ordinary SVG files within 512 KiB and logo SVG files within 2 MiB. Raster assets are limited to 4 MiB each and 32 megapixels combined (32 × 1024² pixels). The host checks file contents, XML structure, local references, cycles and drawing complexity before rendering. Script, external URLs, DTD and nested images are rejected. Keep the theme description within 256 KiB, the payload within 16 MiB compressed, 64 MiB expanded and 512 resource files. See [the validator](../../crates/openplayer-plugin-runtime/src/theme.rs) and [SVG checks](../../crates/openplayer-plugin-runtime/src/theme/vector.rs). Respect the original asset licenses when sharing.

Use the existing `Widget::ColorPicker { rgb }` in a guest form for the native color picker. A completed gesture returns a six-digit hex value with a leading #. No permission is needed for the widget. Publish static themes in catalog v5 with a matching `.optheme` asset and verified digest. Catalog v4 remains available to 3.6 hosts.
