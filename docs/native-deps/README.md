# Native runtimes

The [4.1.0 Linux Vulkan backend](../../tools/benchmarks/linux-vulkan-4.1.0.md) is automatic for a single AMD render node with Mesa RADV. It builds with Vulkan-Headers and Vulkan-Loader 1.4.337 and adds a [private offscreen target](../../apps/desktop/scripts/linux/openplayer-vulkan.c) with an [mpv patch](../../apps/desktop/scripts/linux/mpv-vulkan.patch) to the AppImage runtime. A separate [FFmpeg patch](../../apps/desktop/scripts/linux/ffmpeg-vulkan-extent.patch) sizes H.264 and HEVC Vulkan Video sessions on Mesa RADV to the negotiated frame pool. Recheck both patches, the private Rust/C layout and the resolution-change test whenever mpv, FFmpeg or libplacebo changes. The AppImage packages the distro loader and uses host drivers. The deb uses unmodified system libmpv.

The [media build script](../../apps/desktop/scripts/build-media-runtime.sh) pins URLs and SHA-256 digests for mpv 0.42.0, FFmpeg 9.1 and libplacebo 7.387.0 for the Linux AppImage. Build requirements are listed in the [packaging action](../../.github/actions/build-desktop-packages/action.yml). Linux retains the software render API with hardware decode support as a fallback. The [runtime check](../../apps/desktop/scripts/check-media-runtime.py) reads versions directly from libmpv. Review [FFmpeg security updates](https://ffmpeg.org/security.html) when updating the pins and the expected versions together.

All AppImage builds apply a local FFmpeg change in `libavcodec/nvdec_vc1.c`. Packets shorter than a four-byte start code need marker insertion too. Recheck [upstream](https://github.com/FFmpeg/FFmpeg/commits/master/libavcodec/nvdec_vc1.c) before updating. On NVIDIA, compare the first 300 frames of the [VC-1 regression sample](../architecture/regression-checks.md) in NV12 against software decode, including skipped pictures at the beginning.

| Platform | libmpv source |
| --- | --- |
| Windows x64 | Official LGPLv3 build, restored from [the pinned artifact metadata](mpv-windows-x64.json). |
| Linux | The `.deb` depends on the distribution's `libmpv2` package. The AppImage bundles `libmpv.so.2`. |
| macOS | Starting with 4.0, the Apple Silicon DMG bundles the required Homebrew dylibs. [CI setup](../../apps/desktop/scripts/restore-macos-mpv.sh) |

From the repository root on Windows, run `./apps/desktop/scripts/restore-windows-mpv.ps1` to restore libmpv, the import library, headers and the license. The script verifies the archive and DLL SHA256 hashes. CI uses the same restore script. The [mpv 0.42.0 release](https://github.com/mpv-player/mpv/releases/tag/v0.42.0) identifies the selected Windows build as LGPLv3. Its archive contains a version 2.1 `LICENSE.LGPL`. The NSIS installer preserves that file and includes the [LGPLv3 text](LGPL-3.0.txt) from [SPDX](https://github.com/spdx/license-list-data/blob/main/text/LGPL-3.0-only.txt) alongside the player license. See the [mpv source](https://github.com/mpv-player/mpv/tree/v0.42.0) and [build scripts](https://github.com/mpv-player/mpv/tree/v0.42.0/.github/workflows). [Windows build instructions](../windows-gpui.md)

Native binaries belong in the ignored `vendor/native/` directory. Keep provenance, hashes and license information in the tracked artifact metadata. The [dependency mirror notes](mpv-windows-x64-mirror.md) record the earlier OpenPlayer 1.6.x runtime.
