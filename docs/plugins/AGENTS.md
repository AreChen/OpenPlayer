# Plugin documentation guide

## Native player (4.x)

Use the [Rust SDK guide](native-sdk.md) for released features. OpenPlayer 4.3.0 uses SDK 3.10.0 and accepts API 2 and API 3. Track the player version, SDK crate version, manifest API and each package version independently.

- Check the [SDK types](../../crates/openplayer-plugin-sdk/src/), [runtime validators](../../crates/openplayer-plugin-runtime/src/), desktop dispatch and official catalog in the sibling `openplayer-plugins/native` workspace. State the minimum host version, target platforms, activation steps, permissions and what has been verified on hardware.
- Document shared operations by capability. Keep package identity for ownership, consent and compatibility. Check existing packages and a separate third-party fixture before describing a new operation as generally available.
- Preserve API 2 and API 3 behavior. Document cancellation, revocation, private playback and host-managed data boundaries. Distinguish [service process access](services.md) from local media isolation.
- Keep proposed contracts in the [roadmap](../architecture/roadmap.md) and linked design notes until the host and SDK ship them. Verify new relative links and run `rtk proxy git diff --check`.

## Subagent Workflow

Split parallel SDK work into independent lanes such as host implementation, SDK types, documentation and checks. Assign each edit a single owner and keep write ownership disjoint.
