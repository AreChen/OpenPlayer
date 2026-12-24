# Native runtimes

Intel macOS builds restore the libmpv dependency tree from the published OpenPlayer 2.0.4 x64 DMG. The restore script verifies the image SHA-256 and app signature, restores development install names and verifies x86_64 libraries before linking. Packaging relocates and signs the new app and runs the existing runtime load checks. The DMG SHA-256 is `fa6593469f31dcfcd61ffa216a61e62022ff9f4655c7a57b39cfd5afc64b824a`. Public rendering headers come from mpv v0.42.0.

[Runtime restore script](../../apps/desktop/scripts/restore-macos-mpv.sh) · [Source package](https://github.com/AreChen/OpenPlayer/releases/tag/v2.0.4)

| Platform | libmpv source |
| --- | --- |
| Windows x64 | Official LGPLv3 build, restored from [the pinned artifact metadata](mpv-windows-x64.json). |
| Linux | The `.deb` depends on the distribution's `libmpv2` package. The AppImage bundles `libmpv.so.2`. |
| macOS | Both architecture-specific DMGs bundle Homebrew libmpv and its dependency dylibs. |

From the repository root on Windows, run `./apps/desktop/scripts/restore-windows-mpv.ps1` to restore libmpv, the import library, headers and the license. The script verifies the archive and DLL SHA256 hashes. CI uses the same restore script. The [mpv 0.42.0 release](https://github.com/mpv-player/mpv/releases/tag/v0.42.0) identifies the selected Windows build as LGPLv3. Its archive contains a version 2.1 `LICENSE.LGPL`. The NSIS installer preserves that file and includes the [LGPLv3 text](LGPL-3.0.txt) from [SPDX](https://github.com/spdx/license-list-data/blob/main/text/LGPL-3.0-only.txt) alongside the player license. See the [mpv source](https://github.com/mpv-player/mpv/tree/v0.42.0) and [build scripts](https://github.com/mpv-player/mpv/tree/v0.42.0/.github/workflows). [Windows build instructions](../windows-gpui.md)

Native binaries belong in the ignored `vendor/native/` directory. Keep provenance, hashes and license information in the tracked artifact metadata. The [dependency mirror notes](mpv-windows-x64-mirror.md) record the earlier OpenPlayer 1.6.x runtime.
