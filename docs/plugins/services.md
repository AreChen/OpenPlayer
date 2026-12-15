# Service plugins in SDK 2.3

Service plugins run on Windows x64. They use API 2, a separate executable and a line-oriented protocol. They do not provide an OS security sandbox. Only enable executables and model runtimes you trust. The host checks permissions before passing data, but an executable has the current user's OS access.

## Build a clock

Run these commands from a checkout in PowerShell. Use fresh output directories.

~~~powershell
cargo build --locked -p openplayer-plugin
$cli = 'target/debug/openplayer-plugin.exe'
& $cli new-service example.service clock
& $cli package clock out
& $cli check out/example.service.opplugin.json
~~~

The generated project declares `runtime: "service"`, permissions `service` and `playbackRead`, and one `openService` action with `minimumHostVersion: "2.3.0"`. Place the manifest and executable together under the plugin directory, rescan, approve the package and invoke its action. The clock returns the current position in milliseconds. Checking a package validates it without executing the worker.

## Protocol

Use [service::serve](../../crates/openplayer-plugin-sdk/src/service.rs). The host writes a UTF-8 JSON request per line to stdin and reads one reply with the same ID on stdout. Use protocol 1. Each line including its newline is limited to 2 MiB for requests and 128 KiB for replies. Keep stdout exclusive to the protocol. Never log requests, credentials or media.

A worker has at most one outstanding request. The player stops waiting after 60 seconds. It closes the process and its child processes on cancellation. A one-shot action returns a message. Invoking it again while running cancels it. Packages declaring `subtitleWrite` use the subtitle studio instead. The studio keeps the process alive while the session runs.

| Permission | Data or action |
| --- | --- |
| service | Start the approved executable. |
| playbackRead | Playback time in milliseconds. |
| mediaInfo | Duration, dimensions and selected track IDs. |
| audioRead | Mono signed 16-bit little-endian PCM at 16 kHz encoded as hexadecimal. |
| subtitleRead | Input cues with startMs, endMs and text. |
| subtitleWrite | Return up to 128 cues with text and optional translation. Times are absolute milliseconds. |
| network | Receive an optional credential for translation requests. |
| export | Let the user export processed cues through the host outside private playback. |

## Optional Windows subtitle packages

Build and distribute the [official worker and its installers](https://github.com/AreChen/openplayer-plugins/tree/main/native/ai-subtitles) from the plugin repository. The player build does not depend on those artifacts.

- **Text** installs just the manifest and worker. It can translate existing text tracks without a local recognition engine.
- **Offline** includes Text, [whisper.cpp b5907](https://github.com/ggml-org/whisper.cpp/releases/tag/b5907), the multilingual Tiny Q5_1 weights, both licenses and app-local runtime DLLs. Recognition can run offline. Translation requires a configured Responses server.

Restart or rescan plugins and enable AI Subtitles. Installed services are disabled by default. OpenPlayer checks the approved digest again on launch. Additional models belong in `storage/speech/ggml-*.bin`, CPU runtime files in `storage/speech/cpu` and CUDA runtime files in `storage/speech/cuda`. The original test build's speech directory remains readable.

The setup form starts with empty fields. Enter a base URL or a full URL ending in `/responses` and a model ID. A key is optional. **Save on device** saves the URL and model in player preferences. Since 2.3.1 the host keeps saved keys in Windows Credential Manager, scoped by player profile, plugin ID, repository and endpoint. A changed URL requires a new key. Changing the model alone retains the key. Updating a plugin still requires approval of the new executable.

Private playback offers **Apply this session**. Only an explicit **Save on device** persists the connection, without copying private playback settings. **Edit → Forget key** keeps the address and model. **Reset service** clears both and deletes the Windows credential after confirmation. Local recognition with translation off sends no connection options to the worker.

The official worker calls `POST <base>/responses` with model, input, stream false and store false. Choose HTTPS or an HTTP loopback service. Changing the endpoint clears the session key. The host reads local audio in short sections and stages temporary PCM during extraction. Translation only sends text and translation instructions. External UTF-8 SRT files can be read ahead. Embedded text is obtained from mpv as playback advances. Export covers processed cues, not an offline pass over the entire film.
