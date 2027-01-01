# Shared media menus in SDK 3.12

Starting in OpenPlayer **4.5.0** on Windows, Linux and Mac, a Wasm plugin can offer the same localized action in both the media browser and the playlist. When the user clicks an approved action, it receives the selected paths in display order. The host draws the menu from the manifest, so opening it never calls the guest or queries files. Nothing is registered in Explorer, Finder or Linux file managers.

## Declare a menu

Enable the Rust SDK feature `media-menu` when compiling the guest. Use API 3 with `runtime: "wasm"`. Set the package and each contributed view's `minimumHostVersion` to at least `4.5.0`. Request `nativeView` and the new `mediaSelection` grant. Reference existing `openView` actions in one `panelContributions` entry.

```json
{
  "slot": "mediaMenu",
  "actions": ["summary"]
}
```

The [complete manifest](../../crates/openplayer-plugin-sdk/examples/selection-summary/selection-summary.opplugin.json) and [guest](../../crates/openplayer-plugin-sdk/examples/selection-summary/guest.rs) count file types locally. The plugin has no storage, network, file handles or AI tools. The same contract works under an unrelated package ID.

## Handle a selection

Expect `ViewEvent::MediaSelection { selection }` as the first event. Its wire format is shown below.

```json
{
  "type": "mediaSelection",
  "selection": {
    "origin": "playlist",
    "paths": ["/example/episode-02.mkv", "/example/episode-01.mp4"]
  }
}
```

- `origin` is `browser` or `playlist`. A repeated playlist entry keeps its place. Select one to 128 local media items with at most 65,536 UTF-8 bytes of paths in total. The whole selection must qualify. Streams, UNC paths, folders, history entries and non-UTF-8 selections are excluded.
- Only an enabled package with current approval can receive a selection. The click must still belong to the open popup. Host and runtime check the final action against the manifest, including after a guest redirects a command. A selection event can render a view. Commands and preference writes require another user gesture. AI tools cannot claim this grant.
- Private playback and private queues hide these commands. Changing privacy or revoking approval invalidates pending handoffs. Closing or replacing the view discards its session. Already delivered strings cannot be recalled. Treat file paths as sensitive and avoid copying them into state, logs or preferences. No directory listing, file contents, or access to the rest of the queue is included.
- Existing API 2 and 3 `browserMedia` and `browserFolder` actions retain the single-item `BrowserOpen` event. Their `browserSelection` grant does not unlock playlist access. Keep the previous package for older hosts. Rust guests with exhaustive enum matches can leave the feature disabled.

## Build and verify

From the player checkout with the Rust `wasm32-unknown-unknown` target installed, run

```sh
rtk proxy cargo build --locked --release --target wasm32-unknown-unknown -p openplayer-plugin-sdk --features media-menu --example selection_summary
rtk proxy cargo test --locked -p openplayer-plugin-sdk --features media-menu --test media_menu
rtk proxy cargo test --locked -p openplayer-plugin-runtime --test media_menu -- --include-ignored
```

The runtime test uses an isolated temporary registry. Set `OPENPLAYER_SELECTION_WASM` for a custom build directory. To try the example, copy the manifest and the resulting `selection_summary.wasm` into a separate test plugin folder and rename the binary to `selection-summary.wasm`. Rescan plugins, review both grants and enable Selection summary. Right-click selected local files in each list and choose **Count selected files by type**. Verify that disabling the plugin, entering private playback or selecting a stream removes the action. The SDK and runtime fixtures exercise synthetic paths only. Run the UI checks separately on each target platform.
