# Read playback diagnostics from a plugin

**Development preview for 4.4.0.** The [Frame delivery sample](../../crates/openplayer-plugin-sdk/examples/frame-sample/) uses Rust SDK 3.11 and manifest API 3. Its button works in a local Wasm view on Windows, Linux and Mac. Check the active distribution's plugin support before installing.

## Build and try the sample

Install the Rust target `wasm32-unknown-unknown` and run from the repository root.

```sh
rtk proxy cargo build --locked --release --target wasm32-unknown-unknown -p openplayer-plugin-sdk --features diagnostics --example frame_sample
```

Place a copy of `target/wasm32-unknown-unknown/release/examples/frame_sample.wasm` named **frame-sample.wasm** next to [frame-sample.opplugin.json](../../crates/openplayer-plugin-sdk/examples/frame-sample/frame-sample.opplugin.json) in a separate local plugin folder. Follow the [installation guide](native-sdk.md#build-and-install-a-plugin). Approve **nativeView** and **playbackRead**. Begin normal, non-private video playback. Enable the plugin, open its view and choose **Check frame rate**. Try again after a second if it shows a waiting message.

To build your own button, return `ViewCommand::ReadDiagnostics {}` from a `ViewEvent::Click` handler. The command takes no arguments. Parse `ViewEvent::Completed { text }` as [PlaybackDiagnostics](../../crates/openplayer-plugin-sdk/src/diagnostics.rs). The [sample implementation](../../crates/openplayer-plugin-sdk/examples/frame-sample/guest.rs) handles incomplete readings. Do not trigger a second command from a completion event. The host rejects automatic reads on opening the view, requests without both grants and access during private playback. Discard pending data on cancellation, permission changes, a new media generation or view closure.

## Interpret the snapshot

The player shares one low-frequency sampler across the monitor, approved readers and the separate `player_diagnostics` control tool. The sample needs no AI control or network access. A first click during playback can wait about 950 ms off the drawing thread while the sampler starts. Further requests reuse the latest reading. External demand expires after 2.6 seconds without a request. While seeking, keep the last value dimmed when `sampling` is true. Empty fields are valid. In particular, `null` means unavailable and zero is a measured count.

| Fields | How to read them |
| --- | --- |
| `mediaGeneration`, `sampling`, `ageMs` | Use the generation to discard old results. Age is the elapsed time since the accepted measurement. |
| `sourceFps`, `videoBitrateBps`, `audioBitrateBps` | Source frames per second and bitrates in bits per second. Rates can be absent for a stream. |
| `decoder`, `renderer` | Active decoder and presentation path where available. |
| `decoderDroppedFrames`, `droppedFrames` | The decoder and mpv output track their own drops. Do not add these to UI overwrites. |
| `submissions.fps`, `intervals`, `spanMs`, `p95Ms`, `p99Ms` | Successful original-frame handoffs over the recent two-second window, bounded to 512 samples. A high P99 can reveal occasional long gaps even at a good average rate. |
| `submissions.handoffs`, `generated`, `repeats`, `overwritten` | Counts over continuous observation of one timeline. A newer frame can replace an unconsumed frame. Some paths expose only a subset of these counts. |

The OS compositor and screen may present a different cadence. Use an independent screen measurement to claim a visible frame rate. A snapshot includes no filename, URL, pixel data, credentials or process handle. See the [measurement notes](../../tools/benchmarks/4.4.0.md) for measured costs and test coverage.
