# GPUI file clipboard interoperability

This local contribution targets [GPUI Fast for Windows](https://github.com/longbridge/gpui-fast/blob/main/crates/gpui_platform_windows/src/clipboard.rs). The default branch and the pinned 0.1.23 file had the same Git blob, `f81b2f439943bb83081990ca5f34a1eacf1d2947`, at review time. The patch is staged separately from the OpenPlayer adapter. No upstream change is assumed by this release.

## Reproduction on Windows

In `gpui-fast-windows 0.1.23`, inspect `src/clipboard.rs`. The reader handles `CF_HDROP` through `read_files`. The writer empties the clipboard, then skips `ClipboardEntry::ExternalPaths`. A paths-only item can therefore discard the previous clipboard contents without making any file available to paste.

Use a disposable desktop session for the following checks. Clipboard contents are shared across applications.

1. Create two small files under a temporary directory. Include spaces and non-ASCII characters in their names. Prepare an empty destination directory.
2. From an active GPUI window, write a single clipboard item containing both absolute paths.
3. Open the destination in Explorer and paste. Check that both names and file contents match and that both source files still exist.
4. Repeat with a text entry alongside the paths. Paste into a text editor and into the destination separately. Each receiver should be able to choose its supported format.

## Proposed upstream change

Keep the platform abstraction and the existing item type. Collect paths across entries in order and publish one native file list per write. Preserve the existing text and image formats. Validate paths and prepare the payload before emptying the clipboard. An empty paths-only request or invalid payload should leave the clipboard unchanged.

On Windows, construct a wide `DROPFILES` header followed by the original UTF-16 path units. Terminate each path with a zero unit and append the final zero unit. Use checked arithmetic for allocation size and reject internal NULs. Keep the movable allocation owned by the writer until the transfer succeeds. Release it on every failure path. Reuse the existing clipboard guard. Keep plugin permissions, file ownership and private-session checks inside the consuming application.

## Acceptance record

| Check | Evidence required | Current status |
| --- | --- | --- |
| Windows serialization | Header offset, wide flag, Unicode, two paths, final NUL | Adapter and upstream patch tests passed, including a multi-entry DragQueryFileW round trip |
| Windows native transfer | Native clipboard and Explorer paste | Native round trip passed in a private window station. Explorer paste pending |
| Mixed formats | File and text receivers can choose a format | Both formats read back independently from a single native write. External apps pending |
| Failure handling | Locked clipboard, malformed entries, failed allocation and transfer | Locked window and invalid input preserved previous text. Allocation and transfer fault injection pending |
| macOS | File URL paste into Finder with multiple names | Pending |
| Linux X11 | File list paste with spaces, percent signs and Unicode | Pending |
| Linux Wayland | Same checks in a native Wayland session, including delayed data requests | Pending |

The integration harness created a new uniquely named non-interactive window station with its own desktop. It verified the active station name before any writes, then read back text and two file paths, including a UNC share. A separate window held the clipboard open during a failed write. The test did not use the interactive clipboard. A null owner on both threads did not reliably simulate contention.

Before submitting a patch, recheck the upstream default branch and existing issues. Include a minimal GPUI reproducer, unit tests and the actual desktop results for each changed backend. Keep the Windows fix independently reviewable. Do not advertise cross-platform coverage until each backend has passed. Retire the local Windows adapter only after the pinned dependency can deliver equivalent behavior and the host can report failures accurately.
