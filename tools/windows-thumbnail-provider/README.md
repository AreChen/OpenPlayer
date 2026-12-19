# OpenPlayer thumbnail provider

This standalone Rust workspace builds the optional File Explorer thumbnail DLL and a developer probe. Only `openplayer_thumbnail.dll` belongs in the Windows distribution. The desktop executable has no dependency on this crate.

The Shell loads CLSID `{6ABD24EF-A294-4B3B-8A54-6A291BD183F2}` as an apartment-threaded COM server in its default [thumbnail isolation process](https://learn.microsoft.com/en-us/windows/win32/shell/thumbnail-providers). It supplies a read-only, seekable stream. The provider does not need a filename, launch OpenPlayer, load libmpv or maintain a second thumbnail cache. Registration is managed outside this DLL.

Media Foundation and the installed Windows video decoders determine codec availability. Input is limited to ISO base media / QuickTime and EBML containers, 512 GiB per stream and 4096 × 2160 pixels per decoded frame. The provider requests video only, samples near 12% of the duration, and can retry near 37% and 68% for flat or very dark images. The 600 ms retry budget stops additional seeks. It cannot preempt a blocked system codec. The returned 32-bit bitmap fits the requested size up to 1024 pixels along its longest edge.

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

Compare the first call separately from repeated calls. Check the BMPs for rotation, aspect ratio and scene selection. A nonzero exit status reports an unsupported input or an extraction failure.
