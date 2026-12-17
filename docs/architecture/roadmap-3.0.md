# OpenPlayer 3.0.0 development and local acceptance plan

[简体中文](roadmap-3.0.zh-CN.md) · [Roadmap](roadmap.md) · [Current architecture](README.md) · [Released SDK](../plugins/native-sdk.md)

This plan covers work after 2.5.0. The features proposed for 2.6.0 move to 3.0.0. **The maintainer will try the player locally and review fixes before the stable release.** Keep test builds local. Skip public Alpha, Beta, RC and GitHub pre-releases.

## Ship 2.5.1 first

The [2.5.0 updater](../../crates/openplayer-updater/src/lib.rs) ignores other major versions. Let 2.5.0 users receive 2.5.1 through their existing update path before moving the player workspace to 3.x.

| Scenario | Expected behavior |
| --- | --- |
| The only 3.x builds are local, drafts or pre-releases | 2.5.1 offers only available stable 2.x updates. Simulate 3.x on an isolated local feed without publishing a test package on GitHub |
| A stable 3.x release is available | Show a separate offer in Settings → About with features and compatibility notes. Match the platform, architecture, package type and checksum file. Download and verify SHA-256 only after the user opts in |
| The user stays on 2.x, the package is missing or verification fails | Keep the current installation and data. Regular updates stay within the installed major version. Never install 3.x as a 2.x patch |
| The installation now runs 3.0.0 | Regular checks find subsequent stable 3.x releases. Test with a 3.0.1 fixture and ignore both 2.x and the next major version |

## 3.0.0 implementation order

Keep the player and [official plugins](https://github.com/AreChen/openplayer-plugins/tree/main/native) buildable at each step on their existing `main` branches. Keep Rust and GPUI Fast on the desktop and libmpv as the sole playback engine. The default installation ships without plugins or models.

| Stage | Deliverable | Acceptance example |
| --- | --- | --- |
| M1 Versions and control | Support 3.x in the updater, release scripts and migration tests. Share typed commands and results across the native UI and local IPC | Repeated pause stays paused. Reject stale requests after media changes. Distinguish acceptance, completion, cancellation and failure |
| M2 Native MCP | A local stdio server controls the running session, including playback, queue, tracks, subtitles, settings, diagnostics, media probing and frame extraction | Read back playback state. Reject unapproved folders and private content. Background frame requests leave the playhead and recording intact |
| M3 AI integration | Manage MCP and two official skills separately for Codex, Claude Code, OpenCode and Pi | Configure only selected clients. Exercise enable, disable, update, repair, remove and rollback without touching unrelated settings |
| M4 SDK 3 | Retain API 2, add capability declarations, calls between plugins, isolated storage and native pages | Run old and new plugins together, switch providers and revoke access during a call. Test the interface with a simulated remote source |
| M5 Official plugins | Each of the nine existing plugins ships tools, permissions, its own skill, examples and tests | Execute operations and check the results. Verify available tools and guides after install, update, disable and removal |
| M6 Scheduling and cross-plugin automation | Saved playlists, scheduled start and stop, sleep timers, exit after a set number of episodes and reusable multi-step workflows across plugins | Verify passing results between steps, conditional execution, cancellation and recovery. Register an OS task to launch a closed player only on request. Remove its registration with the task |
| M7 Separate library plugin | Public SDK support for local shows and courses, poster grids, details, seasons, search, resume and spoiler controls | Preview one episode before running a season. Pause and resume without renaming files or overwriting manual edits. Manage the library with AI off |
| M8 Local acceptance and release | Supply local installers, separate plugin packages, checksums and test instructions | Complete the checklist below, record the maintainer's local feedback and retest results, then run the stable release workflow |

## Player, plugin and AI boundaries

**User control.** AI access defaults to off. While off, the player starts no background AI tasks and exposes no tools to assistants. Installing an integration and enabling access are separate actions. Sync only managed files for selected clients. Preserve manual disables and unrelated configuration. Offer repair for naming conflicts, local edits and stale paths. Player upgrades refresh the MCP program, managed registration fields and installed skills.

- `openplayer` covers playback, settings, troubleshooting, tasks and discovery. Check host and installed plugin capabilities first and combine them where possible.
- `openplayer-plugin-dev` includes offline SDK guidance, examples and [plugin CLI](../../tools/plugin-cli/README.md) instructions for creating, checking, testing and packaging plugins. Installation requires user confirmation.
- Keep plugin activation and AI access separate. Scope folder, history, plugin and export grants. Never reveal credentials or private media, subtitles, frames or residual queue entries. Before sharing content, explain that external assistants may use cloud models. Obtain separate consent for subtitle text, images and audio or video.

**Plugin composition.** Ship Rust SDK 3.0.0 and keep loading existing API 2 manifests and entry points. Preserve `catalog-v2.json` and its compatible packages alongside `catalog-v3.json`. Compare full minimum host versions. Every API 3 manifest declares whether it supports AI. Supporting packages supply a skill, tool inputs and results, permissions and examples. Legacy packages without that declaration remain unavailable to AI.

Validate packages at installation. On approval, index plugin guides in the main skill for on-demand loading. Sync managed content on update and prompt for new permissions. Withdraw tools and guides on disable, revocation or uninstall. Automatic skill sync accepts only validated static declarations and documentation. Never install executable scripts through skill sync.

The host matches providers by capability and version. Support a default and a one-time choice. Check both plugins' grants, versions and media scope on each call. Support timeouts and cancellation. Users can combine plugins without an external assistant. Never silently switch from local processing to a cloud provider. The host offers virtualized lists, grids, images, navigation, pagination and isolated databases. The library plugin owns its data model and UI. Offer to keep or clear its data at uninstall. The built-in media browser works independently.

| Official plugins | Operations to verify |
| --- | --- |
| Network Stream, IPTV, Multi-Stream Wall | Open a stream, search channels, arrange a 2×2 wall and switch audio focus |
| Capture Tools, Segment Export | Save a screenshot, start and stop recording, export a time range and report completion or cancellation |
| Subtitle Typography, AI Subtitles | Apply styles, transcribe, translate, export and supply timestamped cues to approved plugins |
| DLSS NR, XeFG | Discover actual support, configure enhancement and frame generation, read status and explain missing platform support or runtimes |
| New media library | Scan approved folders, generate or edit titles and summaries and play individual episodes. Allow a choice of transcription providers |

## Multi-step automation across plugins in 3.0.0

M4 enables one plugin to call another. In M6 the host combines these calls into reusable workflows. Users can create a plan manually or review and save one generated through MCP. Plans run on demand or on a schedule. A step can supply the input for a later step or determine whether it runs.

Before each step, the host rechecks permissions. It records progress and failure details. Users can cancel pending steps or resume at the failed step after resolving an issue, without repeating completed operations such as file exports. Local steps can continue after the external assistant exits. Steps that need an external model wait for the assistant to reconnect.

## End-to-end checks

1. **Organize an unwatched season.** Scan only the selected folder. Prefer offline extraction of SRT, VTT, ASS and SSA sidecars and text tracks in MKV and MP4. Page results with timestamps and completeness information. Offer optional local transcription for missing subtitles. Flag missing or truncated input. Preview batch scope and estimated text size before the selected assistant summarizes each episode. Save progress so work can resume after disconnection. Default to spoiler protection for unwatched episodes and visible summaries for courses.
2. **Request frames during playback and recording.** Native MCP, the screenshot plugin and media previews share host frame extraction. Preserve [current screenshots](../../apps/desktop/native/src/player/capture.rs) including subtitle and save behavior. Use [independent decoding](../../apps/desktop/native/src/player/player_view/quick_open/previews.rs) for timestamps and return the actual frame time. Default to clean video frames in memory for AI. Allow cropping, scaling, deduplication and compression with limits on frame count and total bytes. Authorize frame reads, file writes and recording separately.
3. **Schedule four live streams.** Save the plan and exit the external assistant. At the scheduled time, have IPTV resolve four selected channels. When all four are available, pass them to Multi-Stream Wall, open a 2×2 layout and play audio from the first stream only. Repeat with the wall disabled. Verify that the workflow stops at that step and explains why. Re-enable the plugin, grant access and resume without opening duplicate streams.

## Local checklist before publication

- [ ] In an isolated profile, test 2.5.0 → 2.5.1 → 3.0.0 and direct installation over 2.5.0. Keep the [older upgrade test](regression-checks.md#published-build-upgrade). Preserve installation and data locations and existing redb keys. Check history, resume, favorite folders and media, shortcuts, picture settings, existing plugin approvals, models and runtimes. AI defaults to off after migration.
- [ ] Test common features on Windows x64, both macOS architectures and Linux x64 under X11 and Wayland. Verify Windows GPU features and subtitle services on supported hardware. Record unavailable features.
- [ ] Compare startup, memory, CPU, GPU memory, dropped frames and responsiveness against 2.5.0 on the same machine. Cover AI off, connected but idle and running a batch. Include single playback, four streams and cleanup on stop. Throttle background work to prioritize playback. Performance numbers guide comparisons only.
- [ ] Exercise scheduled cross-plugin workflows, conditional execution, permission revocation, cancellation and recovery. Compare the execution log with actual playback.
- [ ] Record the source commits, package versions, checksums, local findings and fixes. Publish only after the maintainer has tried and accepted the local build. Repeat affected checks when fixes change the tested behavior.
- [ ] Run the [release workflow](../../.github/workflows/release.yml) and [installed package checks](../../.github/workflows/package-validation.yml). Verify five full installers, the Windows lightweight update and checksums. After the stable release, check Latest, the live upgrade path, both plugin catalogs and download links in both READMEs.
