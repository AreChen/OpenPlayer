# Linux Vulkan testing in 4.2

The x86-64 AppImage keeps [4.1's automatic selection](../../tools/benchmarks/linux-vulkan-4.1.0.md) on a single AMD render node with Mesa RADV. The following experimental options apply to local playback only. Set one for a single run with the player's hardware decoding enabled.

| `OPENPLAYER_LINUX_VIDEO` | Requested GPU | Decoder preference |
| --- | --- | --- |
| `vulkan-amd` | AMD | VA-API, Vulkan Video, auto-copy |
| `vulkan-intel` | Intel | VA-API, Vulkan Video, auto-copy |
| `vulkan-nvidia` | NVIDIA | NVDEC, Vulkan Video, auto-copy |

```sh
vulkaninfo --summary
OPENPLAYER_LINUX_VIDEO=vulkan-amd ./OpenPlayer_4.2.0_amd64.AppImage /path/to/generated.mp4
OPENPLAYER_LINUX_VIDEO=vulkan-intel ./OpenPlayer_4.2.0_amd64.AppImage /path/to/generated.mp4
OPENPLAYER_LINUX_VIDEO=vulkan-nvidia ./OpenPlayer_4.2.0_amd64.AppImage /path/to/generated.mp4
```

The worker tries integrated and discrete GPUs of the requested brand in Vulkan enumeration order. It skips CPU and virtual devices. If a renderer fails initialization, cannot draw a test frame or returns the wrong device or driver UUID, the worker tries the next eligible adapter. When none work it uses software rendering.

To limit one of these three modes to a particular card, set `OPENPLAYER_LINUX_VULKAN_UUID` to its `deviceUUID` from `vulkaninfo`. Use 32 hexadecimal digits or the standard 8-4-4-4-12 form. An invalid or unmatched UUID falls back to software rendering. Unset both variables to restore normal selection. Selecting software decoding in settings still disables hardware decoding. The deb uses the distribution's libmpv and lacks the private AppImage renderer.

## Device matching and fallback

The playback worker selects [mpv's Vulkan device by UUID](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/vulkan/context.c) and verifies both the device UUID and the driver UUID returned by the renderer. For AMD and Intel, the [offscreen renderer](../../apps/desktop/scripts/linux/openplayer-vulkan.c) opens the selected GPU's DRM render node for [mpv's VA display](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/hwdec/hwdec_vaapi.c). For NVIDIA, [mpv's CUDA mapper](https://github.com/mpv-player/mpv/blob/v0.42.0/video/out/hwdec/hwdec_cuda_vk.c) matches the Vulkan device UUID to the CUDA device. No display socket or new device permissions are granted to the worker.

The renderer requires DMA-BUF import support. The UI retains its own GPU selection. [DMA-BUF sharing](../../apps/desktop/native/src/player/video_unix/dmabuf/buffer.rs) requires matching device and driver UUIDs on both sides and compatible buffer support. A mismatch or failed import uses a memory surface. A failed renderer initialization keeps the worker and switches to software rendering. Actual decoding depends on the codec and driver. An auto-copy decoder can still use hardware.

## Native checks

Use local synthetic media. Follow the [AppImage build instructions](../../tools/benchmarks/linux-vulkan-4.1.0.md#reproduce). Extract the trusted AppImage with `--appimage-extract` and set `runtime` to its extracted library directory. Run the following from the repository root, once per supported adapter. The sandbox mounts only the libraries beside the test binary.

```sh
runtime=/path/to/squashfs-root/usr/lib
test_exe=$(cargo test --locked --release -p openplayer-desktop --lib --no-run --message-format=json | \
  jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable) | .executable')
work=$(mktemp -d)
ln -s "$runtime" "$work/lib"
cp "$test_exe" "$work/test"
LD_LIBRARY_PATH="$runtime" OPENPLAYER_TEST_BWRAP=1 OPENPLAYER_LINUX_VIDEO=vulkan-nvidia \
  "$work/test" \
  vulkan_video_renegotiates_coded_size sandboxed_vulkan_subtitles_and_capture \
  sandboxed_playback_resizes_and_seeks_while_paused --ignored --test-threads=1
```

The first two tests require the selected direct decoder. They exercise H.264 and HEVC size changes, subtitle capture and original-stream recording. The third also exercises fallback during pause. Check DMA-BUF slot messages separately during a real GPUI session, including a card different from the UI's GPU. Confirm that preview and plugin playback still use their existing paths. WSL with only llvmpipe can exercise software fallback but cannot validate Intel or NVIDIA Vulkan hardware playback.
