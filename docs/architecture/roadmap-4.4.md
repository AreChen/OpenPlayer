# OpenPlayer 4.4.0 development plan

[简体中文](roadmap-4.4.zh-CN.md) · [4.x roadmap](roadmap.md) · [Architecture](README.md) · [SDK preview](../plugins/sdk-3.11-plan.md) · [Measurement plan](../../tools/benchmarks/4.4.0-plan.md)

**Local candidate.** [4.3.0](../releases/v4.3.0.md) remains public. The 4.4.0 tree includes the shared seek policy, a sampled monitor, Apple Silicon frame retention, persistent library pages and the [SDK 3.11 preview](../plugins/sdk-3.11-plan.md). See [candidate checks](../../tools/benchmarks/4.4.0.md) and [test release notes](../releases/v4.4.0.md) for measured coverage. The items below describe acceptance goals. Local MSIX and Flatpak trials do not establish availability in either store.

**Prioritize the [Windows and Linux store rollout](#6-windows-and-linux-store-rollout).** Start the Windows Store package and the Linux subsandbox trial in parallel at step 0. Track submissions and public availability separately. Continue the 4.x work on library startup, keyboard seeking, monitor overhead and reusable plugin capabilities.

## Sequence

| Step | Owners | First deliverable | Evidence for proceeding |
| --- | --- | --- | --- |
| 0. Establish a baseline | Desktop and benchmark tools | Input traces, playback samples, old packages and index fixtures for 4.3.0 | Observe input, frame submission and first-page reads separately |
| In parallel from step 0 | Windows and Linux packaging | Install MSIX and Flatpak privately and test isolated local playback | Update A to B through the same channel, preserve direct installs and verify localized screenshots |
| 1. Separate playback decisions | core, backend-mpv, desktop | Extract keyboard seek decisions and independently establish frame metrics | Replay current behavior and quantify sampling cost |
| 2. Open host operations | plugin-sdk, plugin-runtime, desktop | Verify generic dispatch with subtitle scaling and asynchronous screenshots | Equivalent grants produce equivalent results for official and independent packages |
| 3. Accelerate library access | catalog, storage, tasks, plugins | Connect persistent incremental indexing to the library and a glossary example | Reopen with bounded first-page reads and demonstrate recovery and rollback |
| 4. Validate the candidate | All three desktops and the official plugin repository | Finish migrating operations and repeat compatibility, performance and permission checks | Document coverage, gaps and trade-offs before finalizing release scope |

Steps 1 and 2 can proceed in parallel. Start macOS work and the Linux comparison once frame metrics are defined. Prototype index storage independently and use the grants and cancellation rules from step 2 for its public interface.

## 1. Preserve keyboard behavior while moving decisions into core

All three platforms use the [core policy](../../crates/openplayer-core/src/key_seek.rs). The [desktop adapter](../../apps/desktop/native/src/player/controller/key_seek.rs) owns timers and playback side effects. Compare against the 4.3 key sequences before tuning.

| Owner | Responsibility |
| --- | --- |
| [core](../../crates/openplayer-core/src/lib.rs) | Accept monotonic time, position, duration, key delta and completion feedback. Return a target, an exact, preview or coalescing decision, and the next deadline. Allow simulated-clock replay |
| [backend-mpv](../../crates/openplayer-backend-mpv/src/lib.rs) | Check seekability, translate decisions into mpv flags and relay completion and timing information |
| Desktop | Handle input and timers, recording, timeline and windows. Cancel stale timers and discard late responses when the file changes, playback stops or a new command takes over |

- Seek precisely on a single tap. Continue exact seeking when the decoder keeps up. Preview or coalesce only when it falls behind. Accumulate the target and issue one final exact seek if a preview is pending when input stops. Preserve both boundaries and pause state.
- Replay rapid reversals, late restarts, paused long-GOP video, file changes and non-seekable streams. Preserve existing audio, network, drag-end, plugin and MCP behavior.
- Compare hardware and software decoding with the [same key sequence](../../tools/benchmarks/4.3.0.md#repeated-keyboard-seeks). Report first response and final accurate frame separately. Check the final image against generated video with burned-in frame numbers and record mpv event timing separately.

## 2. Share official operations with independent plugins

The 4.3 [dispatcher](../../apps/desktop/native/src/player/player_view/plugins/automation.rs) mapped tools for seven official packages by ID. Extend API 3 tool declarations and host grants with verifiable contracts for operation names, versions, arguments, results, required permissions and platforms. Retain identity for grants, task ownership and data isolation.

1. Use independent and official packages to change subtitle scale and save a screenshot. Cover immediate changes, file writes and asynchronous tasks. Then migrate remaining operations including recording, segment export, IPTV, streams, video walls and AI subtitles.
2. Share the operation implementation across native controls, plugins and AI. Preserve each entry point's own authorization checks. Recheck before execution, side effects and delivery. Cancel affected work and discard late results after revocation, disablement, timeout or a media change.
3. Keep compatibility mappings for existing manifests, tool names and results. Exercise real legacy packages, API 2/3 fixtures and unrelated IDs with accepted, denied, canceled and unsupported requests before retiring each special case. Release plugins independently.

See the [SDK proposal](../plugins/sdk-3.11-plan.md) for scope and migration criteria. Recording, export and network actions retain distinct permissions. Generic dispatch grants no arbitrary commands, file access or native GPU resources.

## 3. Turn library optimization into a reusable index

4.3 improved resume history. Its [library store](../../apps/desktop/native/src/player/player_view/plugins/views/library/store.rs) read records and reconstructed in-memory indexes on reopen. In the [Windows synthetic test](../../tools/benchmarks/4.4.0-plan.md#can-plugins-open-a-large-catalog-without-loading-every-record), reopening 100,000 records and building the home page took a median **457.34 ms**. This host measurement kept the OS file cache intact and excluded UI drawing, images and network access.

- **Storage and queries.** Scope indexes by plugin, collection and source. Store stable references, sort keys and searchable fields. Page references first and resolve details on demand. Support multilingual search, filters and stable sorting. Bind cursors to the query and revision and signal when a restart is required. Preserve existing offset-based library APIs.
- **Updates and recovery.** Reuse [catalog](../../crates/openplayer-catalog/src/lib.rs), [storage](../../crates/openplayer-storage/src/lib.rs) and [tasks](../../crates/openplayer-tasks/src/lib.rs). Update revisions atomically in bounded batches. Reuse valid indexes after restart. Build and repair in the background, yielding to playback. Retain source records and the old read path and allow interrupted rebuilds to retry.
- **Access.** Limit storage, batch size and concurrent tasks per plugin. Resolve references and open files only after checking grants. Keep database handles short-lived and inside the host. Exclude private activity and its deferred writes from persistent indexes. Preserve earlier records and preferences.
- **Verification.** Exercise one interface from the library and a glossary plugin without media grants. Compare initial build, unchanged reopen, one edit, search and rebuild at 10k, 50k and 100k records. Count records read before the first page, query time, first visible page, peak memory and additional disk space. Test isolation between plugins, source removal, interrupted transactions and pagination during edits.

## 4. Make frame delivery observable

The 4.3 [monitor](../../apps/desktop/native/src/player/player_view/monitor.rs) cached stream data for about 800 ms and read mpv properties synchronously when refreshing. Use [presentation cadence](../../crates/openplayer-renderer/src/cadence.rs) as a starting point for shared definitions.

**Interface.** Press Ctrl+Shift+P once to show all available metrics. Decoder, frame rates, submission intervals and drops come first, followed by render path, bitrates, recent trends, memory and platform timings. Short windows scroll under a fixed title. Keep the last valid sample while seeking, mark it as sampling, clear it on file change and show unavailable values as “—”.

**Collection.** Keep one bounded set of counters per playback window. Playback threads update only cheap counters and timestamps. A low-frequency sampler aggregates existing events into timestamped read-only snapshots with units and a media generation. The overlay, MCP and authorized plugins share the snapshot with access filtered per reader. Stop extra work after the last subscriber leaves. Slow readers must never block playback. Avoid per-frame allocation, synchronous IPC queries, GPU waits, image readbacks and file writes for monitoring.

**Measurement.** Count decoder drops, mpv output drops, overwritten frames, source and generated submissions and repeated draws separately. Report visible changes only when independently measured. Compare monitoring off, sampling alone, the visible overlay and concurrent external readers. Check sample and redraw counts, CPU, memory, long frames and seek latency. See the [measurement plan](../../tools/benchmarks/4.4.0-plan.md).

## 5. Prioritize platform work by evidence

| Priority | Investigation and validation | Fallback |
| --- | --- | --- |
| Apple silicon first | In [one 4.3 development run](../../tools/benchmarks/4.3.0.md#apple-silicon), the worker produced 480 frames in eight seconds and the UI took 430. Reproduce on the release, then correlate production, pickup, GPUI redraw, Metal submission and completion. Report physical 1×, real Retina and high-resolution offscreen tests separately | Keep current scheduling if fewer overwrites cost queue latency, memory or CPU. Wait for final GPU use before reusing an IOSurface. Retain isolation, readback and software fallback |
| Linux diagnostics in parallel | On Wayland compare Vulkan, DMA-BUF slot waits, texture updates, composition and software fallback. Report XWayland and native X11 coverage separately | Change only reproducible bottlenecks. Preserve stable scene reuse and the selected isolation mode |
| Windows regression | Check D3D11 hardware and software decode, resume, first-second gaps, file drops and loops. Repeat NR with XeMFG or LSFG4, multiplier changes and fullscreen transitions | Revert a shared change independently if it causes hangs, black frames or stalled video with continuing audio |

Keep native platform backends. Defer a second playback engine, a mandatory common GPU backend, bulk predecoding and breaking plugin protocol changes.

## 6. Windows and Linux store rollout

**Ship from one source tree and prove the full install, playback and update cycle for each channel.** A release can have several packages. Track certification separately and add an install button to the README only after verifying the public listing and its actual package.

| Installation source | Who updates the player | Proposed action in Settings → About |
| --- | --- | --- |
| Windows · GitHub EXE | Existing custom installer and lightweight updates, with a full download for a runtime mismatch | Check for updates |
| Windows · Microsoft Store MSIX | Microsoft Store | View in Microsoft Store |
| Linux · GitHub AppImage or .deb | Existing upgrade path for that format | Check for updates |
| Linux · Flatpak from Flathub | The Flatpak remote selected at installation | View in software center, with text guidance if it cannot open |
| Mac · GitHub DMG | Existing full package flow | Check for updates |

### Shared rules

- Resolve the source before [scheduled checks](../../apps/desktop/native/src/player/player_view/update_flow.rs) or manual checks. Verify package identity and publisher on Windows. Extend [Linux detection](../../apps/desktop/native/src/unix_package.rs) to verify Flatpak metadata and application ID. Store installs skip GitHub player checks, major version prompts and installer downloads. If the source is unknown, explain why updates are unavailable and leave the installation untouched.
- Keep [existing paths](../../apps/desktop/native/src/player/controller/preferences.rs) and keys for direct installs. Give store installs separate preferences, databases, caches, plugins and control sessions. Offer to import language, appearance and shortcuts at first run. Exclude file grants, full access, plugin authorizations, credentials and private activity.
- Manage plugins separately from player updates. Review Wasm plugins, native services, model downloads and runtimes individually. Expose only approved and tested features for each channel. Document omissions, network requirements and permissions. With GitHub unreachable, a store install should still launch, play local media and receive its own updates.

### Windows

1. **Test the installed MSIX first.** Confirm the name, package identity and publisher in Partner Center. Produce the [direct installer](../../apps/desktop/scripts/build-windows.ps1) and [Store MSIX](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/choose-distribution-path) from the same candidate commit. [MSIX installs are read-only](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-behind-the-scenes). The [worker launcher](../../crates/openplayer-isolation/src/process.rs) attempts to set access permissions on the executable and runtime. Test first preview, AppContainer playback and handle-based reads on a clean account, then repeat after an update changes the package path. Avoid elevation and full access.
2. **Check desktop integration separately.** Declare file types and protocols in the package and audit the [existing registration logic](../../apps/desktop/native/src/shell_preview/windows/registration.rs). Check Explorer thumbnails, context menus, default app detection and MCP launch before first run, after upgrade and after uninstall. Install both editions in either order, run them together and remove each independently. Confirm the other still starts, updates and respects user choices.
3. **Pilot with a limited audience.** Check [Store policies](https://learn.microsoft.com/en-us/windows/apps/publish/store-policies), [licenses and source](../../NOTICE), privacy and support URLs, age rating and [target markets](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/price-and-availability). Use the [readiness checklist](https://learn.microsoft.com/en-us/windows/apps/publish/store-readiness-checklist) and verify an install of A followed by a Store update to B. Record market, language and actual availability. WinGet can reuse the direct installer later.

### Linux

**Give each sandbox a specific job.** Flatpak governs access to desktop resources. OpenPlayer limits each media task. Choosing a folder lets the browser list its files. Previewing one entry should give the preview worker access only to that media file. Keep local previews offline even if the player has network access.

1. **Change the launcher and reuse file grants.** Keep [bubblewrap](../../crates/openplayer-isolation/src/bubblewrap.rs) for direct installs. Prototype a tighter, offline subsandbox using the [Flatpak Spawn portal](https://github.com/flatpak/flatpak/blob/main/data/org.freedesktop.portal.Flatpak.xml) with [existing IPC and descriptor grants](../../crates/openplayer-isolation/src/linux.rs). The host obtains selections through [desktop portals](https://docs.flatpak.org/en/latest/sandbox-permissions.html) and hands over read-only files as needed. Keep audio and GPU access out of preview and test each for playback. No host execution, blanket home access or automatic switch to full access.
2. **Check actual permissions.** Exercise file and folder grants, drag and drop, removable drives, external subtitles, resume after restart and reselection after revocation. Confirm workers cannot reopen by path, read or modify adjacent files or preferences, write inputs or connect to loopback. Test cleanup on timeout and host exit. Block affected operations with an explanation if isolation fails. Hardware acceleration may fall back to software inside the same sandbox.
3. **Validate outputs and dependencies.** A save grant for one file may not cover [adjacent locks and temporary files](../../apps/desktop/native/src/player/capture/work.rs). Test private staging and host publication to the granted destination for screenshots, recording and clip export, including cleanup on failure. Verify the FFmpeg CLI for recording recovery separately. Do not assume the [media runtime](../../apps/desktop/scripts/build-media-runtime.sh) includes it or that system tools are accessible.
4. **Test two desktops.** Install, upgrade from A to B and uninstall via KDE Discover and GNOME Software on two distributions with Flathub enabled. Compare hardware decoding, Vulkan, DMA-BUF, software fallback, first frame, dropped frames, CPU and memory against [AppImage](linux-vulkan.md) on the same machine. Include Wayland and X11. Record thumbnail, plugin and MCP differences.
5. **Prepare for human submission.** Review [current packaging](../../apps/desktop/scripts/build-linux.sh), offline source builds, dependencies, licenses, AppStream and a verifiable application ID. The existing data directory name `dev.openplayer.app` ends with generic `.app`, so select a separate listing ID. Follow [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements) for disclosure of known AI-generated material and its scope in the app and packaging. A human must write the manifest unaided by AI and manage submission and review correspondence. Defer Snap and distribution repositories.

### Store assets and launch decisions

- Start with Chinese and English, followed by the other seven UI locales. Lead with video and audio playback. Mention MP4, MKV, external subtitles, timeline previews and playlists in context. Distinguish plugins from built-in features. Maintain separate [listing fields](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/add-and-edit-store-listing-info) for a short description, features, captions and support.
- Capture each platform's candidate package with a clean profile. Lead with an original character in a film scene and real controls, followed by tracks and subtitles, the playlist and playback order. Keep [Windows screenshots](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/screenshots-and-images) as unmodified PNGs and create promotional banners separately. Preserve the real desktop appearance in [Linux screenshots](https://docs.flathub.org/docs/for-app-authors/appdata-guidelines/quality-guidelines/). Check asset provenance, legibility and private paths.
- Record the commit, package revision, test results, submission status and public link per channel. Pause a channel on unauthorized access, data damage or cross-channel overwrites. Keep existing installs intact and deliver a higher fixed revision through the same channel. After launch, compare search impressions, page views and installs by market and language where available. Keep copy fixed when testing the lead image.

## Completion checks

Record results for the [repository checks](../../AGENTS.md#验证与发版) and [regression list](regression-checks.md). Each change should build and revert independently. Bring platform coverage, API compatibility, raw same-machine data and a summary of effects to release review. Treat measurements as references and handle functional failures, permission violations and data loss separately.
