# Service plugins in OpenPlayer 3.6

Service plugins run on Windows x64, Linux and macOS (x64 or ARM64). They use API 2 or 3, a separate executable and a line-oriented protocol. They do not provide an OS security sandbox. Only enable executables and model runtimes you trust. The host checks permissions before passing data, but an executable has the current user's OS access.

## Platform variants

A service without a platform declaration defaults to Windows x64. For a multi-platform service, declare each supported target in `platforms`. Keep the same manifest and Skill across builds. Catalog v4 uses `module` for the Windows `<stem>.exe` and `serviceModules` for a map from each declared Unix target to an asset with `name`, `size` and `digest`. For example, `linux-x64` selects `<stem>.linux-x64`. Keep each standalone executable below 16 MiB. Package a single executable per archive as `plugin.exe` or `plugin.<platform>` together with the manifest and declared Skill. The host checks PE, ELF or Mach-O architecture before activation and rechecks the approved digest when starting the service. Unix service files run from a temporary directory with mode 0700.

## Build a clock

Run these commands from a checkout in PowerShell. Use fresh output directories.

~~~powershell
cargo build --locked -p openplayer-plugin
$cli = 'target/debug/openplayer-plugin.exe'
& $cli new-service example.service clock
& $cli package clock out
& $cli check out/example.service.opplugin.json
~~~

The CLI builds services for its host platform and declares that target in the generated manifest. Build and validate the service on each platform before expanding the list. The generated project declares `runtime: "service"`, permissions `service` and `playbackRead`, and one `openService` action with `minimumHostVersion: "2.3.0"`. Place the manifest and executable together under the plugin directory, rescan, approve the package and invoke its action. The clock returns the current position in milliseconds. Checking a package validates it without executing the worker.

## Protocol

Use [service::serve](../../crates/openplayer-plugin-sdk/src/service.rs). The host writes a UTF-8 JSON request per line to stdin and reads one final reply with the same ID on stdout. Use protocol 1. Each line including its newline is limited to 2 MiB for requests and 128 KiB for replies. Keep stdout exclusive to the protocol. Never log requests, credentials or media.

Use `service::serve_streaming` for incremental subtitles. When the host sets `options.streamCues` to `"1"`, the emitter flushes up to 512 progress frames per request. Each frame carries the request ID and one complete cue in `progress`. A snapshot replaces the earlier cue at the same start time. Return a final reply in all cases. Older hosts receive only the final reply. Progress requires `subtitleWrite` and uses the same timing, size and request ID checks.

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

## Windows subtitle setup

Discover installs the [official worker and manifest](https://github.com/AreChen/openplayer-plugins/tree/main/native/ai-subtitles) from the plugin release. The standalone `.opplugin` archive contains the same files and can be dropped into the player for review. Installing or updating the plugin leaves all speech assets alone. Enable the service and approve the executable before starting a session.

Translation of an existing text track needs no speech downloads. For speech recognition, download a model separately. Windows also requires the selected CPU or CUDA runtime. The Linux and macOS workers embed whisper.cpp. They offer CPU recognition and macOS additionally offers Metal. Use temporary translation credentials on Unix. Choosing a GPU alone does not start a download. With **Original only**, the service can run offline after setup.

| Component | Windows x64 download | Directory under storage/speech |
| --- | --- | --- |
| CPU | 8.7 MiB | cpu-b5907 |
| CUDA 12.4 | 702 MiB, shared by all compatible GPUs | cuda-b5907 |
| Whisper model | Size shown before each download | ggml-*.bin |

The host checks each [whisper.cpp b5907](https://github.com/ggml-org/whisper.cpp/releases/tag/b5907) archive against its expected size and SHA-256, extracts only the required binaries to staging and moves the completed directory into place. Existing CPU, CUDA and custom model files remain usable. The host resolves the device UUID to the CUDA ordinal for each session. The worker reuses the selected model across speech requests. Explicit downloads persist even during private playback. If the Microsoft Visual C++ runtime is missing, follow the link in the panel and refresh after installation.

The setup form starts with empty fields. Enter a base URL or a full URL ending in `/responses` and a model ID. A key is optional. **Save on device** saves the URL and model in player preferences. Since 2.3.1 the host keeps saved keys in Windows Credential Manager, scoped by player profile, plugin ID, repository and endpoint. A changed URL requires a new key. Changing the model alone retains the key. Updating a plugin still requires approval of the new executable.

The playback popup offers start, stop, source, language, model and target controls. Without a selected subtitle track it suggests local speech recognition. A session only starts on request. Auto detection reads the selected audio track in six-second windows. The official worker splits sustained quiet gaps and detects language per phrase. A continuous musical backing can obscure boundaries. It reports a comma-separated list of detected codes when a window spans several languages. Other audio tracks are not mixed in. The official plugin supports separate speech and text workers. Only the text worker gets connection options and credentials. While waiting for translation the player displays the transcript. If translation fails, check the connection and restart subtitles.

Large assets use up to four parallel HTTP ranges with a single-stream fallback. Downloads share one progress counter and must pass a full-file SHA-256 check before installation. Removing the last speech service offers to delete known runtime and model files from the profile's speech directory. The host skips reparse points, unrecognized files, modified files and manual CUDA directories. Identical copies at official paths are treated as official assets. Keep downloads if another tool uses those files. Reset credentials separately before removal.

**Download more models** shows the size of each available model including Large v3 Turbo and Large v3. Automatic language detection uses Whisper on the audio. The worker can return a `language:<code>` status through the API 2 message field. For a fixed source language use a Whisper code. For translation, choose a preset or enter a language name understood by the configured service.

Run the Windows studio probe with a directory containing the archive named `test.opplugin` and `-DownloadSpeech` to test a fresh CPU setup. Add `-SpeechGpu 1` for a CUDA-only setup on the second GPU. Both tests verify local import, approval, separate runtime and Tiny downloads, the playback popup, an original caption followed by a delayed loopback translation, and removal of the test downloads. Pass `-SpeechArchive <zip>` to reuse an upstream archive in the test build. Its size and SHA-256 must match the selected runtime. Without `-DownloadSpeech` the GPU probe expects a preinstalled runtime and Large v3 Turbo Q5 in the fixture.

Settings persist during private playback. **Apply this session** affects only the connection. **Save on device** persists it separately from playback history. On platforms without a credential vault, save the endpoint and model without a key or apply the key for this session only. **Edit → Forget key** keeps the address and model. **Reset service** clears both and deletes the Windows credential after confirmation. Local recognition with translation off sends no connection options to the worker.

The official worker calls `POST <base>/responses` with storage disabled. When the host accepts incremental cues, the worker requests streaming and displays [Responses text deltas](https://developers.openai.com/api/docs/guides/streaming-responses) as they arrive. It accepts ordinary JSON and can retry without streaming when the provider rejects the stream parameter. Choose HTTPS or an HTTP loopback service. Changing the endpoint clears the session key. The host reads local audio in short sections and stages temporary PCM during extraction. Translation only sends text and translation instructions. External UTF-8 SRT files can be read ahead. Embedded text is obtained from mpv as playback advances. Export covers processed cues.

### Presentation and plugin composition

The host owns subtitle styling. A service with `subtitleWrite` supplies plain timed text. A separate extension with `subtitleStyle` edits the shared host style. Video captions use the same font, size, scale, letter spacing, color, border, shadow and position as the track editor. Bilingual speech and plain text translations use a single block with the original above the translation. Line spacing adjusts the natural line advance at the selected subtitle scale. Negative values bring the lines closer. The host escapes external text before constructing libass events. Authored ASS and SSA tracks retain their native effects. The 3.0 host applies [individual style edits](native-sdk.md#subtitle-style-commands) and lets inline tags take precedence. Audio-only playback uses a GPUI fallback.

The playback clock gates each cue from its start up to its exclusive end. During speech recognition the embedded track stays hidden, including gaps. The host restores its previous visibility on stop. Seeking and repeating a single file keep the worker and reuse completed intervals during that session. Switching media or privacy mode clears those cues.

## Alternate text and plugin settings

An updated host sends `presentationV1=1` in the options map. When requested, a worker can include `presentation` in each progress or final cue. This object has two plain strings, `text` and `translation`, each limited to 8192 bytes. Its timing is inherited from the original cue. Keep the original pair unchanged. Hosts can switch display and export between the two pairs during playback without reprocessing audio. Omit the object for older hosts. If absent, the host uses the original pair.

The package manifest declares the toggle using the `presentation` binding. Services can also declare ordinary `preference` settings with the `storage` permission. These arrive in `Request.options` under the `settings.` prefix. Never use that prefix for credentials. See [declarative settings](native-sdk.md#declarative-settings).
