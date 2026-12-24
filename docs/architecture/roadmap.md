# OpenPlayer architecture and roadmap

[简体中文](roadmap.zh-CN.md) · [Current architecture and builds](README.md) · [SDK guide](../plugins/native-sdk.md) · [Regression checks](regression-checks.md)

Opening a file should start playback with minimal overhead. OpenPlayer starts libmpv on demand. AI models, compute runtimes and separate services should load only when a feature needs them. OpenPlayer uses Rust and GPUI Fast for the native app. libmpv remains the sole playback engine.

**[3.1.1](../releases/v3.1.1.md) is the baseline for the [3.2.0 local test build](../releases/v3.2.0.md).** Windows gets the first rendering and performance work. macOS and Linux retain the shared playback experience, UI, data and plugin contracts. Performance figures guide comparisons on the same machine. They never gate CI or publication.

## Releases and current work

### 3.6.0 · In development

- Match the website’s nine UI languages across the desktop, official plugins and installer. Keep playback and drafts during language changes. Credit the [Spanish contribution](https://github.com/AreChen/OpenPlayer/pull/9) in [release notes](../releases/v3.6.0.md).
- Add platform and architecture requirements to plugins. Show compatible results by default. An opt-in view should explain unavailable items and prevent installation. Use the same checks for local packages, updates, activation and AI tools. Unknown hardware and missing optional models should remain discoverable.
- Port AI subtitles to macOS and Linux and test on real devices. LSFG4, XeFG and DLSS NR remain Windows-only until separate platform validation. Linux GPU presentation is outside this release.

### Earlier milestones

The [3.0.0 development and local acceptance plan](roadmap-3.0.md) covers the features originally proposed for 2.6.0. The maintainer tests local builds before publication.

| Version | Scope |
| --- | --- |
| **2.5.1** | Offer an optional route to 3.x while keeping regular 2.x updates |
| **3.0.0** | Native MCP, four AI clients, SDK 3 with API 2 compatibility, scheduled tasks and multi-step automation across plugins, upgrades to nine official plugins and a separate media library plugin |
| **3.0.x** | Stability, performance and compatibility fixes |
| **3.1.0** | [Native media center and plugin extensions](roadmap-3.1.zh-CN.md) with Jellyfin, OpenList and WebDAV |
| **3.1.1** | Reduce retained memory and share the decoded thumbnail budget |
| **3.2.0 · local test** | Index large libraries, pace background jobs during playback, move history writes and subtitle discovery off the UI thread, and test local Wasm calls and read-only HTTP JSON sources |

The media library ships separately. The 3.2 test build keeps 3.1 libraries. It still loads the full local index on reopen. Measure [host queries and Windows presentation](../../tools/benchmarks/README.md) separately.

## 2.x milestones and technical references

Use [2.1.1](../releases/v2.1.1.md) as the [same-machine reference](../../tools/benchmarks/windows-2.2.0.md). [SDK 2.2](../plugins/video-providers.md) retains API 2. Subtitle Typography, Segment Export and IPTV use Wasm. The player provides capture, recording and encoding. Separate Windows x64 providers call the NR and XeMFG runtimes. The host manages devices, textures, scheduling and presentation. Enhancement currently takes 8-bit SDR input. HDR and high bit depths retain ordinary playback.

The milestones and design below describe planned work. For shipping interfaces, see the [SDK definitions](../../crates/openplayer-plugin-sdk/src/manifest.rs) and [host implementation](../../apps/desktop/native/src/plugins.rs).

| Milestone | Deliverables | Demonstration |
| --- | --- | --- |
| **2.1.0** | Performance baselines, incremental workspace split, playback and UI separation, memory and scheduling work, SDK 2.1, native plugin components, CLI basics and developer docs | Ship Segment Export and IPTV independently through public APIs. Upgrade a test profile created with the published 2.0.5 build and run existing plugins |
| **2.2.0** | GPU processing pipeline, Native plugins, device scheduling, independent NR and XeMFG packages. Evaluate GPU presentation, HDR and 10-bit output on Windows first | Keep playback and controls responsive during switches, seeks, loops and timeout recovery on one and two GPUs |
| **2.3.0** | Service plugins, local models, live transcription and translation, plugin discovery and update center | Launch services on demand, cancel work, reclaim resources on exit and keep playing |
| **2.4.0** | Multi-stream wall | Check concurrent decoding, focus, audio selection and teardown |
| **2.5.0** | Playback and wall responsiveness, slider capture, plugin diagnostics, Windows picture controls and 10-bit output | Check 4K and 8K playback, SDR mapping, HDR desktop changes and fallback. Verify the HDR signal on a physical HDR display |

## 2.1.0 implementation order

1. **Record the baseline.** Measure the published 2.0.5 build on the same hardware. Keep the environment, fixtures and raw data. Add tests for startup failure, rapid file changes, looping, stop and reopen, and private playback.
2. **Separate playback sessions.** Start with typed commands and events for opening, switching, seeking and stopping. Separate reading a UI snapshot from advancing playback, changing tracks in the queue and writing history. Extract media types and testable playback state before moving mpv calls.
3. **Profile rendering and background work.** Measure Windows UI work, video submission and GPU waits separately. Move expensive operations off the window thread where the platform allows. Bound queues, coalesce stale redraws, discard results from previous sessions and preserve stop and cancellation commands.
4. **Deliver independent plugins.** Add declarative UI, events, dynamic arguments, permissions, isolated storage and cancellable tasks. Exercise local segment export first, then network requests and richer views with IPTV. Hold the host version fixed while testing plugin-only updates.
5. **Test upgrades.** Install the published 2.0.5 package in isolation, then upgrade to the candidate. Retain the separate simulated next-patch test. Keep every extraction buildable on each platform and run the relevant [hardware checks](regression-checks.md).

## Target module boundaries

These names describe the intended responsibilities. Extract one functional area at a time on the existing `main`, keeping the player runnable throughout.

| Module | Owns | Boundary |
| --- | --- | --- |
| `desktop` | Window management, widgets, input, themes, motion and platform integration | Send commands and display state. Keep GPUI in the UI layer |
| `media`, `core` | Media types, playback sessions, queue, clock and events | Test core rules independently of windows and libmpv |
| `backend-mpv` | Initialization, properties, commands, tracks, callbacks and handle lifetimes | Limit libmpv types to the adapter and its rendering integration |
| `renderer`, `video-effects` | Presentation, textures, synchronization, effect scheduling and fallback | The host owns devices and resources. Plugins declare processing needs |
| `plugin-sdk`, `plugin-runtime` | Public contracts, discovery, approval, execution and updates | Keep the SDK independent of desktop internals. The host validates requests, dispatches commands and cleans up tasks |
| `storage`, `updater` | Persistence, migrations, package verification and platform upgrades | Preserve data directories, redb keys and short-lived handles |
| `tools` | Plugin CLI and reproducible measurements | Build separately from the player runtime |

Prefer Rust types internally. Serialize at plugin, storage and process boundaries. Document ownership, thread constraints and teardown order for low-level `unsafe` code. Provide examples and tests for public APIs. Split modules by responsibility, centralize error reporting, structured logs and localization, and check dependency direction in CI.

## Plugin contracts

**Compatibility.** Version the player, SDK and plugins independently. SDK 2.2 retains `apiVersion: 2`, existing manifests and `openplayer_invoke_v2`. New features declare minimum host support and permissions. The 2.0.5 parser rejects unknown fields, so keep compatible packages available and test update selection in the old host. Preserve a working package on installation failure. Reserve breaking protocol changes for a new SDK major version.

**Execution and UI.** Use Wasm for general logic, a stable C ABI for trusted Native extensions and IPC for independent Service processes. Share manifests, configuration, permissions and updates. Plugins describe layout and interaction. GPUI renders them with the user's theme, language, motion and scale. [SDK 2.2](../plugins/native-sdk.md#launch-surfaces) covers the playback bar, title bar, sidebars, overlays, context menus, settings, browser file and folder menus, assignable shortcuts and separate windows without a WebView.

**Lifecycle and privacy.** Activate plugins on demand based on declared subscriptions. Support installation, enablement, disablement, removal, media load, play, pause, seek, track changes and end of playback. Grant media access, playback control, audio and video sampling and processing, subtitle access, networking, export, GPU compute and private storage separately. Disabling a plugin removes subscriptions, cancels work and releases resources.

Incognito keeps existing history visible. The host and managed plugin storage must skip private playback records even after the user turns Incognito off. Uploading media requires separate consent. Explain before activation that native code and independent services can access resources outside host-managed storage.

**Developer tools.** Start with CLI commands for scaffolding, building, checking, testing and packaging. Add live reload, debugging, profiling and GitHub Releases publishing later. Official and third-party plugins use the same public interfaces.

| Example | Behavior owned by the plugin |
| --- | --- |
| Segment Export | Choose a range, submit a validated export job, report progress and support cancellation |
| IPTV | Parse channel lists, search, group, switch sources and save preferences through generic sidebar, network and playback APIs |
| Subtitle Typography and Capture Tools | Use native panels and preferences to drive subtitle, screenshot, recording and encoding operations |
| NR and XeMFG | Supply algorithm settings and processing logic while the host schedules GPU work and presentation |
| AI subtitles and multi-stream wall | Manage inference tasks, produce subtitles or coordinate multiple playback sessions |

## Rendering priorities

On Windows, optimize D3D11 and D3D12 texture sharing, cross-adapter copies and synchronization first. Constrain effect order by input format, color space, timing and device support. Preserve the physical playback area by default. Users can select 1080p or 720p. Under load, preserve A/V sync and input responsiveness, reduce generated frames or fall back to base frames. Never silently lower the chosen resolution.

Evaluate Metal texture interop on macOS and Vulkan, DMA-BUF and hardware decoding on Linux in later stages. Keep software rendering available as a fallback. Check shared changes on both macOS architectures and on Linux under X11 and Wayland.

## Performance references

These Windows figures are targets for investigation. See the [first 2.0.5 measurements](../../tools/benchmarks/windows-2.0.5.md) for idle and playback samples. Hardware, drivers, display, media and cache state all affect results. **No number below is a merge or release threshold.** Explain changes on the same machine and report different systems separately. [Measurement procedure](regression-checks.md#performance-comparisons)

| Scenario | Reference | Stretch |
| --- | ---: | ---: |
| Cold start to interactive window | 500 ms | 250 ms |
| Idle private working set | 50 MiB | 30 MiB |
| Idle process CPU | 0.3% | 0.1% |
| Local 1080p open to first visible frame in a running app | 300 ms | 150 ms |
| First media browser display | 100 ms | 50 ms |
| Input to visible feedback | 50 ms | 16 ms |
| Memory above the idle baseline after stopping | 20 MiB | 10 MiB |

Keep only discovery metadata for inactive plugins and defer runtime and model startup. Track process memory, video memory, visible frame rate and frame intervals separately. Investigate sustained growth, hangs, audio continuing with a frozen picture and data loss as functional defects.
