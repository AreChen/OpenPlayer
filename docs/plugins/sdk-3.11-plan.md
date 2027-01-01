# SDK 3.11 development preview for OpenPlayer 4.4

**Local candidate.** The 4.4.0 tree contains SDK 3.11.0. The published host remains 4.3.0 with SDK 3.10.0. Use the [released SDK guide](native-sdk.md) for working manifests and the [4.4 roadmap](../architecture/roadmap-4.4.md) for sequencing. Existing API 2 and API 3 packages should keep working without a rebuild.

## Test against the candidate

- [Host operations](operations-3.11.md) includes the manifest, button sample, legacy coverage and permissions for each action.
- [Document indexes](index-3.11.md) shows an independent glossary, owner boundaries, limits and cursor expiry.
- [Playback diagnostics](diagnostics-3.11.md) demonstrates a click-only frame sample and partial results.

Use those pages for the implemented scope and examples. The following sections describe the design goals and remaining verification.

## What works in 4.3

- API 3 already supports [typed tools](native-sdk.md#api-3-manifests-and-tools) and [local capability calls](native-sdk.md#local-capability-calls-in-32). Local calls are limited to eligible Wasm views. They do not grant access to privileged host operations.
- The [desktop tool dispatcher](../../apps/desktop/native/src/player/player_view/plugins/automation.rs) selects some handlers by package ID. Seven IDs cover IPTV, network streams, the video wall, capture, segment export, subtitle typography and AI subtitles. A third-party package cannot reach those handlers just by declaring the same tool name.
- [Media Library queries](native-sdk.md#media-library-requests-and-permissions) operate on media records. The [store](../../apps/desktop/native/src/player/player_view/plugins/views/library/store.rs) rebuilds in-memory indexes from persisted records when it opens. A plugin that indexes glossary terms currently has no equivalent general-purpose query interface.

## Route operations by capability

Start with subtitle scale and screenshot capture. They exercise a simple setting change and an asynchronous file write. Then migrate the remaining operations in the seven packages using the same checks.

1. Give each shared operation a versioned contract with a typed action, allowed inputs, result schema, required permissions and platform constraints. Reuse the [tool declarations](../../crates/openplayer-plugin-sdk/src/tools.rs) and existing host actions where possible.
2. Resolve the operation from the declared contract. Keep identity for approval, storage, job ownership and audit. A tool name, assistant guide or matching package ID grants no authority. Keep assistant consent separate from local actions.
3. Validate before execution and recheck authorization before side effects and delivery. Keep long work off the UI thread, honor deadlines and cancellation, and discard stale responses after disable, revocation or a session change.
4. Map existing manifests to the same handlers through a compatibility layer. Retire each direct ID branch after testing both the original package and an unrelated package with equivalent permissions. Preserve existing AI tool names and results.

| Existing operation | What an independent plugin should be able to request | Checks retained by the host |
| --- | --- | --- |
| Subtitle typography | Change subtitle scale | Validate the target session and allowed range |
| Capture and recording | Request a frame or manage a recording | Verify source, approved destination, recording state and privacy |
| Segment export | Queue a range and read job progress | Check ownership, range, destination and cancellation |
| IPTV and network streams | Search an approved source or open a stream | Resolve only permitted sources and keep credentials out of results |
| Multi-stream wall | Open or focus a view | Check target ownership and resource limits |
| AI subtitles | Recognize speech, translate, read segments or request export | Check audio, network, subtitle and export permissions per action. Keep credentials out of results |

Advertise supported operation versions at discovery. Older hosts must be able to skip optional features. Require the minimum compatible host for an essential operation. Keep API 2 packages on their existing contract.

## Offer a reusable index

The media library and a glossary plugin should share indexing machinery while retaining their own schemas and access controls. A glossary should be able to search its terms without requesting media or playback access.

- **Storage.** Give each plugin its own host-managed namespace and quota. Store compact searchable fields and opaque record references. Resolve details on demand. Access to a reference never grants file, network, playback or cross-plugin access.
- **Updates.** Batch inserts, changes and removals in bounded transactions. Publish a revision atomically with its index updates. Reuse valid persisted indexes on reopen. Rebuild stale or corrupt derived data in the background from intact source records while keeping existing libraries readable.
- **Queries.** Support filters, multilingual text search and stable paged sorting with a record ID tie-breaker. Bind cursors to the namespace, query and revision. Return a restart signal when a cursor goes stale. Keep the existing [media tools](media-library-tools.md) and their offset pagination compatible.
- **Privacy.** Recheck grants when resolving a record. Keep private playback activity out of persistent indexes, including pending writes after a session ends. Preserve previously saved data and user preferences.

## Verification before shipping

Run API 2 and API 3 compatibility fixtures, then test third-party calls with valid and missing grants, disabled providers, timeouts, cancellation and revoked access. Verify that one package cannot act on another's jobs or records. Test interrupted writes, index rebuilds and page ordering during edits.

Repeat the [library benchmark](../../tools/benchmarks/README.md#library-queries-and-history-submission) at 10k, 50k and 100k records. Report initial indexing, reopen to first page, warm search, incremental update time, memory and disk use separately. Compare on the same machine and disclose cache conditions. Publish new fields, feature flags, minimum host versions and examples only after implementation and compatibility tests.
