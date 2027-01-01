//! Exercise both windows during real libmpv playback. A screenshot taken after
//! the player repaints cannot catch a transient swap-chain resize.
use super::*;
use gpui::{
    AnyWindowHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
};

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

async fn wait_for_activation(handle: AnyWindowHandle, cx: &mut AsyncApp) -> Result<()> {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::IsIconic,
    };

    let hwnd = handle.update(cx, |_, w, _| crate::player::hwnd(w))??;
    let start = Instant::now();
    // Check the GUI thread's active HWND. Windows can keep an unrelated
    // application in the foreground when running this probe in the background.
    while unsafe { GetActiveWindow() != hwnd as _ || IsIconic(hwnd as _) != 0 } {
        ensure!(
            start.elapsed() < Duration::from_secs(2),
            "window {hwnd} did not come forward"
        );
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Editor {
    Explorer,
    Player,
}

// Only invoke the two Customize/Done headers. Explorer actions target the real
// user's registry, so read the Add/Remove controls without invoking either.
async fn inspect_menu(
    main: WindowHandle<PlayerView>,
    settings: AnyWindowHandle,
    expanded: [bool; 2],
    toggle: Option<Editor>,
    cx: &mut AsyncApp,
) -> Result<()> {
    use windows::Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, TreeScope_Descendants,
            UIA_ButtonControlTypeId, UIA_InvokePatternId, UIA_NamePropertyId,
        },
    };
    if !crate::distribution::current().direct() {
        return Ok(());
    }
    let hwnd = settings.update(cx, |_, w, _| crate::player::hwnd(w))??;
    let [
        customize,
        done,
        explorer,
        player,
        add,
        remove,
        play,
        append,
        folder,
    ] = main.update(cx, |v, _, _| {
        [
            "layout.customize",
            "layout.done",
            "settings.shellPreview.verbTitle",
            "settings.menu.playerTitle",
            "layout.add",
            "layout.remove",
            "settings.shellPreview.verbLabel",
            "settings.shellPreview.verbAppendLabel",
            "contextMenu.appendFolder",
        ]
        .map(|key| v.ui.label(key).to_string())
    })?;
    let folder_visible = main.update(cx, |v, _, _| v.ui.menu.visible("appendFolder"))?;
    cx.background_executor()
        .spawn(async move {
            let header =
                |open, group| format!("{} · {group}", if open { &done } else { &customize });
            let headers = [header(expanded[0], explorer), header(expanded[1], player)];
            let [play_visible, append_visible] =
                crate::shell_preview::play_verb_enabled().map_err(anyhow::Error::msg)?;
            let actions = [
                (play, play_visible, expanded[0]),
                (append, append_visible, expanded[0]),
                (folder, folder_visible, expanded[1]),
            ];
            // UI Automation calls back into the window, so run it off the UI thread.
            // Drop every COM object on this same thread before CoUninitialize.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
            let result = (|| -> Result<()> {
                let client: IUIAutomation =
                    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
                let root = unsafe { client.ElementFromHandle(HWND(hwnd as _))? };
                let button = |name: &str| unsafe {
                    let condition = client
                        .CreatePropertyCondition(UIA_NamePropertyId, &name.into())
                        .ok()?;
                    let node = root.FindFirst(TreeScope_Descendants, &condition).ok()?;
                    (node.CurrentControlType().ok()? == UIA_ButtonControlTypeId).then_some(node)
                };
                let start = Instant::now();
                while !headers.iter().all(|label| button(label).is_some())
                    || !actions.iter().all(|(label, on, open)| {
                        let action = if *on { &remove } else { &add };
                        button(&format!("{action} · {label}")).is_some() == *open
                    })
                {
                    ensure!(
                        start.elapsed() < Duration::from_secs(3),
                        "missing menu controls for {headers:?}"
                    );
                    std::thread::sleep(Duration::from_millis(40));
                }
                eprintln!("CADENCE verified menu editors {expanded:?}");
                if let Some(group) = toggle {
                    // Let layout settle before AccessKit routes the click.
                    std::thread::sleep(Duration::from_millis(240));
                    let edit = button(&headers[group as usize]).context("missing editor button")?;
                    unsafe {
                        edit.GetCurrentPatternAs::<IUIAutomationInvokePattern>(
                            UIA_InvokePatternId,
                        )?
                        .Invoke()?;
                    }
                }
                Ok(())
            })();
            unsafe { CoUninitialize() };
            result
        })
        .await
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
    command(main, cx, "settingsSection", json!("menu"))?;
    inspect_menu(main, settings, [false, false], Some(Editor::Explorer), cx).await?;
    inspect_menu(main, settings, [true, false], Some(Editor::Player), cx).await?;
    inspect_menu(main, settings, [true, true], None, cx).await?;
    let original = main.update(cx, |v, _, _| v.ui.menu.visible("appendFolder"))?;
    for minimized in [false, true] {
        // Only toggle an in-player action, restoring its original state on pass two.
        command(main, cx, "toggleMenuItem", json!("appendFolder"))?;
        let shown = if minimized { original } else { !original };
        if minimized {
            settings.update(cx, |_, w, _| w.minimize_window())?;
        }
        player.update(cx, |_, w, _| w.activate_window())?;
        wait_for_activation(player, cx).await?;
        command(main, cx, "context", json!({"x": 240, "y": 120}))?;
        main.update(cx, |v, w, cx| -> Result<()> {
            let menu = v.ui.context.as_ref().context("missing player menu")?;
            ensure!(menu.items.iter().any(|item| item.id == "appendFolder") == shown);
            v.send_in_window("contextItem", json!("openSettings"), w, cx);
            Ok(())
        })??;
        wait_for_activation(settings, cx).await?;
        ensure!(
            main.update(cx, |v, _, _| {
                v.preferences.window == Some(settings)
                    && v.ui.settings.as_deref() == Some("menu")
                    && v.ui.menu.visible("appendFolder") == shown
                    && v.ui.context.is_none()
            })?,
            "Settings or context menu state changed on reactivation"
        );
        inspect_menu(main, settings, [true, true], None, cx).await?;
    }
    inspect_menu(main, settings, [true, true], Some(Editor::Explorer), cx).await?;
    inspect_menu(main, settings, [false, true], Some(Editor::Player), cx).await?;
    inspect_menu(main, settings, [false, false], None, cx).await?;
    eprintln!("CADENCE restored covered and minimized Settings with both menu editors open");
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
    eprintln!("CADENCE end settings-video");
    Ok(())
}
