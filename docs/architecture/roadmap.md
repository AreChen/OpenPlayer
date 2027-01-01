# OpenPlayer 4.x roadmap

[简体中文](roadmap.zh-CN.md) · [Current architecture and builds](README.md) · [4.4.0 plan](roadmap-4.4.md) · [Plugin SDK](../plugins/native-sdk.md) · [Regression checks](regression-checks.md)

**[4.4.0](../releases/v4.4.0.md) is available.** The player, SDK and plugins have independent versions. [Rust SDK 3.11.0](../../crates/openplayer-plugin-sdk/Cargo.toml) retains compatibility with API 2 and API 3 plugins.

## Shipped in 4.x

| Release | User benefit | Scope |
| --- | --- | --- |
| [4.0.0](../releases/v4.0.0.md) | Local media processing runs in isolation by default | Network playback and plugins have separate permission boundaries |
| [4.1.0](../releases/v4.1.0.md) | Smaller resident caches on Windows and GPU scaling and color conversion for eligible local playback on Mac and Linux | Support depends on hardware, drivers and packaging. Software fallback remains available |
| [4.2.0](../releases/v4.2.0.md) | Combine playback order and end behavior. Let authorized plugins and AI clients manage the queue | Private playback blocks external queue reads and writes |
| [4.3.0](../releases/v4.3.0.md) | Faster feedback during repeated seeks, faster startup and resume, direct surface sampling on Mac and layout reuse on Linux | History and library reads use separate paths. Reopening the library still loads the full index |
| [4.4.0](../releases/v4.4.0.md) | Paged library reads, shared seek scheduling and background performance sampling | See [measurements and limits](../../tools/benchmarks/4.4.0.md) for tested scenarios |

## 4.4.0 validation and distribution

[Measurements and limits](../../tools/benchmarks/4.4.0.md) · [SDK preview](../plugins/sdk-3.11-plan.md) · [Store assets](../store/windows/README.md)

Microsoft Store manages updates for its Windows package. Direct downloads and updates remain available through GitHub, including AppImage and .deb for Linux.

```mermaid
flowchart TD
    A["4.3.0 baseline and regression fixtures"] --> B["Move seek decisions into core"]
    A --> J["Identify the package and its update source"]
    J --> K["Windows · Microsoft Store MSIX"]
    J --> L["Linux · AppImage / .deb"]
    K --> M["Verify installation and updates within each channel"]
    L --> M
    A --> C["Shared frame metrics and monitor overhead"]
    A --> D["SDK grants, compatibility and cancellation"]
    C --> E["macOS frame delivery and Linux comparison"]
    C --> F["Monitor and authorized read-only snapshots"]
    D --> F
    D --> G["Subtitle scaling and screenshot pilots"]
    D --> H["Plugin indexes and library first page"]
    B --> I["Cross-platform and legacy plugin checks"]
    E --> I
    F --> I
    G --> I
    H --> I
    M --> I
```

| Area | Question to answer |
| --- | --- |
| [Distribution](roadmap-4.4.md#6-distribution) | Can the Windows Store package install and update independently? Do both Linux formats preserve media isolation and update in place? |
| Playback core | Does the same input trace produce the same target in headless tests and on all three desktops? |
| Plugin actions | Can an independent package use its own ID to perform the same authorized action as an official plugin? |
| Shared indexing | Can the library and a different kind of plugin read only what their first page needs and rebuild their indexes independently? |
| Performance monitor | Does playback maintain frame cadence when the overlay, plugins or MCP read stats? |
| Platform performance | Where does macOS miss frames? Is there a reproducible wait on Linux? Does Windows preserve current behavior? |

[Implementation and validation](roadmap-4.4.md) · [SDK proposal](../plugins/sdk-3.11-plan.md) · [Measurement plan](../../tools/benchmarks/4.4.0-plan.md)

## Architecture principles

- Keep Rust, the native GPUI Fast interface and libmpv as the sole playback engine. Share playback decisions, authorization and metric definitions while retaining platform-specific rendering and synchronization.
- Migrate one responsibility at a time against the [Cargo workspace](../../Cargo.toml) and [CI dependency checks](../../.github/workflows/ci.yml). Keep each step buildable and verify behavior before removing an old path.
- Give official and third-party packages the same public interfaces. Load runtimes and models on demand. Exercise legacy packages, grants, private sessions and sandbox fallback independently.
- Preserve A/V sync, image quality and input response. Make fallback observable and preserve the selected resolution and access policy.

## Performance references

Choose scenarios from the [4.3.0 measurements](../../tools/benchmarks/4.3.0.md). Rerun the release and candidate [on the same machine](regression-checks.md#performance-comparisons). Report first frame, subsequent frame intervals, drops, memory and monitor overhead separately. Frame submissions alone cannot establish what a display showed. Use numbers for comparison. Track freezes, persistent leaks, permission violations and data loss as functional defects.

## Earlier versions

[Previous design documents at v4.3.0](https://github.com/AreChen/OpenPlayer/tree/v4.3.0/docs/architecture) · [Release notes](../releases/)
