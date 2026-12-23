#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some()
        && std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--profile"))
    {
        use std::os::unix::process::CommandExt;
        let error = match std::env::current_exe() {
            Ok(exe) => std::process::Command::new(exe.with_file_name("openplayer-mcp"))
                .args(std::env::args_os().skip(1))
                .exec(),
            Err(error) => error,
        };
        eprintln!("Unable to start OpenPlayer MCP: {error}");
        std::process::exit(1);
    }
    #[cfg(windows)]
    openplayer_renderer::Cadence::begin_source_benchmark(std::time::Instant::now());
    openplayer_desktop_lib::run();
    #[cfg(windows)]
    openplayer_renderer::Cadence::finish_source_benchmark();
}
