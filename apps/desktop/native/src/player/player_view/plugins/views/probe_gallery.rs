//! Exercise an independently packaged gallery in its real detached GPUI window.
use super::*;
use gpui::{
    AnyWindowHandle, AsyncApp, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, WindowHandle, point, px,
};

const ID: &str = "example.ui.gallery";
type Handle = WindowHandle<PlayerView>;

fn wide(view: &PlayerView) -> Option<gpui::ScrollHandle> {
    view.plugins
        .view
        .as_ref()?
        .page_scroll
        .as_ref()?
        .probe_shelf("wide")
}

async fn page(window: Handle, cx: &mut AsyncApp, hwnd: isize, name: &str) -> Result<()> {
    probe::wait(window, cx, name, |view| {
        view.plugins.view.as_ref().is_some_and(|s| {
            !s.working
                && s.job.is_none()
                && s.components
                    .iter()
                    .any(|c| matches!(c, Component::FormScope { id } if id == name))
                && (name != "cards" || wide(view).is_some_and(|h| h.max_offset().x > px(0.)))
        })
    })
    .await?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    eprintln!("CADENCE gallery hwnd={hwnd} page={name}");
    if std::env::var_os("OPENPLAYER_GALLERY_CAPTURE").is_some() {
        cx.background_executor()
            .timer(Duration::from_millis(1800))
            .await;
    }
    Ok(())
}

fn click_card(
    window: Handle,
    child: AnyWindowHandle,
    cx: &mut AsyncApp,
    double: bool,
) -> Result<()> {
    let row = window
        .update(cx, |v, _, _| wide(v))?
        .context("missing wide shelf")?;
    // Hit the artwork on the first card, away from the play button and caption.
    let position = row.bounds().origin + point(px(52.), px(40.));
    ensure!(row.bounds().contains(&position));
    child.update(cx, |_, w, cx| {
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Default::default(),
            }),
            cx,
        );
        for click_count in 1..=if double { 2 } else { 1 } {
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count,
                    modifiers: Default::default(),
                }),
                cx,
            );
        }
    })
}

fn action(window: Handle, cx: &mut AsyncApp, id: &str) -> Result<()> {
    window.update(cx, |view, _, cx| {
        let s = view.plugins.view.as_ref().context("missing gallery")?;
        ensure!(
            s.components.iter().any(|c| match c {
                Component::IconTabs { items, .. } => items.iter().any(|tab| tab.id == id),
                Component::ActionBar { items } => items
                    .iter()
                    .any(|a| a.id == id && a.disabled_reason.is_none()),
                _ => false,
            }),
            "missing action {id}"
        );
        view.guest_event(ViewEvent::Click { id: id.into() }, cx);
        Ok(())
    })?
}

impl PlayerView {
    pub(in crate::player::player_view) async fn probe_gallery(
        window: Handle,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        window.update(cx, |v, _, cx| {
            v.send("openPlugins", serde_json::Value::Null, cx)
        })?;
        probe::wait(window, cx, "gallery discovery", |v| {
            !v.plugins.busy && v.plugins.registry.is_some()
        })
        .await?;
        let (main, generation) = window.update(cx, |v, w, cx| -> Result<_> {
            let registry = v.plugins.registry.as_ref().unwrap();
            ensure!(
                registry.plugin(ID).is_some(),
                "stage {ID} in the test profile"
            );
            if !v.is_plugin_enabled(registry, ID) {
                v.toggle_plugin(ID, cx);
            }
            v.send("closeSettings", serde_json::Value::Null, cx);
            v.run_plugin_action(
                ID.into(),
                "gallery".into(),
                super::super::ActionOrigin::Settings,
                cx,
            );
            Ok((
                w.window_handle().window_id(),
                v.controller.media_generation(),
            ))
        })??;
        probe::wait(window, cx, "gallery child", |v| wide(v).is_some()).await?;
        let child = cx
            .update(|cx| cx.windows().into_iter().find(|h| h.window_id() != main))
            .context("missing gallery window")?;
        let hwnd = child.update(cx, |_, w, _| crate::player::hwnd(w))??;
        for (double, target) in [(false, "detail-0-0"), (true, "detail-0-1")] {
            page(window, cx, hwnd, "cards").await?;
            click_card(window, child, cx, double)?;
            page(window, cx, hwnd, target).await?;
            action(window, cx, "back")?;
        }
        page(window, cx, hwnd, "cards").await?;
        for (tab, target) in [
            ("layout", "layout-0"),
            ("form", "form"),
            ("video", "video"),
            ("clip", "clip"),
        ] {
            action(window, cx, tab)?;
            page(window, cx, hwnd, target).await?;
        }
        child.update(cx, |_, w, _| w.remove_window())?;
        probe::wait(window, cx, "gallery closed", |v| v.plugins.view.is_none()).await?;
        ensure!(
            window.update(cx, |v, _, _| v.controller.media_generation() == generation
                && v.ui.advancing)?,
            "gallery affected playback"
        );
        eprintln!("CADENCE end ui-gallery");
        Ok(())
    }
}
