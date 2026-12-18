# Media Library 3.1 assistant tools

The independent [Media Library package](https://github.com/AreChen/openplayer-plugins/tree/main/native/media-library) requires OpenPlayer 3.1.0 and API 3. Enable the plugin and turn on AI access. Discover the installed declarations with `plugin_list`. Every capability has the form `library.<tool>`. The 3.1 scan and search capabilities use version 2.0.0. The other capabilities use 1.0.0. Use the live schema and check the installed version before calling.

A client can use a discovered name such as `plugin_media_library_search` or use `plugin_call` with the following arguments.

~~~json
{
  "plugin": "dev.openplayer.media.library",
  "tool": "search",
  "input": { "query": "North", "season": 1, "offset": 0, "limit": 10 }
}
~~~

A list response contains `items`, `total` and `nextOffset`. The maximum page size is 20. Use the same filters and set `offset` to the previous `nextOffset`. Stop on an empty page, a stalled cursor or the end of the result set. Catalog IDs, show groups, source IDs, remote folders and host file IDs have distinct scopes. Replace all example IDs with returned values.

## Operations

Every tool requires `nativeView`, `mediaList`, `storage` and `playbackRead`. The last column lists additional grants.

| Tool | Example input | Result or effect | Additional grants |
|---|---|---|---|
| `sources` | `{}` | Saved accounts and indexed libraries. A child library has an `account`. | |
| `scan` | `{"folder":"D:\\Shows","category":"course"}` | Recursively indexes an approved absolute directory. Returns a source ID and totals. The old offset and limit inputs do not restrict the scan. | `browserSelection` |
| `remote` | `{"source":"s1","parent":"r1"}` | Pages an account folder. Omit the parent to browse the root. | `network` |
| `create` | `{"source":"s1","parent":"r1","label":"Shows"}` | Indexes a selected remote folder. Omitting the parent selects the whole root. | `network` |
| `refresh` | `{"source":"s2"}` | Refreshes an existing source, local or remote. | `network` |
| `list` | `{"source":"s2","limit":1}` | Flat records. Optional section values include `favorites`, `continue`, `maintenance` and `collection`. | |
| `search` | `{"query":"North","season":1}` | Finds records in the local index. Use an empty query for all visible entries. | |
| `episodes` | `{"group":"g1","season":0}` | Episodes in order, including specials in season zero. | |
| `details` | `{"id":"m1"}` | Visible metadata, position and duration in milliseconds. Eligible local files also have `mediaId`. | |
| `unmatched` | `{"source":"s2"}` | Unmatched entries, excluding courses. | |
| `candidates` | `{"id":"m1","text":"North"}` | Up to 20 TMDB candidates for the indexed or replacement title. | `network` |
| `match` | `{"id":"m1","tmdb":45,"series":true}` | Applies a movie or show ID using known season and episode numbers. | `network` |
| `auto` | `{"source":"s2","id":"m1"}` | Tries reliable matches. Omit `id` to process the library. A completed job may match zero records. | `network` |
| `annotate` | `{"id":"m1","title":"Port","summary":"The ship returns."}` | Writes AI metadata for an unprotected item. | |
| `update` | `{"id":"m1","title":"Port","summary":"The ship returns.","series":"North","season":1,"episode":2}` | Applies a requested manual correction. Supply complete values. Omitted season and episode clear the numbers. | |
| `collections` | `{"source":"s2"}` | Lists groups. Use `list` with `{"section":"collection","group":"c1"}` to get members. | |
| `collection` | `{"name":"Weekend","items":["m1"],"remove":false}` | Adds or removes 1–100 IDs in a named custom collection. | |
| `favorite` | `{"id":"m1","value":true}` | May change a remote favorite if Jellyfin sync is enabled. | `network` |
| `progress` | `{"id":"m1","watched":true,"season":false}` | Marks an item or season. Clearing watched status may reset a completed position. | |
| `tasks` | `{}` | Lists active job IDs, progress percentages and paused states. | |
| `task` | `{"id":"scan","command":"pause"}` | Requests `pause`, `resume` or `cancel`. Check the outcome. | |
| `play` | `{"id":"m1","restart":false}` | Selects a playable item. Verify active playback with `player_state`. | `browserSelection`, `openStream`, `network` |

The [guest](https://github.com/AreChen/openplayer-plugins/blob/main/native/media-library/src/tools.rs) converts validated fields to [catalog requests](../../crates/openplayer-plugin-sdk/src/catalog.rs). The [host output adapter](../../apps/desktop/native/src/player/player_view/plugins/views/library/tools.rs) emits only the fields declared for that tool. Keep full pages, preferences, server addresses, credentials, media locations and signed URLs out of results. Set credentials through the native interface. Disable private-session tool access and recheck grants on cancellation or revocation.

## Recoverable annotation batches

1. Select one library. Use `list` or `episodes` to preview a single item. Explain which titles, subtitles, images or recordings will reach the assistant. Obtain consent for each requested content type. An external assistant may send content to a cloud service.
2. For local files, match the optional `details.mediaId` to `media_scan.items[].id` under an approved `media_roots` folder. A catalog item ID cannot stand in for the host file ID. Skip extraction if that match is unavailable. Never infer a file path from a title.
3. Page through `subtitle_tracks` and `subtitle_read` results as appropriate. Use `frame_read` at approved timestamps only. Its default JPEG size is 640 × 360 and the default aggregate budget is 2 MiB for at most eight frames. Report missing or truncated material and preserve spoiler settings.
4. Preview the title and summary. After approval, save one `annotate` operation per item. Titles allow 384 UTF-8 bytes and summaries allow 1800. Keep explicit corrections separate from generated notes. Read the result back. Higher-priority local or TMDB data may remain visible.
5. After interruption inspect `tasks` and query saved results again. Skip `manual`, `summarized` and `unavailable` entries. Restart a shrinking filter at offset zero after changes. Never continue after a permission failure or use a different provider without authorization.
