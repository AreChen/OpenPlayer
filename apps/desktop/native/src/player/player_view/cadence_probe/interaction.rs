use super::*;
use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta,
    ScrollEvent, ScrollSource, TouchPhase,
};

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let main = window.update(cx, |_, w, _| w.window_handle())?;
    let video = window.update(cx, |v, _, _| !v.ui.audio_only)?;
    let power = |phase: &str, playing: bool| -> Result<()> {
        let report = std::process::Command::new("powercfg")
            .arg("/requests")
            .output()?;
        let output = String::from_utf8_lossy(&report.stdout).replace('\0', "");
        let system = output.contains("OpenPlayer media playback");
        let display = output.contains("OpenPlayer video playback");
        eprintln!("CADENCE {phase} powercfg system={system} display={display}");
        ensure!(
            report.status.success(),
            "powercfg requires an elevated test session"
        );
        ensure!(
            system == playing && display == (playing && video),
            "unexpected power request during {phase}"
        );
        Ok(())
    };
    power("playing", true)?;
    command(window, cx, "settingsSection", json!("shortcuts"))?;
    let wait = |cx: &AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
    wait(cx, 500).await;
    let (settings, scroll) = window.update(cx, |v, _, _| {
        (
            v.preferences.window.unwrap_or(main),
            v.settings_scroll.clone(),
        )
    })?;
    let position = scroll.bounds().center();
    eprintln!(
        "interaction bounds={:?} max={:?}",
        scroll.bounds(),
        scroll.max_offset()
    );
    for (i, delta) in [
        ScrollDelta::Lines(point(0., -0.025)),
        ScrollDelta::Lines(point(0.025, 0.)),
        ScrollDelta::Pixels(point(px(0.), px(-1.))),
        ScrollDelta::Lines(point(0., -3.)),
    ]
    .into_iter()
    .enumerate()
    {
        let before = scroll.offset().y;
        settings.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            for _ in 0..10 {
                w.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta,
                        modifiers: Default::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                    cx,
                );
            }
        })?;
        wait(cx, 150).await;
        let after = scroll.offset().y;
        eprintln!("CADENCE interaction delta={delta:?} {before:?} -> {after:?}");
        ensure!(
            if i == 1 {
                before == after
            } else {
                after < before
            },
            "settings scroll {delta:?}"
        );
    }
    command(window, cx, "closeSettings", Value::Null)?;
    wait(cx, 400).await;
    command(window, cx, "controlsIdle", json!(1))?;
    command(window, cx, "assignMouse", json!(["single", "playPause"]))?;
    command(window, cx, "assignMouse", json!(["double", "off"]))?;
    let size = window.update(cx, |_, w, _| w.viewport_size())?;
    let center = point(size.width / 2., size.height / 2.);
    let motion = |cx: &mut AsyncApp, position| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
        })
    };
    let click = |cx: &mut AsyncApp, dx: f32| {
        main.update(cx, |_, w, cx| {
            let button = MouseButton::Left;
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position: center,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position: center + point(px(dx), px(0.)),
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
    };
    motion(cx, center)?;
    wait(cx, 350).await;
    click(cx, 12.)?;
    wait(cx, 250).await;
    ensure!(
        window.update(cx, |v, _, _| v.ui.playing)?,
        "drag toggled playback"
    );
    click(cx, 0.)?;
    wait(cx, 500).await;
    power("paused", false)?;
    ensure!(
        !window.update(cx, |v, _, _| v.ui.playing)?,
        "single click did not pause"
    );
    command(window, cx, "resetShortcuts", Value::Null)?;
    click(cx, 0.)?;
    click(cx, 0.)?;
    wait(cx, 500).await;
    power("resumed", true)?;
    ensure!(
        window.update(cx, |v, _, _| v.ui.playing)?,
        "default double click did not resume"
    );
    motion(cx, point(center.x, size.height - px(50.)))?;
    wait(cx, 1350).await;
    ensure!(
        window.update(cx, |v, _, _| v.chrome_visible)?,
        "controls hidden under pointer"
    );
    motion(cx, center)?;
    wait(cx, 1300).await;
    ensure!(
        window.update(cx, |v, _, _| !v.chrome_visible
            && v.chrome_alpha == 0.
            && v.transport_tick.is_none())?,
        "controls remained visible after idle"
    );
    motion(cx, point(center.x + px(2.), center.y))?;
    wait(cx, 300).await;
    ensure!(
        window.update(cx, |v, _, _| v.chrome_visible)?,
        "controls failed to reappear"
    );
    // A move outside after releasing capture must not restart the idle timer.
    click(cx, 0.)?;
    motion(cx, point(px(-3.), center.y))?;
    wait(cx, 250).await;
    ensure!(
        window.update(cx, |v, _, _| v.pointer_exited
            && !v.chrome_visible
            && v.chrome_alpha == 0.
            && v.transport_tick.is_none())?,
        "controls waited for idle after leaving the active window"
    );
    motion(cx, center)?;
    command(window, cx, "controlsIdle", json!(0))?;
    wait(cx, 1200).await;
    ensure!(
        window.update(cx, |v, _, _| v.chrome_visible && v.idle_task.is_none())?,
        "always show still timed out"
    );
    command(window, cx, "assignMouse", json!(["single", "playPause"]))?;
    command(window, cx, "assignMouse", json!(["double", "advance"]))?;
    let before = window.update(cx, |v, _, _| v.ui.position)?;
    click(cx, 0.)?;
    click(cx, 0.)?;
    wait(cx, 700).await;
    ensure!(
        window.update(cx, |v, _, _| v.ui.playing && v.ui.position > before + 3.)?,
        "double click fired the single action or failed to seek"
    );
    click(cx, 0.)?;
    wait(cx, 650).await;
    ensure!(
        !window.update(cx, |v, _, _| v.ui.playing)?,
        "deferred single click did not pause"
    );
    command(window, cx, "togglePlayback", Value::Null)?;
    wait(cx, 450).await;
    power("playing again", true)?;
    command(window, cx, "stopPlayback", Value::Null)?;
    wait(cx, 500).await;
    power("stopped", false)?;
    eprintln!("CADENCE end interaction");
    Ok(())
}
