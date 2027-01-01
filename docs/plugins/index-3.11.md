# Plugin-owned document indexes · SDK 3.11 draft

Development target for **OpenPlayer 4.4.0** on **Linux, Mac and Windows**. The [released SDK guide](native-sdk.md) covers 4.3.0. This draft tracks the [3.11 plan](sdk-3.11-plan.md) and the [independent glossary](../../tools/plugin-cli/examples/glossary/).

A glossary can store terms locally, search Chinese initials or accent-insensitive text and fetch one matching translation. The host keeps the database handle and selects the namespace from the enabled, approved package. Each package sees only its own records. A reference conveys no permission to read files, control playback or use a network.

## Try the glossary

1. In the source checkout, enable the Rust target `wasm32-unknown-unknown`. Build the example with the [plugin CLI](../../tools/plugin-cli/README.md) using the commands below. Testing doesn't install anything in your player.
2. To try the UI, install the built package in a disposable 4.4 profile, enable **Media glossary** and open its view. It requests **Native view** and **Storage**. AI, media and playback permissions are unnecessary.
3. Choose **Add sample terms**, then **Search terms** with an empty field. Open **Next page** or search for `gjz` and select **Keyframe** to see the translations. Close the view and reopen it to check persistence. **Remove samples** asks before clearing the example source.

~~~sh
cargo run --locked -p openplayer-plugin -- test tools/plugin-cli/examples/glossary
cargo build --locked --manifest-path tools/plugin-cli/examples/glossary/Cargo.toml --release --target wasm32-unknown-unknown
~~~

To exercise the [host integration test](../../apps/desktop/native/src/player/player_view/plugins/views/index/tests.rs) with the actual Wasm, point `OPENPLAYER_GLOSSARY_WASM` to the absolute path of `openplayer_glossary.wasm` in the example's `target/wasm32-unknown-unknown/release` directory. A custom Cargo target directory changes this path. With the desktop build prerequisites installed, run the following from the checkout root.

~~~sh
cargo test --locked -p openplayer-desktop --lib independent_wasm_glossary_indexes_without_media_permissions -- --ignored
~~~

## Implement a view

Use SDK **3.11.0** with the optional `index` feature. The [example manifest](../../tools/plugin-cli/examples/glossary/manifest.json) uses API 3, `runtime: "wasm"`, `nativeView` and `storage`. Both the package and its view declare `minimumHostVersion` of at least `4.4.0`. Enable `confirm-button` to add the example's native confirmation prompt. Existing API 2 and API 3 guests don't need either feature.

Return one [IndexRequest](../../crates/openplayer-plugin-sdk/src/index.rs) as a `ViewCommand::Index`. A query may run on `Open`. All four requests may run on `Click`. The host rejects commands on tool calls, playback events and completion callbacks. Do not combine a request with a preference save.

~~~rust
use openplayer_plugin_sdk::{IndexQuery, IndexRequest, IndexSort, ViewCommand};

fn first_page(text: &str) -> ViewCommand {
    ViewCommand::Index {
        request: Box::new(IndexRequest::Query {
            collection: "glossary".into(),
            query: IndexQuery {
                source: Some("sample".into()),
                text: text.into(),
                sort: IndexSort::Title,
                limit: 3,
                ..Default::default()
            },
        }),
    }
}
~~~

Parse `ViewEvent::Completed { text }` with `serde_json::from_str::<IndexResult>(&text)`. Keep the cursor in ephemeral view state. Render a retry action for `Failed` or `Cancelled` and wait for a new user gesture. The host omits file paths and raw storage errors.

| Request | Successful result |
| --- | --- |
| `Patch` | `Updated { revision }`. Replace full documents and remove IDs within one source in one transaction. No repeated IDs, including across the two lists. |
| `ClearSource` | `Updated { revision }`. Remove one source in one collection. Confirm with the user before issuing a destructive operation. |
| `Query` | `Page { revision, items, cursor, stale }`. Each hit contains `source`, `id`, `title` and `order`. No document text or tags are returned in the page. |
| `Get` | `Record { record }`. Resolve one collection, source and ID under the current grant. The optional document is absent after removal. |

**Searching.** The [desktop adapter](../../apps/desktop/native/src/player/player_view/plugins/views/index.rs) uses the [shared matcher](../../apps/desktop/native/src/player/search.rs) over title, text and tags. An optional source filter and one exact tag narrow results. The [ordering key](../../crates/openplayer-catalog/src/order.rs) uses descending user-supplied `order` for `Newest`, then title, ID and source. `Title` skips the rank. Titles compare by string value.

**Paging.** Send each opaque cursor back with exactly the same query and page size. A missing cursor marks the last page. A stale page carries no results. Discard stale cursors and restart from page one on the next user action. A revision change, even in another collection of the same package, can invalidate the cursor.

**Limits.** Each package has up to 100,000 records and 64 MiB of logical data across all collections. On-disk indexes, database pages and other overhead are additional. A patch accepts 1–256 mutations. A page accepts 1–100 hits and defaults to 20. Strings are measured in UTF-8 bytes. Collection and source keys allow 64 bytes each and record IDs 128. Use opaque keys without path separators, colons, control characters or edge whitespace. Titles allow 512 bytes, text 4,096, tags 16 × 64, search terms 256 and cursors 2,048. The runtime's existing 2 MiB serialized response limit still applies.

## Ownership and lifetime

- The [runtime](../../crates/openplayer-plugin-runtime/src/views.rs) checks the API, package, view and permissions. The desktop rechecks consent and the active registry for every request, including detail reads. Changing the package ID creates a separate namespace.
- One background operation can hold the package's index at a time. Switching media, changing privacy, revoking approval or closing a view cancels pending work. The host checks cancellation before committing and suppresses late responses. Cancellation cannot undo a transaction already committed. Failed or cancelled work is never replayed automatically.
- Private playback allows reading existing records. Writes, including clearing a source, are blocked while activity is private. Closing the view preserves stored data. Explicit uninstall offers keeping or deleting the index.
- [Storage](../../crates/openplayer-storage/src/index.rs) commits records, derived order keys and the revision together. With intact records, an unavailable derived index falls back to a record scan. A later authorized update can rebuild the derived data. Media-library offset queries remain separate.

## Verification scope

On Windows, the plugin CLI built the guest and validated its manifest. The desktop test ran the compiled Wasm from temporary directories under two package IDs, searched for `gjz`, resolved **Keyframe** and checked both pages. Reopening the view with empty state restored the terms. Clearing one package left the other intact. The host rejected the same guest with missing storage permission or an older package minimum. Separate tests covered cancellation, stale cursors, private access and per-package cleanup. The tests use synthetic data and exercise no native windows or signed store packages. Linux and Mac packaged app checks remain separate.
