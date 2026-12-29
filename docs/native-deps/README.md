# Native runtimes

The [media build script](../../apps/desktop/scripts/build-media-runtime.sh) pins URLs and SHA-256 digests for mpv 0.42.0, FFmpeg 9.1 and libplacebo 7.387.0 on Linux AppImage and Intel macOS. Build requirements are listed in the [packaging action](../../.github/actions/build-desktop-packages/action.yml). Both use the software render API with hardware decode support. The [runtime check](../../apps/desktop/scripts/check-media-runtime.py) reads versions directly from libmpv. Review [FFmpeg security updates](https://ffmpeg.org/security.html) when updating the pins and the expected versions together.

The [Intel helper](../../apps/desktop/scripts/intel-media-deps.sh) builds dav1d and Lua and links libass, x264 and x265 from the verified OpenPlayer 2.0.4 x64 DMG. The restore script verifies the image SHA-256 and app signature, restores development install names and verifies x86_64 libraries before linking. Packaging follows the dependency graph of the new player, relocates and signs the bundle. The support DMG SHA-256 is `fa6593469f31dcfcd61ffa216a61e62022ff9f4655c7a57b39cfd5afc64b824a`.

The AppImage applies one local FFmpeg change in `libavcodec/nvdec_vc1.c`. Packets shorter than a four-byte start code need marker insertion too. Recheck [upstream](https://github.com/FFmpeg/FFmpeg/commits/master/libavcodec/nvdec_vc1.c) before updating. On NVIDIA, compare the first 300 frames of the [VC-1 regression sample](../architecture/regression-checks.md) in NV12 against software decode, including skipped pictures at the beginning.

[Runtime restore script](../../apps/desktop/scripts/restore-macos-mpv.sh) · [Source package](https://github.com/AreChen/OpenPlayer/releases/tag/v2.0.4)

| Platform | libmpv source |
| --- | --- |
| Windows x64 | Official LGPLv3 build, restored from [the pinned artifact metadata](mpv-windows-x64.json). |
| Linux | The `.deb` depends on the distribution's `libmpv2` package. The AppImage bundles `libmpv.so.2`. |
| macOS | Apple Silicon uses Homebrew stable packages. Intel uses the pinned source builds. Both DMGs bundle the required dylibs. |

From the repository root on Windows, run `./apps/desktop/scripts/restore-windows-mpv.ps1` to restore libmpv, the import library, headers and the license. The script verifies the archive and DLL SHA256 hashes. CI uses the same restore script. The [mpv 0.42.0 release](https://github.com/mpv-player/mpv/releases/tag/v0.42.0) identifies the selected Windows build as LGPLv3. Its archive contains a version 2.1 `LICENSE.LGPL`. The NSIS installer preserves that file and includes the [LGPLv3 text](LGPL-3.0.txt) from [SPDX](https://github.com/spdx/license-list-data/blob/main/text/LGPL-3.0-only.txt) alongside the player license. See the [mpv source](https://github.com/mpv-player/mpv/tree/v0.42.0) and [build scripts](https://github.com/mpv-player/mpv/tree/v0.42.0/.github/workflows). [Windows build instructions](../windows-gpui.md)

Native binaries belong in the ignored `vendor/native/` directory. Keep provenance, hashes and license information in the tracked artifact metadata. The [dependency mirror notes](mpv-windows-x64-mirror.md) record the earlier OpenPlayer 1.6.x runtime.
