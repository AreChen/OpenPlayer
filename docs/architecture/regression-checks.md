# Native player checks

Run the Rust tests and Clippy on each target. Use a disposable OS account or profile when validating installation and file associations. The [package workflow](../../.github/workflows/package-validation.yml) exercises installed copies and records evidence for the candidate binaries.

- **Open and browse.** Double-click the empty window. Navigate using the editable address, play from a thumbnail, save a folder and a media favorite, then relaunch. Check the last folder, sort, category, media filter and favorites. Open several media files together and check the playlist.
- **Play.** Try video, pure audio, subtitles and a stream. Verify moving frames, audio, seek, pause, frame stepping, track selection, volume and media properties. Check that narrow controls fit and the pointer and controls hide after inactivity.
- **Window.** Play portrait and landscape footage, drag-resize, then press Ctrl+H to resume fitting. Check dragging from the stage, fullscreen, titlebar actions, focus and keyboard input. On Linux verify both X11 and Wayland. On macOS also open a file from Finder with the application already running.
- **Update.** Exercise the installed package on an isolated release feed. Verify the original package survives a failed download, bad checksum or cancellation. Install the next fixture and confirm playback, favorites and history after relaunch. Windows uses NSIS, macOS opens the downloaded DMG, and Linux tests both apt and AppImage replacement. [Harness](../../apps/desktop/scripts/run-upgrade-smoke.mjs)

## Performance comparisons

Before timing a warm folder, check a mix of portrait and landscape clips against individual previews. Repeat after hovering, resorting and relaunching. Check that **Show in folder** selects the requested filename, including spaces and non-ASCII characters.

For Windows 2.3 and later, stage the full installer and the smaller update with both checksums. Check the HTTP request log for a matching libmpv and confirm it requests only the smaller package. With a missing or different runtime the client should choose the full installer. Standalone execution of the smaller package must leave the installation unchanged.

For an installed update, throttle the download and check the byte counter, percentage and speed. Interrupt a transfer and corrupt a package separately. Neither failure should launch setup. Retry a valid update, check that exactly one updated player opens and verify the retained settings. Run the interactive installer separately to check the normal finish page.

Start with Windows. Use the [reference figures](roadmap.md#performance-references) to guide investigation. A measurement alone never blocks a build, merge or release. Report freezes, failure to release resources and lost playback as separate functional issues.

1. Record the build or commit, OS, CPU, GPU and driver, display refresh, viewport in physical pixels, power mode, media, cache state, active decoder and plugin settings. Use the same machine, media and settings for the released build and the candidate. Keep separate reports for different machines. For context, repeat comparable scenarios in mpv, PotPlayer on Windows and VLC where available.
2. Measure cold launch from process start to the first interactive window. Separately time an open in a running app to the first visible video frame, a browser request to the first visible browser view, and input to visible feedback. Report cold and warm runs separately. Retain sample counts and raw timings, and report medians and tail latency when the sample size supports it.
3. Sample idle, browsing, preview playback, normal playback and the settled state after stop. Use the same settling interval and record it. Compare Windows private working set, process CPU and GPU memory separately. Repeat open, seek, loop and stop to distinguish retained caches from continuing growth. Record the equivalent OS metric by name on macOS and Linux.
4. Compare 1080p, 4K and, where supported, 8K. Record codec, bit depth, source rate and hardware decode status. For effects, separate target rate, submitted base frames, generated frames and visible frame intervals. Note skipped frames, GPU waits and fallback behavior. A playback clock advancing alone cannot demonstrate visible output.

## Published build upgrade

The [automated fixture](../../.github/workflows/package-validation.yml) builds two versions from the same checkout. For the 2.1.0 migration, also test a real upgrade in a disposable account on each supported package path.

1. Install the matching [published 2.0.5 package](https://github.com/AreChen/OpenPlayer/releases/tag/v2.0.5). Seed known history and resume positions, directory and media favorites, theme, keyboard shortcuts, playback bar visibility and an approved SDK 2.0.0 plugin. Keep a copy of the isolated profile.
2. Play a different file and stream in Incognito. Turn it off during playback, stop and restart. Confirm the old entries remain visible and neither private item appears.
3. Upgrade in place using the candidate installer or package. Relaunch with the same profile. Check playback, saved state and plugin actions. Unchanged packages should retain approval. Check that a changed plugin asks for approval again.
4. Record the source and destination versions, package type, platform and result. Keep the existing cancellation, checksum failure and next-patch checks as separate evidence.

## CUDA XeMFG and DLSS NR on Windows x64

Use a Windows x64 profile with the verified runtimes, a 60 Hz display and a seekable local SDR clip with audio and an object moving a fixed distance in every source frame. Test a 10 fps clip and a 24 or 30 fps clip. Record the GPU, driver, display refresh, video size and active backend. Compare standard playback, CUDA XeMFG at 2×, 4× and 6×, DLSS NR, and both effects together. [CUDA XeMFG setup](../plugins/native-sdk.md#cuda-xemfg-frame-generation-on-windows-x64) · [DLSS NR setup](../plugins/native-sdk.md#dlss-nr-on-windows-x64)

- Open both effects from the playback bar and from Settings. Hide one control and show a normally hidden plugin control. Relaunch and confirm the choices persist. Resize to a narrow window and open available controls from the overflow.
- Capture the window at the display refresh rate and count the changes in the moving object's position against the capture timestamps. Confirm that the visible object moves through intermediate positions between consecutive source frames. Use a fast camera pointed at the display if desktop capture misses the video plane.
- Compare a detailed video region with **Show original** and **Show enhanced** at the same paused timestamp and output size. Change style, strength, texture detail and local tone independently. Enable the automatic skin mask and change skin detail. Relaunch to verify the saved settings and frame rate limit.
- Test 30 fps media at 4× with NR off and then with NR limited to 15 fps. Verify interpolation targets of 120 and 60 fps respectively, while the media clock keeps advancing at its normal speed. Confirm that GPU pressure can display base frames while recovering. Record the measured display cadence separately from the requested target.
- With 30 fps media at 1280×720, switch NR and XeMFG in this order without reopening the file. Use 15 fps at 2×, 15 fps at 4×, 30 fps at 2×, 10 fps at 2× and finally 15 fps at 6×. After each change, allow one second to settle and measure six seconds of playback. Compare submitted source frames and additional frames queued separately. For the final step, 90 source frames and 450 additional frames describe the target on that timeline. Check for a frozen picture, effect restarts and long DXGI calls even if audio advances.
- Switch between 2×, 4× and 6× in quick succession. Seek backwards and forwards during playback, including while the NR limit is active. Verify the first frame after a seek is a base frame and that interpolation resumes. Resize and disable each effect while the other is active.
- Use two NVIDIA adapters with identical names. Confirm they appear once per physical GPU with distinct PCI addresses. Assign each effect to a different card, relaunch and verify the saved UUIDs and actual execution adapters. Repeat with both effects on the same card.
- Loop a short clip with both effects enabled through several end-of-file boundaries. Verify that enhancement resumes after each boundary and that a stalled GPU queue gets a bounded rebuild while standard playback continues. Loop across two compatible clips and confirm the selected effects carry through the transition.
- Exercise pause, resume, exact seek, seekbar drag, frame stepping, resize, fullscreen, and control and subtitle redraws. Check that GPUI controls remain visible and interactive, and verify that interpolation history resets across seeks and size changes.
- Disable each effect and its plugin during playback. Stop, replace media and exit with effects active. Confirm that playback and controls continue when an effect is disabled, and that the runtime files are released when their effect stops.
- Start with missing or mismatched DLLs, an unsupported adapter, HDR, an unknown frame rate or a stream. Confirm that the panel reports the condition and that standard playback is usable. Check the ordinary playback baseline on Windows, macOS and Linux, including X11 and Wayland.
