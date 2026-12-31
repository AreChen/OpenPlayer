# OpenPlayer changes

This is the Apache-2.0 [gpui-fast-apple 0.1.24 source](https://crates.io/crates/gpui-fast-apple/0.1.24).
The archive SHA-256 is `2b5d220867f350a7c9c2360efb2029d02e5e0db20dacd6a8581e2e839a74c63b`.
The registry manifest is retained. The redundant original manifest and standalone lockfile are omitted.

OpenPlayer modified `src/metal_renderer.rs` and `src/shaders.metal` for packed BGRA
CoreVideo surfaces, clean aperture, opaque alpha and retaining the underlying
buffer until command completion. The 420f path is still supported. When Metal
cannot import the BGRA surface, the renderer falls back to copying the frame.

Before removing this patch, check both CoreVideo tests on Apple Silicon and
the desktop isolation tests covering pause, seek, held buffers and recovery.
Use `OPENPLAYER_MACOS_VIDEO=readback` for a comparison with the CPU path.
