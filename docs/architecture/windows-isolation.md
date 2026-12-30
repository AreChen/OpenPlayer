# Windows media isolation in 4.0

[简体中文](windows-isolation.zh-CN.md) · [Architecture](README.md) · [Regression checks](regression-checks.md#untrusted-media)

By default, opening a local video with OpenPlayer on Windows starts restricted workers as needed. The main process keeps the user interface, permissions, preferences, playback history, plugin registry and MCP. There is no full-file scan before playback. A file can still crash a decoder. If the playback worker stops, reopen the file to start a fresh worker. Failure to initialize the restricted playback path leaves the local file closed.

## Choosing local media access

Windows shows a one-time notice when starting in the default **Sandbox** mode. Acknowledging it leaves the protection enabled. Open **Settings → Playback → Media security** to change local media access. Confirming **Full access** restarts the current player automatically. An active recording, export or installation can delay the restart. Other windows keep their current policy. Switch back to Sandbox and restart to restore the restriction. The new player receives the local queue, playback position and pause state through a private pipe. The handoff does not write paths to disk, send stream addresses or grant permissions. Network and plugin sessions must be reopened.

**Full access** requires explicit confirmation. It removes AppContainer restrictions for the four worker roles below, including the external encoder. These processes can read and modify files and use the network with ordinary user permissions. Only use this mode with trusted media, tools and providers. Separate processes, job limits, handle selection, timeouts and plugin authorization remain in effect. The choice persists in the local profile, including during private playback. The plugin SDK and MCP cannot change it. A missing or unknown value selects Sandbox.

## Which process does what?

| Task | Data crossing the boundary |
| --- | --- |
| Browser and timeline previews, local media properties | A read-only file handle goes to a preview worker. The host chooses the pixel dimensions and reads a bounded reply. Reusable preview slots discard their mpv context and input on return. Windows keeps the most recently returned process warm for five seconds and up to three additional processes for one second. |
| Playback and local plugin video views | The host opens the selected file and approved or auto-matched sidecar tracks. The worker exposes these to mpv as session-local streams. D3D11 video is rendered to a shared texture. On the normal path the host uses a GPU copy for presentation. |
| Screenshots, recordings, exports and caption audio | The playback worker handles the original screenshot and stream recording. Extraction of local PCM and transcoding use separate workers. External FFmpeg receives the input as a seekable file descriptor. File-based output grants cover a new working file and are revoked before publishing. |
| Native video enhancement | Approved provider modules are verified at load in an effects process. NR and interpolation can share a pipeline there. The decoder and the effects process use the same GPU texture. Windows composes the output with the player controls. Output capture needs the provider's output-frame capability. |

In Sandbox mode, the [broker](../../crates/openplayer-isolation/src/lib.rs) starts the same executable with one AppContainer identity per role, no added network capabilities, a handle allowlist and a job limited to one process. The child and broker check the token. A job closes with its owner. Watchdogs bound synchronous control transactions. Role-specific read/execute grants on player and effects images allow subsequent launches. The source file needs no access-control change. Separate invocations of one role share its AppContainer profile. Playback can reuse its process across tracks and queued files.

## Releasing decoder buffers

The D3D11 worker observes source and seek events in the existing mpv event batch. Receiving a new shared target after a resize also schedules cleanup. The 900 ms settling interval starts at the first successful draw following the event, so even a long seek leaves the first frame free of cleanup. Further changes restart the interval. During playback at least three seconds separate trims. For a paused seek, the host sends one final idle notification when its polling loop stops. This retires pending work without keeping a timer alive.

The decoder releases the shared texture mutex and replies to the host before clearing and flushing its own immediate context and calling [IDXGIDevice3::Trim](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nf-dxgi1_3-idxgidevice3-trim). It keeps live textures, codec references and the effects device intact. The driver decides how much memory to return. No process working set is forcibly evicted. IPC still carries handles and control data, with no additional file or network access.

## Verifying the policy

Windows checks resource access using [AppContainer tokens and access controls](https://learn.microsoft.com/en-us/windows/win32/secauthz/implementing-an-appcontainer). The [permission tests](regression-checks.md#playback-checks) launch all four roles with the player's worker launcher using disposable files and a loopback listener.

In a private user temp directory, a sandboxed worker can read the supplied handle. Attempts to reopen the input by name, access an adjacent file or create a new file should fail. Playback and export workers may open the output for writing only during the grant. In full access mode, the supplied handle stays read-only while the worker can open paths with ordinary user permissions. Loopback results describe only the local test endpoint.

## Scope and limits

- Network playback, authenticated loopback relays, Windows Explorer handlers, third-party services, AI model execution and application updates have separate paths. [Linux uses bubblewrap](README.md#linux-media-isolation) for a smaller set of operations. See [macOS isolation](macos-isolation.md) for its separate policy.
- This limits what a media worker can reach. It does not inspect a file for malware or protect against every driver, OS, broker or plugin fault. GPU resources, system services and AppContainer-accessible locations remain available. The host still processes metadata, subtitles, cached artwork and UI messages.
- Only enable trusted plugins. Provider approval is still required. The sandbox may prevent third-party DLLs from reading arbitrary folders, accessing the internet or starting helper programs. Install optional vendor files in the appropriate runtime directory.
- Keep Windows, GPU drivers, the player and any external FFmpeg up to date. For reports involving untrusted samples, follow the [offline VM procedure](regression-checks.md#untrusted-media). Never treat a successful playback as a safety verdict.

See the [4.0.0 measurements](../../tools/benchmarks/windows-4.0.0.md) and the [benchmark instructions](../../tools/benchmarks/README.md#playback) for how to include the child processes in a comparison.
