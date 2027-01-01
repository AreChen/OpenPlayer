use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{
    AppContext, Application, AsyncApp, Bounds, TitlebarOptions, WindowBounds, WindowHandle,
    WindowOptions, point, px, size,
};
use openplayer_plugin_sdk::FrameGenerationFactor;
use serde_json::{Value, json};

use super::PlayerView;
mod browser_selection;
mod color_bars;
mod interaction;
mod memory;
mod monitor;
pub(super) mod package_drop;
mod panels;
mod seek;
pub(super) mod settings;
mod shelf_scroll;
use crate::player::{
    controller::Controller,
    theme,
    video::{VideoEffect, compute_adapters},
};

struct FocusTarget;
impl gpui::Render for FocusTarget {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

fn tick_ms() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}

#[test]
#[ignore = "runs the player against an isolated Windows GPU profile"]
fn probe_xemfg_cadence() -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/xe-stack-bench")
        .canonicalize()?;
    let profile =
        PathBuf::from(std::env::var_os("APPDATA").context("isolated APPDATA")?).canonicalize()?;
    ensure!(
        profile.starts_with(&root) && profile != root,
        "set an isolated APPDATA"
    );
    ensure!(
        std::env::var("OPENPLAYER_WINDOWS_SMOKE_PROFILE")? == "cadence",
        "isolated smoke profile"
    );
    let video = PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_MEDIA").context("bench media")?);
    ensure!(video.is_file(), "test media is missing");
    let adapter = std::env::var("OPENPLAYER_BENCH_ADAPTER")
        .ok()
        .map(|value| value.parse::<u32>())
        .transpose()?;
    let variant = std::env::var("OPENPLAYER_BENCH_CASE")
        .unwrap_or_else(|_| "nr15fg2,nr15fg4,nr30fg2,nr10fg2,nr15fg6".to_owned());
    let w = std::env::var("OPENPLAYER_BENCH_WIDTH")
        .ok()
        .map(|s| s.parse::<u32>())
        .transpose()?
        .unwrap_or(1280);
    ensure!((320..=3840).contains(&w), "invalid probe width");
    let startup = matches!(
        variant.as_str(),
        "library-start" | "panel-idle" | "browser-reveal"
    );
    let extent_width = if startup { w as f32 } else { 1280. };
    let meter = variant == "audio-meter";
    if meter {
        ensure!(
            video
                .file_name()
                .is_some_and(|s| s == "quiet-continuous-test.mkv"),
            "Use a quiet synthetic meter fixture"
        );
    }
    let _preference = crate::player::remote_gpu::Preference::for_remote_session();
    let platform = gpui_platform::current_platform(false);
    let app = Application::with_platform(platform.clone()).with_assets(theme::Assets);
    let outcome = Rc::new(RefCell::new(None));
    let completion = outcome.clone();
    app.run(move |cx| {
        let open = (|| -> Result<_> {
            let display = cx.primary_display().context("display unavailable")?;
            let display_bounds = display.bounds();
            let extent = size(px(extent_width), px(720.));
            let origin = point(
                display_bounds.origin.x
                    + (display_bounds.size.width - extent.width - px(30.)).max(px(12.)),
                display_bounds.origin.y + px(60.),
            );
            let bounds = Bounds {
                origin,
                size: extent,
            };
            eprintln!(
                "CADENCE pid={} width={:?} height={:?}",
                std::process::id(),
                extent.width,
                extent.height
            );
            Ok(cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id: Some(display.id()),
                    focus: variant == "audio-focus"
                        || meter
                        || std::env::var_os("OPENPLAYER_TEST_COLOR_BARS").is_some(),
                    inactive_frame_interval: if variant == "background-default" {
                        WindowOptions::default().inactive_frame_interval
                    } else {
                        None
                    },
                    titlebar: Some(TitlebarOptions {
                        title: Some("OpenPlayer presentation test".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        let mut view = PlayerView::new(
                            adapter,
                            Controller::new(if startup { vec![] } else { vec![video] }),
                            platform,
                            None,
                            None,
                            window,
                            cx,
                        );
                        if !view.ui.muted && !meter {
                            view.send("toggleMute", Value::Null, cx);
                        }
                        view
                    })
                },
            ))
        })();
        match open {
            Ok(window) => cx
                .spawn(async move |cx| {
                    let window = match window.await {
                        Ok(window) => window,
                        Err(error) => {
                            *completion.borrow_mut() = Some(Err(error));
                            cx.update(|app| app.quit());
                            return;
                        }
                    };
                    let result = exercise(window, cx, &variant, w).await;
                    let _ = window.update(cx, |view, window, cx| {
                        view.playback(openplayer_core::PlaybackCommand::Stop, cx);
                        window.remove_window();
                    });
                    *completion.borrow_mut() = Some(result);
                    cx.update(|app| app.quit());
                })
                .detach(),
            Err(error) => {
                *completion.borrow_mut() = Some(Err(error));
                cx.quit();
            }
        }
    });
    crate::player::video::finish_render_benchmark();
    outcome
        .borrow_mut()
        .take()
        .context("probe exited before it reported")?
}

fn command(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    action: &'static str,
    value: Value,
) -> Result<()> {
    window.update(cx, |view, _, cx| view.send(action, value, cx))
}

#[derive(Debug)]
struct Snapshot {
    ready: bool,
    effects: Option<(bool, bool, u64, u64)>,
    position: f64,
    hwnd: isize,
}

fn sample(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<Snapshot> {
    window.update(cx, |view, window, _| {
        if let Some(error) = view.video_error.as_ref().or(view.ui.error.as_ref()) {
            anyhow::bail!("player error: {error}");
        }
        Ok(Snapshot {
            ready: window.visibility().is_visible() && view.ui.loaded && view.ui.advancing,
            effects: view
                .renderer
                .as_ref()
                .and_then(|renderer| renderer.bench_effect_counts()),
            position: view
                .controller
                .plugin_local_video()
                .and_then(|(mpv, _)| mpv.get_property("time-pos").ok())
                .unwrap_or(view.ui.position),
            hwnd: crate::player::hwnd(window)?,
        })
    })?
}

// A test window can exceed the physical desktop. This measures render
// workload, not visible 4K scanout on a smaller monitor.
unsafe extern "system" fn probe_size(
    handle: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::{
        Shell::DefSubclassProc,
        WindowsAndMessaging::{MINMAXINFO, WM_GETMINMAXINFO},
    };
    let result = unsafe { DefSubclassProc(handle, message, wparam, lparam) };
    if message == WM_GETMINMAXINFO && lparam != 0 {
        // Windows passes a writable MINMAXINFO for this message only.
        let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
        info.ptMaxTrackSize.x = info.ptMaxTrackSize.x.max(4096);
        info.ptMaxTrackSize.y = info.ptMaxTrackSize.y.max(2304);
    }
    result
}

async fn exercise(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    variant: &str,
    width: u32,
) -> Result<()> {
    window.update(cx, |_, window, cx| -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindowAsync};
        let handle = windows::Win32::Foundation::HWND(crate::player::hwnd(window)? as *mut _);
        if width > 1920 {
            use windows_sys::Win32::UI::Shell::SetWindowSubclass;
            ensure!(
                unsafe { SetWindowSubclass(handle.0, Some(probe_size), 1, 0) } != 0,
                "could not set probe tracking size"
            );
        }
        let _ = unsafe { ShowWindowAsync(handle, SW_SHOWNOACTIVATE) };
        cx.notify();
        Ok(())
    })??;
    if variant == "panel-idle" {
        return super::plugins::probe_panel_open(window, cx).await;
    }
    if variant == "library-start" {
        return super::plugins::probe_library_start(window, cx).await;
    }
    if variant == "browser-reveal" {
        super::quick_open::probe_open_video(window, cx).await?;
    }
    let start = Instant::now();
    loop {
        let state = sample(window, cx)?;
        if state.ready {
            eprintln!("CADENCE hwnd={} elapsed={:.3}", state.hwnd, tick_ms());
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(12),
            "playback did not start: {state:?}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    if variant == "browser-reveal" {
        command(window, cx, "context", json!({"x": 240, "y": 120}))?;
        let enabled = window.update(cx, |v, _, _| {
            v.ui.context.as_ref().is_some_and(|menu| {
                menu.items
                    .iter()
                    .any(|item| item.id == "openFileLocation" && !item.disabled)
            })
        })?;
        ensure!(enabled, "missing context menu action");
        eprintln!("browser playback ready, dispatching openFileLocation");
        window.update(cx, |v, w, cx| {
            v.send_in_window("contextItem", json!("openFileLocation"), w, cx)
        })?;
        let path = PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_MEDIA").unwrap());
        let selected = std::thread::spawn(move || {
            (0..50).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                Controller::probe_explorer_selection(&path) == Some(true)
            })
        });
        while !selected.is_finished() {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        ensure!(
            selected.join().unwrap(),
            "wrong file or hidden Explorer tab"
        );
        return Ok(());
    }
    if variant == "panel-open" {
        return super::plugins::probe_panel_open(window, cx).await;
    }
    if variant == "text-fields" {
        return super::fields::probe::exercise(window, cx).await;
    }
    if variant == "interaction" {
        return interaction::exercise(window, cx).await;
    }
    if variant == "settings-video" {
        return settings::exercise(window, cx).await;
    }
    if variant == "media-drop" {
        return package_drop::media(window, cx).await;
    }
    if variant == "seek-latency" {
        return seek::measure(window, cx).await;
    }
    if variant == "package-drop" {
        return package_drop::exercise(window, cx).await;
    }
    if variant == "shelf-scroll" {
        return shelf_scroll::exercise(window, cx).await;
    }
    if variant == "ui-gallery" {
        return PlayerView::probe_gallery(window, cx).await;
    }
    if variant == "memory" {
        return memory::exercise(window, cx).await;
    }
    if variant == "browser-hover" {
        return super::quick_open::probe_hover(window, cx).await;
    }
    if variant == "timeline-hover" {
        return super::filmstrip::probe::run(window, cx).await;
    }
    if matches!(variant, "audio-focus" | "audio-inactive" | "audio-meter") {
        use windows::Win32::UI::WindowsAndMessaging::{
            SW_MINIMIZE, SW_SHOWNOACTIVATE, ShowWindowAsync,
        };
        let mpv = window
            .update(cx, |v, _, _| v.controller.plugin_media().map(|(m, _)| m))?
            .context("media")?;
        let hwnd = windows::Win32::Foundation::HWND(sample(window, cx)?.hwnd as *mut _);
        eprintln!(
            "CADENCE ao={:?} buffer={:?}",
            mpv.get_property::<String>("current-ao"),
            mpv.get_property::<f64>("audio-buffer")
        );
        for (phase, mode) in [
            ("initial", None),
            ("defocused", None),
            ("minimized", Some(SW_MINIMIZE)),
            ("restored", Some(SW_SHOWNOACTIVATE)),
        ] {
            let other = if phase == "defocused" && variant != "audio-inactive" {
                Some(
                    cx.update(|app| {
                        app.open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(Bounds {
                                    origin: point(px(10.), px(10.)),
                                    size: size(px(220.), px(90.)),
                                })),
                                ..Default::default()
                            },
                            |_, cx| cx.new(|_| FocusTarget),
                        )
                    })
                    .await?,
                )
            } else {
                None
            };
            if let Some(mode) = mode {
                let _ = unsafe { ShowWindowAsync(hwnd, mode) };
            }
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let active = window.update(cx, |_, w, _| {
                (w.is_window_active(), w.visibility().is_visible())
            })?;
            let start = Instant::now();
            let mut last = start;
            let first = mpv.get_property::<f64>("audio-pts")?;
            let mut audio = first;
            let mut max_gap = Duration::ZERO;
            let mut drift = 0f64;
            for _ in 0..80 {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let pts = mpv.get_property::<f64>("audio-pts")?;
                if pts > audio {
                    max_gap = max_gap.max(last.elapsed());
                    last = Instant::now();
                }
                drift = drift.max((pts - first - start.elapsed().as_secs_f64()).abs());
                audio = pts;
            }
            eprintln!(
                "CADENCE {phase} active/visible={active:?} wall={:.2} audio={:.2} max_gap={:?} drift={drift:.3} A/V={:?}",
                start.elapsed().as_secs_f64(),
                audio - first,
                max_gap.max(last.elapsed()),
                mpv.get_property::<f64>("avsync")
            );
            if let Some(other) = other {
                other.update(cx, |_, w, _| w.remove_window())?;
            }
        }
        eprintln!("CADENCE end audio-focus");
        return Ok(());
    }
    if matches!(variant, "background" | "background-default") {
        let before = sample(window, cx)?;
        for _ in 0..12 {
            ensure!(
                !window.update(cx, |_, w, _| w.is_window_active())?,
                "Window received focus"
            );
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
        }
        let after = sample(window, cx)?;
        ensure!(
            after.ready && after.position > before.position,
            "Background playback stopped"
        );
        eprintln!(
            "CADENCE end {variant} inactive=true elapsed={:.2}",
            after.position - before.position
        );
        return Ok(());
    }
    if let Some(mode) = variant.strip_prefix("monitor-") {
        return monitor::exercise(window, cx, mode).await;
    }
    if variant == "seek-monitor" {
        // Use a local clip at least 60 s long. Exercise the actual shortcut,
        // including the gap between the last preview and precise positioning.
        let main = window.update(cx, |v, w, cx| {
            v.set_monitor(true, cx);
            w.window_handle()
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(1700))
            .await;
        let before = sample(window, cx)?.position;
        let mut stalled = 0;
        for step in 0..60 {
            if step < 30 && step % 3 == 0 {
                main.update(cx, |_, w, cx| {
                    w.dispatch_keystroke(gpui::Keystroke::parse("right").unwrap(), cx)
                })?;
            }
            cx.background_executor()
                .timer(Duration::from_millis(22))
                .await;
            window.update(cx, |v, _, _| -> Result<()> {
                let rows = v.renderer.as_ref().and_then(|r| r.monitor_rows());
                ensure!(
                    v.monitor_visible()
                        && v.ui.playing
                        && v.decode_stats.is_some()
                        && rows.is_some_and(|rows| rows
                            .first()
                            .is_some_and(|row| row[0].0 == "monitor.input")),
                    "lost input row during seek at sample {step}"
                );
                stalled += u32::from(!v.ui.advancing);
                Ok(())
            })??;
        }
        let after = sample(window, cx)?;
        ensure!(
            after.ready && (49.5..54.).contains(&(after.position - before)),
            "seek result: {before} -> {after:?}"
        );
        window.update(cx, |v, _, cx| {
            v.playback(openplayer_core::PlaybackCommand::SetPaused(true), cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        let paused = sample(window, cx)?.position;
        for (key, expected) in [("left", paused - 50.), ("right", paused)] {
            for _ in 0..10 {
                main.update(cx, |_, w, cx| {
                    w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx)
                })?;
                cx.background_executor()
                    .timer(Duration::from_millis(65))
                    .await;
            }
            // Do not use the UI's optimistic position as proof of delivery.
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            window.update(cx, |v, _, _| -> Result<()> {
                let (mpv, _) = v.controller.plugin_media().context("no media")?;
                let actual = mpv.get_property::<f64>("time-pos")?;
                eprintln!("CADENCE {key} paused: expected {expected}, got {actual}");
                ensure!(
                    mpv.get_property::<bool>("pause")?
                        && !mpv.get_property::<bool>("seeking")?
                        && (expected - actual).abs() < 0.1,
                    "did not settle on precise paused position"
                );
                Ok(())
            })??;
        }
        eprintln!(
            "CADENCE end {variant}: position {before} -> {}, sampling {stalled}/60",
            after.position
        );
        return Ok(());
    }
    if variant == "presentation250" {
        window.update(cx, |v, _, cx| {
            v.set_monitor(true, cx);
        })?;
        for _ in 0..4 {
            cx.background_executor()
                .timer(Duration::from_millis(1400))
                .await;
            window.update(cx, |v, _, _| -> Result<()> {
                let (mpv, _) = v.controller.plugin_media().context("no media")?;
                let renderer = v.renderer.as_ref().context("renderer")?;
                let report = renderer.report().context("missing submissions")?;
                eprintln!(
                    "CADENCE {:?} -> {:?}, decoder={:?}, drops={:?}/{:?}",
                    renderer.source_label(),
                    renderer.output_label(),
                    mpv.get_property::<String>("hwdec-current"),
                    mpv.get_property::<i64>("frame-drop-count"),
                    mpv.get_property::<i64>("decoder-frame-drop-count")
                );
                for [(key, value), (other, second)] in report.rows().into_iter().take(3) {
                    eprintln!("CADENCE {key} {value}  {other} {second}");
                }
                if let Some(memory) = &v.memory_monitor {
                    for [(key, value), (other, second)] in &memory.rows {
                        eprintln!("CADENCE {key} {value}  {other} {second}");
                    }
                }
                Ok(())
            })??;
        }
        eprintln!("CADENCE end {variant}");
        return Ok(());
    }
    if variant == "picture250" {
        command(window, cx, "settingsSection", json!("picture"))?;
        window.update(cx, |v, _, cx| {
            let mut pic = v.controller.picture;
            pic.sdr_only = true;
            v.change_picture(pic, cx);
        })?;
        let measure = |cx: &mut AsyncApp| {
            window.update(cx, |v, _, _| -> Result<_> {
                let r = v.renderer.as_ref().context("missing renderer")?;
                eprintln!(
                    "CADENCE color {:?} -> {:?}",
                    r.source_label(),
                    r.output_label()
                );
                ensure!(
                    r.output_label() == Some("SDR · 10-bit"),
                    "SDR fallback failed"
                );
                r.probe_gradient()
            })
        };
        cx.background_executor()
            .timer(Duration::from_millis(550))
            .await;
        let (levels, base) = measure(cx)??;
        command(window, cx, "brightness", json!(125))?;
        cx.background_executor()
            .timer(Duration::from_millis(550))
            .await;
        let (_, brighter) = measure(cx)??;
        eprintln!("CADENCE gradient {levels} levels, brightness sums {base} -> {brighter}");
        ensure!(
            levels > 256 && brighter > base,
            "expected a 10-bit gradient and brighter image"
        );
        window.update(cx, |v, _, cx| v.change_picture(Default::default(), cx))?;
        command(window, cx, "closeSettings", Value::Null)?;
        // A resize must preserve the back buffer format and the new dimensions.
        window.update(cx, |_, w, _| w.resize(size(px(940.), px(530.))))?;
        cx.background_executor()
            .timer(Duration::from_millis(550))
            .await;
        ensure!(measure(cx)??.0 > 256, "lost color depth on resize");
        if let Ok(sdr) = std::env::var("OPENPLAYER_BENCH_SDR") {
            let hdr = std::env::var("OPENPLAYER_BENCH_MEDIA")?;
            for path in [&sdr, &hdr, &sdr, &hdr] {
                window.update(cx, |v, _, cx| {
                    v.playback(
                        openplayer_core::PlaybackCommand::Open(vec![path.clone()]),
                        cx,
                    )
                })?;
                let start = Instant::now();
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    if window.update(cx, |v, _, _| {
                        v.ui.loaded
                            && v.ui.position > 0.15
                            && v.picture_output()
                                .is_some_and(|out| out.contains("8-bit") == (*path == sdr))
                    })? {
                        break;
                    }
                    ensure!(
                        start.elapsed() < Duration::from_secs(8),
                        "stale output after file change"
                    );
                }
            }
            eprintln!("CADENCE SDR and HDR switches passed");
        }
        eprintln!("CADENCE end {variant}");
        return Ok(());
    }
    if variant == "high-depth" {
        let supported = window.update(cx, |v, _, _| {
            let (mpv, _) = v.controller.plugin_local_video()?;
            for key in [
                "video-params/pixelformat",
                "video-params/plane-depth",
                "video-params/hw-pixelformat",
                "video-params/gamma",
                "video-params/primaries",
                "video-out-params/gamma",
            ] {
                eprintln!("CADENCE {key} {:?}", mpv.get_property::<String>(key));
            }
            super::plugins::frame_generation::enhancement_format_supported(&mpv)
        })?;
        ensure!(
            supported == Some(false) && sample(window, cx)?.ready,
            "expected standard playback"
        );
        eprintln!("CADENCE end high-depth");
        return Ok(());
    }
    if variant == "native" {
        window.update(cx, |v, _, cx| v.toggle_plugin("example.pass", cx))?;
        command(
            window,
            cx,
            "runPluginAction",
            json!(["example.pass", "filter"]),
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        command(window, cx, "setNeuralRendering", json!(true))?;
        cx.background_executor().timer(Duration::from_secs(3)).await;
        let last = sample(window, cx)?;
        ensure!(
            matches!(last.effects,Some((true,false,n,0)) if n>1),
            "pass-through filter failed {last:?}"
        );
        eprintln!("CADENCE end native {last:?}");
        return Ok(());
    }
    if variant == "catalog-load" {
        let task = super::plugins::views::library::scan_fixture(cx)?;
        let start = Instant::now();
        let initial = sample(window, cx)?.position;
        let mut gaps = Vec::new();
        while start.elapsed() < Duration::from_secs(5) {
            let at = Instant::now();
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            gaps.push(at.elapsed().as_micros());
        }
        gaps.sort_unstable();
        let advance = sample(window, cx)?.position - initial;
        eprintln!(
            "CADENCE library playback delta={advance:.3}s timer p95={}us max={}us",
            gaps[gaps.len() * 95 / 100],
            gaps.last().unwrap()
        );
        ensure!(advance > 0., "No playback");
        if let Some(task) = task {
            task.await?;
        }
        return Ok(());
    }
    if variant == "workspace310" {
        return super::plugins::probe_workspace(window, cx).await;
    }
    if variant == "views240" {
        return super::plugins::probe_240(window, cx).await;
    }
    if variant == "studio" {
        return super::plugins::probe_studio(window, cx).await;
    }
    let interpolation = std::env::var("OPENPLAYER_BENCH_INTERPOLATOR")
        .unwrap_or_else(|_| "dev.openplayer.xefg".to_owned());
    // The isolated benchmark profile receives external fixtures from the script.
    // Never grant implicit trust to the same IDs in a normal player profile.
    window.update(cx, |v, _, cx| {
        for id in [
            "dev.openplayer.capture.tools",
            "dev.openplayer.network.stream",
            "dev.openplayer.subtitle.typography",
            "dev.openplayer.segment.export",
            "dev.openplayer.iptv",
            "dev.openplayer.dlssnr",
            interpolation.as_str(),
        ] {
            v.toggle_plugin(id, cx);
        }
    })?;
    if matches!(variant, "providers" | "providers-recover") {
        ensure!(
            interpolation == "dev.openplayer.lsfg4",
            "Stage LSFG4 with -Interpolator"
        );
        window.update(cx, |v, _, cx| v.toggle_plugin("dev.openplayer.xefg", cx))?;
    }
    if variant == "disclosure" {
        window.update(cx, |v, _, cx| {
            v.playback(openplayer_core::PlaybackCommand::Stop, cx);
            v.send("openPlugins", Value::Null, cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        for (id, open) in [
            ("dev.openplayer.capture.tools", true),
            ("dev.openplayer.dlssnr", true),
            ("dev.openplayer.dlssnr", false),
        ] {
            window.update(cx, |v, _, cx| {
                v.send("expandPluginSettings", json!(id), cx);
            })?;
            let start = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                if window.update(cx, |v, _, _| v.plugin_details_settled(open.then_some(id)))? {
                    break;
                }
                ensure!(
                    start.elapsed() < Duration::from_secs(10),
                    "plugin disclosure did not settle for {id}"
                );
            }
            eprintln!("CADENCE disclosure {id} open={open} {:?}", start.elapsed());
        }
        eprintln!("CADENCE end disclosure");
        return Ok(());
    }
    if variant == "extensions" {
        return super::plugins::probe_extensions(window, cx).await;
    }
    if variant == "plugins" {
        return super::plugins::probe_views(window, cx).await;
    }
    // Apply the physical size after the normal player has fitted the clip.
    let target = [width, width * 9 / 16];
    window.update(cx, |_, window, _| {
        let scale = window.scale_factor();
        window.resize(size(px(width as f32 / scale), px(target[1] as f32 / scale)));
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(350))
        .await;
    let measured = window.update(cx, |_, window, _| {
        let pixels = Bounds::new(point(px(0.), px(0.)), window.viewport_size())
            .to_device_pixels(window.scale_factor())
            .size;
        [pixels.width.0 as u32, pixels.height.0 as u32]
    })?;
    ensure!(measured == target, "expected {target:?}, got {measured:?}");
    eprintln!("CADENCE physical viewport {measured:?}");
    command(
        window,
        cx,
        "runPluginAction",
        json!([interpolation, "open-frame-generation"]),
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    command(
        window,
        cx,
        "runPluginAction",
        json!(["dev.openplayer.dlssnr", "open-neural-rendering"]),
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    command(window, cx, "closeSettings", Value::Null)?;
    let adapters = compute_adapters()?;
    for (index, device) in adapters.iter().enumerate() {
        eprintln!("GPU {index} {} {}", device.name, device.pci);
    }
    for (key, effect) in [
        ("OPENPLAYER_BENCH_NR_GPU", VideoEffect::NeuralRendering),
        ("OPENPLAYER_BENCH_FG_GPU", VideoEffect::FrameGeneration),
    ] {
        let gpu = std::env::var(key)
            .ok()
            .map(|s| s.parse::<usize>())
            .transpose()?
            .map(|index| {
                adapters
                    .get(index)
                    .map(|d| d.id)
                    .context("unknown GPU index")
            })
            .transpose()?;
        window.update(cx, |view, _, _| {
            view.controller.set_compute_gpu(effect, gpu)
        })?;
    }
    if matches!(variant, "providers" | "providers-recover") {
        return provider_switches(window, cx, variant == "providers-recover").await;
    }
    if variant == "rapid" || variant == "loop" {
        window.update(cx, |view, _, cx| {
            view.monitor = true;
            cx.notify();
        })?;
    }
    if variant == "rapid" {
        return rapid_switches(window, cx, &interpolation).await;
    }
    let modes = [
        ("plain", 0, None),
        ("nr15", 15, None),
        ("fg2", 0, Some(FrameGenerationFactor::X2)),
        ("nr10solo", 10, None),
        ("nr10coldfg2", 10, Some(FrameGenerationFactor::X2)),
        ("nr15fg2", 15, Some(FrameGenerationFactor::X2)),
        ("loop", 15, Some(FrameGenerationFactor::X2)),
        ("nr15fg3", 15, Some(FrameGenerationFactor::X3)),
        ("nr15fg3seek", 15, Some(FrameGenerationFactor::X3)),
        ("nr15fg4", 15, Some(FrameGenerationFactor::X4)),
        ("nr30fg2", 30, Some(FrameGenerationFactor::X2)),
        ("nr10fg2", 10, Some(FrameGenerationFactor::X2)),
        ("nr15after", 15, Some(FrameGenerationFactor::X2)),
        ("nr10again", 10, Some(FrameGenerationFactor::X2)),
        ("nr15fg6", 15, Some(FrameGenerationFactor::X6)),
        ("fg3", 0, Some(FrameGenerationFactor::X3)),
        ("fg3seek", 0, Some(FrameGenerationFactor::X3)),
        ("fg4", 0, Some(FrameGenerationFactor::X4)),
    ];
    ensure!(
        variant.split(',').all(|s| modes.iter().any(|m| m.0 == s)),
        "unknown benchmark case"
    );
    for (name, nr, fg) in modes {
        if !variant.split(',').any(|requested| requested == name) {
            continue;
        }
        eprintln!("CADENCE switching {name} {:.3}", tick_ms());
        command(
            window,
            cx,
            "setNeuralRenderingRate",
            json!(if nr == 0 { 15 } else { nr }),
        )?;
        command(window, cx, "setNeuralRendering", json!(nr > 0))?;
        command(window, cx, "setFrameGeneration", json!(fg))?;
        let start = Instant::now();
        loop {
            let state = sample(window, cx)?;
            if state.ready
                && state.effects.map(|stats| (stats.0, stats.1))
                    == (nr > 0 || fg.is_some()).then_some((nr > 0, fg.is_some()))
            {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(22),
                "{name} did not start: {state:?}"
            );
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        cx.background_executor()
            .timer(Duration::from_millis(900))
            .await;
        if matches!(name, "fg3seek" | "nr15fg3seek") {
            command(window, cx, "togglePlayback", Value::Null)?;
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            window.update(cx, |v, _, cx| {
                v.playback(openplayer_core::PlaybackCommand::SeekTo(6.), cx);
            })?;
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let paused = sample(window, cx)?;
            ensure!(
                (paused.position - 6.).abs() < 0.5,
                "seek failed: {paused:?}"
            );
            command(window, cx, "togglePlayback", Value::Null)?;
            command(window, cx, "setFrameGenerationResolution", json!("p720"))?;
            cx.background_executor().timer(Duration::from_secs(2)).await;
        }
        if name == "loop" {
            command(window, cx, "loop", json!("one"))?;
            for _ in 0..2 {
                let duration = window.update(cx, |v, _, cx| {
                    let duration = v.ui.duration;
                    v.playback(
                        openplayer_core::PlaybackCommand::SeekTo(duration - 0.65),
                        cx,
                    );
                    duration
                })?;
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let state = sample(window, cx)?;
                ensure!(
                    duration > 5. && state.position < 5. && state.ready,
                    "loop failed: {state:?}"
                );
                eprintln!("CADENCE loop to {state:?}");
            }
        }
        if std::env::var_os("OPENPLAYER_TEST_OUTPUT").is_some() && (nr > 0 || fg.is_some()) {
            probe_output(window, cx, fg.is_some()).await?;
        }
        // Keep transitions separate from steady-state samples. The assertions
        // below require the original effects to keep producing frames afterwards.
        let cycles = std::env::var("OPENPLAYER_FULLSCREEN_CYCLES")
            .ok()
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(0)
            .min(10);
        if cycles > 0 {
            let original = window.update(cx, |_, w, _| w.is_fullscreen())?;
            for _ in 0..cycles {
                for expected in [!original, original] {
                    window.update(cx, |v, w, cx| v.toggle_fullscreen(w, cx))?;
                    let start = Instant::now();
                    while !window.update(cx, |_, w, _| w.is_fullscreen() == expected)? {
                        ensure!(
                            start.elapsed() < Duration::from_secs(3),
                            "{name} fullscreen transition stalled"
                        );
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                }
            }
            eprintln!("CADENCE {name} fullscreen round trips={cycles}");
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
        }
        let first = sample(window, cx)?;
        if cycles > 0 && !first.ready {
            // A minimized or cloaked window can suspend presentation while
            // audio advances. Don't report that as six seconds of GPU stalls.
            let (visible, loaded, advancing) = window.update(cx, |v, w, _| {
                (w.visibility().is_visible(), v.ui.loaded, v.ui.advancing)
            })?;
            anyhow::bail!(
                "{name} not ready after {cycles} full-screen cycles: visible={visible}, loaded={loaded}, advancing={advancing}, {first:?}"
            );
        }
        let trace_sources =
            std::env::var_os("OPENPLAYER_TEST_SOURCE_GAPS").is_some_and(|v| v == "1");
        if trace_sources {
            window.update(cx, |view, _, _| {
                view.renderer.as_mut().unwrap().probe_sources = Some(Default::default());
            })?;
        }
        window.update(cx, |v, _, _| {
            if let Some(renderer) = &mut v.renderer {
                renderer.set_render_case(Some(name));
            }
        })?;
        eprintln!("CADENCE begin {name} {:.3} {first:?}", tick_ms());
        if std::env::var_os("OPENPLAYER_TEST_SUBTITLE_LAYER").is_some() && (nr > 0 || fg.is_some())
        {
            let mut visible = false;
            let mut cleared = false;
            for _ in 0..24 {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let (source, ink, cue) = window.update(cx, |v, _, _| -> Result<_> {
                    let (source, ink) = v.renderer.as_ref().unwrap().subtitle_pixels()?;
                    let (mpv, _) = v.controller.plugin_media().unwrap();
                    ensure!(
                        !mpv.get_property::<bool>("sub-visibility")?,
                        "Native subtitle in input"
                    );
                    let cue = !mpv
                        .get_property::<String>("sub-text")
                        .unwrap_or_default()
                        .is_empty();
                    Ok((source, ink, cue))
                })??;
                ensure!(
                    source == 0,
                    "{name} bright subtitle pixels in enhancement input: {source}"
                );
                if !visible && cue && ink > 0 {
                    command(window, cx, "togglePlayback", Value::Null)?;
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    window.update(cx, |v, _, _| -> Result<()> {
                        let (source, ink) = v.renderer.as_ref().unwrap().subtitle_pixels()?;
                        ensure!(
                            !v.ui.playing && source == 0 && ink > 0,
                            "Caption lost on pause"
                        );
                        Ok(())
                    })??;
                    command(window, cx, "togglePlayback", Value::Null)?;
                    visible = true;
                }
                cleared |= visible && !cue && ink == 0;
            }
            eprintln!("CADENCE {name} clean_source=true subtitle={visible} clear={cleared}");
            ensure!(visible && cleared, "{name} subtitle transitions failed");
        } else {
            cx.background_executor().timer(Duration::from_secs(6)).await;
        }
        let last = sample(window, cx)?;
        eprintln!("CADENCE end {name} {:.3} {last:?}", tick_ms());
        window.update(cx, |v, _, _| {
            if let Some(renderer) = &mut v.renderer {
                renderer.set_render_case(None);
            }
        })?;
        if trace_sources {
            let trace = window
                .update(cx, |view, _, _| {
                    view.renderer.as_mut()?.probe_sources.take()
                })?
                .context("missing source probe")?;
            eprintln!(
                "CADENCE submissions {name} local={} enhanced={} total={} longest_ms={:.2}",
                trace.local,
                trace.enhanced,
                trace.local + trace.enhanced,
                trace.longest.as_secs_f64() * 1000.
            );
        }
        color_bars::check(window, cx).await?;
        ensure!(
            last.position > first.position,
            "{name} playback clock stopped"
        );
        if nr > 0 || fg.is_some() {
            let a = first.effects.context("effect stopped before sample")?;
            let b = last.effects.context("effect stopped during sample")?;
            ensure!(
                (a.0, a.1) == (nr > 0, fg.is_some()) && (a.0, a.1) == (b.0, b.1),
                "{name} lost effect"
            );
            ensure!(
                b.2 > a.2,
                "{name} video stopped while the media clock advanced"
            );
            ensure!(fg.is_none() || b.3 > a.3, "{name} generated no frames");
            eprintln!(
                "CADENCE {name}: {} source, {} additional",
                b.2 - a.2,
                b.3 - a.3
            );
        }
    }
    if std::env::var_os("OPENPLAYER_TEST_SUBTITLE_LAYER").is_some() {
        command(window, cx, "setFrameGeneration", Value::Null)?;
        command(window, cx, "setNeuralRendering", json!(false))?;
        cx.background_executor()
            .timer(Duration::from_millis(350))
            .await;
        window.update(cx, |v, _, _| -> Result<()> {
            let (mpv, _) = v.controller.plugin_media().unwrap();
            ensure!(
                v.subtitle_output().is_none() && mpv.get_property::<bool>("sub-visibility")?,
                "Native subtitles not restored"
            );
            Ok(())
        })??;
        eprintln!("CADENCE restored native subtitles");
    }
    Ok(())
}

async fn probe_output(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    interpolation: bool,
) -> Result<()> {
    let proxy = interpolation
        && window.update(cx, |v, _, _| {
            v.enhancement_config().is_some_and(|config| {
                config
                    .frame_generation()
                    .is_some_and(|(provider, _)| !provider.sequence)
            })
        })?;
    if proxy {
        window.update(cx, |v, _, cx| -> Result<()> {
            let (mpv, _) = v.controller.plugin_media().unwrap();
            let error = v
                .prepare_screenshot(&mpv, Default::default(), cx)
                .err()
                .context("Proxy silently returned source")?;
            ensure!(
                error.to_string().as_str() == &*v.ui.label("plugins.captureProxy"),
                "Unexpected proxy rejection: {error}"
            );
            Ok(())
        })??;
        eprintln!("CADENCE output proxy rejected");
        return Ok(());
    }
    let stream = window.update(cx, |v, _, _| {
        v.renderer
            .as_mut()
            .unwrap()
            .capture_enhanced(false, None, false)
    })??;
    let size = cx
        .background_executor()
        .spawn(async move {
            let mut generated = 0;
            let mut last = None;
            let mut size = [0; 2];
            let mut different = false;
            let mut previous = None;
            for _ in 0..12 {
                let frame = stream.recv_timeout(Duration::from_secs(3))?;
                size = frame.size;
                ensure!(frame.rgba.len() == size[0] as usize * size[1] as usize * 4);
                ensure!(last.is_none_or(|t| frame.timestamp > t), "Unordered output");
                generated += usize::from(frame.interpolated);
                last = Some(frame.timestamp);
                different |= previous.as_ref().is_some_and(|old| old != &frame.rgba);
                previous = Some(frame.rgba);
            }
            ensure!(
                different && (generated > 0) == interpolation && generated < 12,
                "Invalid output sequence"
            );
            eprintln!("CADENCE output {size:?} generated={generated}/12");
            anyhow::Ok(size)
        })
        .await?;
    command(window, cx, "togglePlayback", Value::Null)?;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    let (mpv, shot) = window.update(cx, |v, _, cx| -> Result<_> {
        ensure!(!v.ui.playing);
        let (mpv, _) = v.controller.plugin_media().unwrap();
        let shot = v.prepare_screenshot(&mpv, Default::default(), cx)?;
        ensure!(shot.enhanced.is_some());
        Ok((mpv, shot))
    })??;
    cx.background_executor()
        .spawn(async move {
            let source = mpv.get_property::<String>("path")?;
            let directory = PathBuf::from(std::env::var_os("APPDATA").unwrap());
            let path = shot.save(
                &mpv,
                &source,
                &directory,
                openplayer_plugin_sdk::ImageFormat::Png,
            )?;
            ensure!(image::image_dimensions(&path)? == (size[0], size[1]));
            eprintln!("CADENCE paused output {}", path.display());
            anyhow::Ok(())
        })
        .await?;
    if std::env::var_os("OPENPLAYER_TEST_EXPORT_HOST").is_some() {
        use crate::player::capture::{Excerpt, export};
        let options = openplayer_plugin_sdk::VideoExport {
            enhanced: true,
            end_ms: Some(2500),
            start_ms: 500,
            ..Default::default()
        };
        let effects = window.update(cx, |v, _, _| v.export_effects(&options))??;
        let directory = PathBuf::from(std::env::var_os("APPDATA").unwrap());
        let source = PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_MEDIA").unwrap());
        cx.background_executor()
            .spawn(async move {
                let control = export::Control {
                    effects,
                    ..Default::default()
                };
                let range = Excerpt {
                    start_ms: 500,
                    end_ms: 2500,
                    progress: Default::default(),
                };
                let saved = export::export(
                    export::Input::Local(&source),
                    &directory,
                    &options,
                    &range,
                    &control,
                )?;
                eprintln!("CADENCE offline {}", saved.display());
                let info = crate::player::media_info::probe_local(&saved)?;
                ensure!(
                    info.duration_seconds.is_some_and(|v| (v - 2.).abs() < 0.1),
                    "Unexpected duration {info:?}"
                );
                let fps = info.video.and_then(|v| v.fps).unwrap_or_default();
                eprintln!("CADENCE offline fps={fps}");
                anyhow::Ok(())
            })
            .await?;
    }
    command(window, cx, "togglePlayback", Value::Null)?;
    if std::env::var_os("OPENPLAYER_TEST_RECORDING").is_some() {
        use openplayer_plugin_sdk::{RecordingEncoding, RecordingFormat};
        let directory = tempfile::Builder::new()
            .prefix("record-")
            .tempdir_in(std::env::var_os("APPDATA").unwrap())?
            .keep();
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        window.update(cx, |v, _, cx| -> Result<()> {
            let mut options = v.controller.capture_options().clone();
            options.directory = Some(directory.clone());
            v.controller.set_capture_options(options)?;
            let (mpv, source) = v.controller.plugin_media().unwrap();
            let source = source.to_owned();
            eprintln!(
                "CADENCE start clock={:?} aid={:?} audio_index={:?}",
                mpv.get_property::<f64>("time-pos"),
                mpv.get_property::<i64>("aid"),
                mpv.get_property::<i64>("current-tracks/audio/ff-index")
            );
            v.start_recording(
                "dev.openplayer.capture.tools",
                Some(&source),
                RecordingFormat::Mp4,
                RecordingEncoding::default(),
                Default::default(),
                cx,
            )
        })??;
        cx.background_executor().timer(Duration::from_secs(4)).await;
        window.update(cx, |v, _, cx| {
            v.controller.stop_capture_recording();
            v.schedule_samples(cx);
        })?;
        for _ in 0..200 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if window.update(cx, |v, _, _| !v.controller.recording_finalizing())? {
                break;
            }
        }
        let mut files = std::fs::read_dir(&directory)?.collect::<std::io::Result<Vec<_>>>()?;
        ensure!(
            files.len() == 1,
            "Expected one recording, found {} files in {}",
            files.len(),
            directory.display()
        );
        let path = files.pop().unwrap().path();
        ensure!(path.extension().is_some_and(|s| s == "mp4") && path.metadata()?.len() > 1000);
        eprintln!("CADENCE recording {}", path.display());
    }
    Ok(())
}

async fn rapid_switches(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    provider: &str,
) -> Result<()> {
    // Exercise each provider's actual range. LSFG4 supports 2/3/4, unlike XeMFG's 2/4/6.
    let mut factors = window
        .update(cx, |v, _, _| {
            let manifest = v.plugins.registry.as_ref()?.plugin(provider)?;
            Some(manifest.interpolation_factors().to_vec())
        })?
        .context("no interpolation manifest for the rapid-switch test")?;
    factors.sort_unstable();
    let high = *factors.last().context("no interpolation factors")?;
    ensure!(factors.first() == Some(&FrameGenerationFactor::X2));
    let middle = factors[factors.len() / 2];
    command(window, cx, "setNeuralRenderingRate", json!(15))?;
    command(window, cx, "setNeuralRendering", json!(true))?;
    command(window, cx, "setFrameGeneration", json!(high))?;
    let start = Instant::now();
    loop {
        let state = sample(window, cx)?;
        if state
            .effects
            .is_some_and(|stats| stats.0 && stats.1 && stats.3 > 0)
        {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(20),
            "failed to enter both effects: {state:?}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    command(window, cx, "openPlugins", Value::Null)?;
    for round in 0..28 {
        let (cap, factor) = [
            (10, FrameGenerationFactor::X2),
            (15, middle),
            (10, FrameGenerationFactor::X2),
            (30, high),
        ][round % 4];
        eprintln!(
            "CADENCE rapid round {round} NR={cap} MFG={factor:?} {:.3}",
            tick_ms()
        );
        if round % 4 == 0 {
            window.update(cx, |v, _, cx| {
                v.configure_video_option(
                    VideoEffect::NeuralRendering,
                    "style".into(),
                    (round % 3).to_string(),
                    cx,
                )
            })?;
        }
        command(window, cx, "setNeuralRenderingRate", json!(cap))?;
        if round % 5 == 0 {
            cx.background_executor()
                .timer(Duration::from_millis(105))
                .await;
        }
        command(window, cx, "setFrameGeneration", json!(factor))?;
        if round % 7 == 5 {
            window.update(cx, |view, _, cx| {
                view.playback(
                    openplayer_core::PlaybackCommand::SeekTo(13.0 + round as f64),
                    cx,
                )
            })?;
        }
        cx.background_executor()
            .timer(Duration::from_millis(160))
            .await;
    }
    command(window, cx, "closeSettings", Value::Null)?;
    command(window, cx, "setNeuralRenderingRate", json!(10))?;
    command(
        window,
        cx,
        "setFrameGeneration",
        json!(FrameGenerationFactor::X2),
    )?;
    cx.background_executor().timer(Duration::from_secs(2)).await;
    let first = sample(window, cx)?;
    eprintln!("CADENCE begin rapid_final {:.3} {first:?}", tick_ms());
    cx.background_executor().timer(Duration::from_secs(6)).await;
    let last = sample(window, cx)?;
    eprintln!("CADENCE end rapid_final {:.3} {last:?}", tick_ms());
    ensure!(
        last.position > first.position,
        "video clock stopped after rapid switches"
    );
    let report = window
        .update(cx, |view, _, _| {
            view.renderer
                .as_ref()
                .and_then(|renderer| renderer.report())
        })?
        .context("Missing GPU report")?;
    for [(key, value), (other, second)] in report.rows() {
        eprintln!("CADENCE metrics {key} {value}  {other} {second}");
    }
    color_bars::check(window, cx).await?;
    let first = first
        .effects
        .context("effects stopped before the final sample")?;
    let last = last
        .effects
        .context("effects stopped during the final sample")?;
    ensure!(
        last.2 > first.2 && last.3 > first.3,
        "late phases lost video or interpolation"
    );
    Ok(())
}

async fn provider_switches(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    recover: bool,
) -> Result<()> {
    const LS: &str = "dev.openplayer.lsfg4";
    const XE: &str = "dev.openplayer.xefg";
    command(window, cx, "setNeuralRendering", json!(true))?;
    command(window, cx, "setFrameGeneration", json!(3))?;
    let steps = if recover {
        [(LS, 3, XE), (LS, 3, XE), (LS, 3, XE)]
    } else {
        [(LS, 3, XE), (XE, 2, LS), (LS, 3, XE)]
    };
    for (index, (owner, factor, other)) in steps.into_iter().enumerate() {
        let start = Instant::now();
        loop {
            let state = window.update(cx, |v, _, _| v.effect_diagnostics())?;
            let fg = &state["frameGeneration"];
            let restored = !recover
                || index == 0
                || window.update(cx, |v, _, _| v.probe_provider_failed(XE))?;
            if restored
                && fg["provider"] == owner
                && fg["factor"] == factor
                && fg["state"] == "generating"
                && state["dlssnr"]["state"] == "processed"
            {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(22),
                "Could not enable {owner}: {state}"
            );
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
        }
        let before = sample(window, cx)?
            .effects
            .context("Missing combined session")?;
        window.update(cx, |v, _, cx| v.probe_browse_provider(owner, other, cx))??;
        cx.background_executor()
            .timer(Duration::from_millis(700))
            .await;
        command(window, cx, "closePlaybackPlugin", Value::Null)?;
        cx.background_executor()
            .timer(Duration::from_millis(600))
            .await;
        let after = sample(window, cx)?
            .effects
            .context("Closing a tab stopped rendering")?;
        ensure!(
            after.0 && after.1 && after.2 > before.2 && after.3 > before.3,
            "Browsing interrupted {owner}"
        );
        eprintln!("CADENCE {owner} stayed active while browsing {other}: {before:?} -> {after:?}");
        let fg = window.update(cx, |v, _, _| v.effect_diagnostics())?;
        ensure!(
            fg["frameGeneration"]["factor"] == factor && fg["frameGeneration"]["provider"] == owner,
            "Lost selection"
        );
        match index {
            0 => command(window, cx, "setFrameGeneration", json!(2))?,
            1 if !recover => command(window, cx, "setFrameGeneration", json!(3))?,
            1 => {
                window.update(cx, |v, _, cx| {
                    v.toggle_enhancement("toggleFrameGeneration", cx)
                })?;
                let off = window.update(cx, |v, _, _| v.effect_diagnostics())?;
                ensure!(
                    off["frameGeneration"]["state"] == "off",
                    "Shortcut did not stop LSFG4"
                );
                window.update(cx, |v, _, cx| {
                    v.toggle_enhancement("toggleFrameGeneration", cx)
                })?;
            }
            _ => {}
        }
    }
    eprintln!("CADENCE end providers recovery={recover}");
    Ok(())
}
