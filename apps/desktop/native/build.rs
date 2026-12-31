fn main() {
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64")
    {
        let source = "src/player/isolation/software/apple.m";
        println!("cargo:rerun-if-changed={source}");
        cc::Build::new()
            .file(source)
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("openplayer_surface");
        for framework in ["Foundation", "Metal", "IOSurface", "CoreVideo", "OpenGL"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=bsm");
    }
    #[cfg(windows)]
    embed_windows_resources();
}

#[cfg(windows)]
fn embed_windows_resources() {
    use std::{env, fs, path::PathBuf};

    let project = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("openplayer.rc");
    let icon = project.join("icons/icon.ico");
    let manifest = project.join("windows-player.manifest");
    let version = env!("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    let icon = icon.to_string_lossy().replace('\\', "/");
    let manifest = manifest.to_string_lossy().replace('\\', "/");
    let resource = format!(
        r#"
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
 FILEVERSION {numbers}
 PRODUCTVERSION {numbers}
 FILEOS 0x40004
 FILETYPE 1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "OpenPlayer\0"
            VALUE "ProductName", "OpenPlayer\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    fs::write(&output, resource).expect("failed to write OpenPlayer Windows resources");
    // GPUI links Common Controls v6 even in the lib test harness. Its
    // activation context must be present before Windows resolves imports.
    embed_resource::compile_for_everything(output, embed_resource::NONE)
        .manifest_required()
        .expect("failed to embed OpenPlayer Windows resources");
}
