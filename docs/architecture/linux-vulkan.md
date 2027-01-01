# Vulkan playback on Linux

The AppImage built from this tree tries Vulkan for local video on any hardware adapter with a compatible driver. The Debian package uses system libmpv and keeps software rendering. Hardware decoding can work with either renderer. This differs from the [4.1 selection policy](../../tools/benchmarks/linux-vulkan-4.1.0.md).

## Selection

| `OPENPLAYER_LINUX_VIDEO` | Behaviour |
| --- | --- |
| unset or `auto` | Try the Vulkan renderer when the bundled runtime marker is present. |
| `vulkan` | Request Vulkan explicitly, with the normal decoder order. |
| `vulkan-video` | Try Vulkan Video decoding first, then VA-API, NVDEC and compatible copy decoders. |
| `software` | Use the software rendering API. |
| `vulkan-amd`, `vulkan-intel`, `vulkan-nvidia` | Legacy diagnostic filters. Only restrict the candidates on explicit request. |

Select a particular GPU by setting `OPENPLAYER_LINUX_VULKAN_UUID` to the device UUID reported by `vulkaninfo --summary`. Use 32 hexadecimal digits or the standard 8-4-4-4-12 form. An invalid or unavailable UUID falls back to software rendering. Unset both variables to restore automatic selection. Explicit software decoding takes precedence over all hardware decoder preferences.

## Device matching and fallback

1. The [worker](../../apps/desktop/native/src/player/isolation/linux/adapter.rs) skips CPU devices and checks nonzero identities, Vulkan 1.2, graphics and compute queue support, and the required BGRA render and transfer features. It tries the current GPUI device and driver first when known, then preserves loader order. It sets [mpv's Vulkan device](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/vulkan/context.c) by UUID and verifies the returned device and driver UUIDs. It requires a successful test draw before opening media.
2. For automatic hardware decoding, mpv tries VA-API, NVDEC, Vulkan Video and safe copy decoders in order. The [offscreen target](../../apps/desktop/scripts/linux/openplayer-vulkan.c) verifies the selected GPU's DRM render node for VA-API if available. The [CUDA mapper](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/hwdec/hwdec_cuda_vk.c) uses the Vulkan device UUID. Codec and driver support determine the actual decoder.
3. [DMA-BUF sharing](../../apps/desktop/native/src/player/video_unix/dmabuf/buffer.rs) requires matching device and driver UUIDs and compatible import and export capabilities. Missing support, a different display GPU or an import failure keeps Vulkan rendering with bounded shared memory transfer. If no candidate can render, the worker uses software rendering. The isolation policy stays in effect in both cases. No display socket is granted to the worker.

## Presenting a frame

For an unchanged video size on a visible playback window, the [Linux update callback](../../apps/desktop/native/src/player/player_view.rs) can refresh an already painted GPUI dynamic texture directly. This reuses the existing layout. First frames, resizes, loading, errors, active subtitle overlays and guest views that block the player use the regular view update. The device checks, DMA-BUF synchronization, plugin surface contract and isolation mode remain the same. [Linux measurements and test setup](../../tools/benchmarks/4.3.0.md#linux)

## Native checks

Press **Ctrl+Shift+P** while playing a local video. The renderer row reports the actual frame path. `Vulkan · DMA-BUF` means GPUI imported the frame on the GPU. `Vulkan · memfd` means the video still renders on Vulkan and reaches GPUI through shared memory. `CPU` indicates software rendering. The decoder row reports hardware decoding independently.

Use local synthetic media. Follow the [AppImage build instructions](../../tools/benchmarks/linux-vulkan-4.1.0.md#reproduce). Extract the trusted AppImage with `--appimage-extract` and set `runtime` to its extracted library directory. Run the following from the repository root, once per supported adapter. The sandbox mounts only the libraries beside the test binary.

```sh
runtime=/path/to/squashfs-root/usr/lib
test_exe=$(cargo test --locked --release -p openplayer-desktop --lib --no-run --message-format=json | \
  jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable) | .executable')
work=$(mktemp -d)
mkdir "$work/bin"
ln -s "$runtime" "$work/lib"
cp "$test_exe" "$work/bin/test"
LD_LIBRARY_PATH="$runtime" OPENPLAYER_TEST_BWRAP=1 OPENPLAYER_LINUX_VIDEO=auto \
  "$work/bin/test" \
  vulkan_video_renegotiates_coded_size sandboxed_vulkan_subtitles_and_capture \
  sandboxed_playback_resizes_and_seeks_while_paused --ignored --test-threads=1
```

Repeat with `OPENPLAYER_LINUX_VIDEO=vulkan-video` for Vulkan Video. The first two tests require the selected direct decoder. They exercise H.264 and HEVC size changes, subtitle capture and original-stream recording. The third also exercises fallback during pause. Check DMA-BUF slot messages separately during a real GPUI session, including a card different from the UI's GPU. Confirm that preview and plugin playback still use their existing paths. WSL with only llvmpipe can exercise software fallback but cannot validate Intel or NVIDIA Vulkan hardware playback.
