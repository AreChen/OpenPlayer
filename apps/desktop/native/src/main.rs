#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    openplayer_renderer::Cadence::begin_source_benchmark(std::time::Instant::now());
    openplayer_desktop_lib::run();
    #[cfg(windows)]
    openplayer_renderer::Cadence::finish_source_benchmark();
}
