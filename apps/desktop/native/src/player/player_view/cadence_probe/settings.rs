//! Exercise both windows during real libmpv playback. A screenshot taken after
//! the player repaints cannot catch a transient swap-chain resize.
use super::*;
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

#[derive(Default, Clone, Copy, Debug)]
pub(in crate::player::player_view) struct VideoUpdates {
    callbacks: usize,
    wrong_window: usize,
}

impl VideoUpdates {
    pub(in crate::player::player_view) fn record(&mut self, main: bool) {
        self.callbacks += 1;
        self.wrong_window += usize::from(!main);
    }
}

pub(super) async fn exercise(main: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let executor = cx.background_executor().clone();
    let wait = |ms| executor.timer(Duration::from_millis(ms));
    let start = sample(main, cx)?.position;
    let (player, before, extent) = main.update(cx, |v, w, cx| {
        let renderer = v.renderer.as_ref().context("video surface")?;
        let extent = renderer.probe_output_bounds().context("initial bounds")?;
        let before = renderer.probe_resizes;
        v.video_updates = VideoUpdates::default();
        v.send("settingsSection", json!("playback"), cx);
        Ok::<_, anyhow::Error>((w.window_handle(), before, extent))
    })??;
    wait(350).await;
    let settings = main
        .update(cx, |v, _, _| v.preferences.window)?
        .context("missing settings")?;
    ensure!(settings != player);
    let child_size = settings.update(cx, |_, w, _| {
        Bounds::new(point(px(0.), px(0.)), w.viewport_size()).to_device_pixels(w.scale_factor())
    })?;
    ensure!(child_size.size != extent.size, "use different window sizes");
    // GPUI routes a Windows non-client press through the same mouse listeners
    // before allowing the OS to start a drag or arm a caption button.
    settings.update(cx, |_, w, cx| -> Result<()> {
        for x in [px(42.), w.viewport_size().width - px(27.)] {
            let position = point(x, px(28.));
            let down = w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            let up = w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
            ensure!(
                down.propagate && up.propagate,
                "caption intercepted at {x:?}"
            );
        }
        Ok(())
    })??;
    let inspect = |cx: &mut AsyncApp, phase: &str| -> Result<_> {
        main.update(cx, |v, _, _| {
            let renderer = v.renderer.as_ref().context("renderer lost")?;
            let changes = renderer.probe_resizes - before;
            let updates = v.video_updates;
            eprintln!(
                "settings-video {phase}: {updates:?}, resizes={changes}, bounds={:?}",
                renderer.probe_output_bounds()
            );
            Ok::<_, anyhow::Error>((updates, changes, renderer.probe_output_bounds()))
        })?
    };
    for section in [
        "shortcuts",
        "appearance",
        "subtitles",
        "toolbar",
        "playback",
    ] {
        command(main, cx, "settingsSection", json!(section))?;
        wait(230).await;
    }
    let (pages, _, _) = inspect(cx, "pages")?;
    settings.update(cx, |_, w, _| w.resize(size(px(730.), px(520.))))?;
    wait(230).await;
    for i in 0..48 {
        player.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(50. + i as f32 * 7.), px(125.)),
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
        })?;
        wait(20).await;
    }
    let (hover, _, _) = inspect(cx, "hover")?;
    let at_close = sample(main, cx)?.position;
    settings.update(cx, |_, w, _| w.remove_window())?;
    wait(460).await;
    let (after, resizes, output) = inspect(cx, "closed")?;
    ensure!(main.update(cx, |v, _, _| v.preferences.window.is_none())?);
    ensure!(
        pages.callbacks > 0
            && hover.callbacks > pages.callbacks
            && after.callbacks > hover.callbacks,
        "lost video callbacks while changing windows"
    );
    ensure!(after.wrong_window == 0, "video updated in another window");
    ensure!(
        resizes == 0 && output == Some(extent),
        "settings changed the video viewport"
    );
    let closed = sample(main, cx)?;
    ensure!(
        closed.ready && at_close > start && closed.position > at_close,
        "playback did not progress across settings close"
    );

    // A real player resize must still be honored with Settings open.
    command(main, cx, "settingsSection", json!("playback"))?;
    wait(300).await;
    let reopened = main
        .update(cx, |v, _, _| v.preferences.window)?
        .context("settings did not reopen")?;
    player.update(cx, |_, w, _| w.resize(size(px(960.), px(540.))))?;
    wait(480).await;
    let expected = player.update(cx, |_, w, _| {
        Bounds::new(point(px(0.), px(0.)), w.viewport_size()).to_device_pixels(w.scale_factor())
    })?;
    let (resized, count, output) = inspect(cx, "player resized")?;
    ensure!(resized.callbacks > after.callbacks && resized.wrong_window == 0);
    ensure!(
        count > 0 && expected != extent && output == Some(expected),
        "video did not follow player resize"
    );
    command(main, cx, "settingsSection", json!("picture"))?;
    wait(230).await;
    main.update(cx, |v, _, cx| v.adjust_picture_in_player(cx))?;
    wait(350).await;
    ensure!(main.update(cx, |v, _, _| v.adjusting_picture() && !v.chrome_visible)?);
    let (inline, _, output) = inspect(cx, "picture overlay")?;
    ensure!(inline.wrong_window == 0 && output == Some(expected));
    main.update(cx, |v, _, cx| v.sync_settings_window(cx))?;
    wait(350).await;
    let returned = main
        .update(cx, |v, _, _| v.preferences.window)?
        .context("could not return from picture controls")?;
    ensure!(returned != reopened && returned != player);
    returned.update(cx, |_, w, _| w.remove_window())?;
    Ok(())
}
