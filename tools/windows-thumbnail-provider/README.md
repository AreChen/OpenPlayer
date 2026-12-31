# OpenPlayer thumbnail provider

This standalone Rust workspace builds the optional File Explorer thumbnail DLL and a developer probe. Only `openplayer_thumbnail.dll` belongs in the Windows distribution. The desktop executable has no dependency on this crate.

The Shell loads CLSID `{6ABD24EF-A294-4B3B-8A54-6A291BD183F2}` as an apartment-threaded COM server in its [thumbnail isolation process](https://learn.microsoft.com/en-us/windows/win32/shell/thumbnail-providers). It supplies a read-only, seekable stream. The provider never resolves a filename or uses the user's playback profile. Registration is managed by the per-user installer. The previous Windows handler and third-party providers are preserved.

The first attempt uses Media Foundation. Supported inputs are ISO base media, QuickTime and EBML, up to 512 GiB. The Windows decoder accepts frames up to 4096 × 2160. It samples near 12% and can retry near 37% and 68% for flat or dark images. The 600 ms seek budget cannot interrupt a blocked Windows codec.

A codec failure can fall back to the bundled preview worker. The DLL must live in the installed `thumbnails` folder, one level below the executable and its pinned libmpv. The Shell host never loads libmpv. Setup primes the preview sandbox. The worker receives no media path or file handle, only length and requested size. It can request up to 32 MiB total in at most 1,024 reads of up to 256 KiB. The caller validates every range and the final dimensions. A watchdog stops the worker after 2.5 s. It cannot interrupt a blocked Shell stream call. The worker is separate from user-selected full-access playback and does not start the player UI. There is no private image cache. Output is opaque BGRA up to 1,024 pixels on its longest edge.

## Build and test on Windows

Run from the repository root in PowerShell. Set the static CRT flags only for the standalone tool build.

```powershell
$manifest = "tools/windows-thumbnail-provider/Cargo.toml"
$target = "target/windows-thumbnail-provider"
$previous = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    rtk proxy cargo build --locked --release --manifest-path $manifest --target-dir $target
    rtk proxy cargo test --locked --release --manifest-path $manifest --target-dir $target
} finally {
    $env:RUSTFLAGS = $previous
}
```

## Compare direct extraction

The probe uses the DLL next to its executable and makes no registration changes. With `--system` it calls the Windows Property Thumbnail Handler through `IInitializeWithItem`. The OpenPlayer path uses `IInitializeWithStream`. Both invoke `GetThumbnail` directly without Explorer's thumbnail cache. Timings include COM object creation and release. They exclude writing the BMP.

```powershell
$probe = "target/windows-thumbnail-provider/release/thumbnail-probe.exe"
rtk proxy $probe sample.mp4 openplayer.bmp 256 --repeat=7
rtk proxy $probe sample.mp4 windows.bmp 256 --repeat=7 --system
```

To test fallback without COM registration, stage the probe and DLL in a `thumbnails` subdirectory next to a matching local build of the desktop and libmpv. Run `openplayer-desktop.exe --openplayer-prime-thumbnails` from that build, then the staged probe. The flat directory in the example above tests Media Foundation alone.

Compare the first call separately from repeated calls. Check the BMPs for rotation, aspect ratio and scene selection. A nonzero exit status reports an unsupported input or an extraction failure.
