use super::*;
use gpui::{AsyncApp, WindowHandle};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    time::Instant,
};

type Handle = WindowHandle<PlayerView>;

async fn wait(
    window: Handle,
    cx: &mut AsyncApp,
    stage: &str,
    predicate: impl Fn(&PlayerView) -> bool,
) -> Result<()> {
    let start = Instant::now();
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
        if window.update(cx, |view, _, _| predicate(view))? {
            break;
        }
        if start.elapsed() > Duration::from_secs(20) {
            let message = window.update(cx, |v, _, _| {
                (
                    v.plugins.message.clone(),
                    v.plugins.view.as_ref().and_then(|s| s.notice.clone()),
                )
            })?;
            anyhow::bail!("timeout {stage}, {message:?}")
        }
    }
    eprintln!("CADENCE view {stage} {:?}", start.elapsed());
    Ok(())
}

fn ready(view: &PlayerView) -> bool {
    view.plugins
        .view
        .as_ref()
        .is_some_and(|v| !v.working && v.job.is_none() && !v.components.is_empty())
}

async fn open(window: Handle, cx: &mut AsyncApp, id: &'static str) -> Result<()> {
    window.update(cx, |v, _, cx| {
        v.run_plugin_action(
            id.into(),
            "open".into(),
            super::super::ActionOrigin::Settings,
            cx,
        )
    })?;
    wait(window, cx, id, |v| {
        ready(v) && v.plugins.view.as_ref().unwrap().plugin == id
    })
    .await
}

async fn click(window: Handle, cx: &mut AsyncApp, id: &'static str) -> Result<()> {
    window.update(cx, |v, _, cx| {
        let view = v.plugins.view.as_ref().unwrap();
        ensure!(
            view.components.iter().any(
                |c| matches!(c,Component::Button{id:key,..}|Component::Row{id:key,..} if key==id)
            ),
            "missing {id}"
        );
        v.guest_event(ViewEvent::Click { id: id.into() }, cx);
        Ok::<_, anyhow::Error>(())
    })??;
    wait(window, cx, id, ready).await
}

pub(in crate::player::player_view) async fn probe_views(
    window: Handle,
    cx: &mut AsyncApp,
) -> Result<()> {
    let directory = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("clips");
    window.update(cx, |v, _, cx| {
        let mut options = v.controller.capture_options().clone();
        options.directory = Some(directory.clone());
        v.controller.set_capture_options(options)?;
        v.send("openPlugins", serde_json::Value::Null, cx);
        Ok::<_, anyhow::Error>(())
    })??;
    wait(window, cx, "discover", |v| {
        !v.plugins.busy && v.plugins.registry.is_some()
    })
    .await?;
    open(window, cx, "dev.openplayer.segment.export").await?;
    click(window, cx, "mark-start").await?;
    click(window, cx, "mkv").await?;
    click(window, cx, "export").await?;
    ensure!(
        directory
            .read_dir()?
            .flatten()
            .any(|e| e.path().extension().is_some_and(|ext| ext == "mkv")),
        "missing exported clip"
    );
    open(window, cx, "dev.openplayer.iptv").await?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/test.m3u", listener.local_addr()?);
    std::thread::spawn(move || -> std::io::Result<()> {
        let (mut client, _) = listener.accept()?;
        client.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut bytes = [0; 4096];
        let _ = client.read(&mut bytes)?;
        let body = "#EXTM3U\n#EXTINF:-1 group-title=\"Local\",Test\nhttps://example.com/test\n";
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    });
    window.update(cx, |v, _, cx| {
        v.plugins
            .view
            .as_mut()
            .unwrap()
            .inputs
            .insert("url".into(), cx.new(|cx| AddressInput::new(url, cx)));
    })?;
    click(window, cx, "load").await?;
    click(window, cx, "group").await?;
    window.update(cx, |v, _, cx| {
        let view = v.plugins.view.as_ref().unwrap();
        ensure!(
            view.components
                .iter()
                .any(|c| matches!(c,Component::Row{label,..} if label=="Test")),
            "missing channel"
        );
        v.toggle_plugin("dev.openplayer.iptv", cx);
        ensure!(v.plugins.view.is_none(), "disable left the view open");
        Ok::<_, anyhow::Error>(())
    })??;
    eprintln!("CADENCE end plugins");
    Ok(())
}

pub(in crate::player::player_view) async fn probe_extensions(
    window: Handle,
    cx: &mut AsyncApp,
) -> Result<()> {
    const ID: &str = "example.inspector";
    const KEY: &str = "plugin:example.inspector:inspect";
    let fixture = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("inspector-fixture");
    let folder = window.update(cx, |v, _, _| v.controller.plugin_directory().join("ins"))?;
    std::fs::create_dir_all(&folder)?;
    for name in ["example.inspector.opplugin.json", "example.inspector.wasm"] {
        std::fs::copy(fixture.join(name), folder.join(name))?;
    }
    window.update(cx, |v, _, cx| {
        v.send("reloadPlugins", serde_json::Value::Null, cx)
    })?;
    wait(window, cx, "rescan subfolder", |v| {
        !v.plugins.busy
            && v.plugins
                .registry
                .as_ref()
                .is_some_and(|r| r.plugin(ID).is_some())
    })
    .await?;
    let main = window.update(cx, |v, w, cx| -> Result<_> {
        ensure!(
            v.titlebar_actions(cx).is_empty(),
            "unapproved action visible"
        );
        v.send("togglePlugin", serde_json::json!(ID), cx);
        ensure!(v.titlebar_actions(cx).len() == 1, "missing titlebar action");
        ensure!(
            v.plugin_shortcuts().iter().any(|s| s.id == KEY),
            "missing shortcut"
        );
        ensure!(
            v.plugin_menu_rows(None, cx).len() >= 3,
            "missing context menu"
        );
        for folder in [true, false] {
            ensure!(
                v.plugin_menu_rows(Some((std::path::Path::new("C:/sample"), folder)), cx)
                    .len()
                    == 2,
                "missing selection action"
            );
        }
        v.send(
            "assignShortcut",
            serde_json::json!([KEY, "Ctrl+Shift+I"]),
            cx,
        );
        w.focus(&v.focus, cx);
        Ok(gpui::Window::window_handle(w))
    })??;
    wait(window, cx, "shortcut", |v| {
        v.ui.shortcut_bindings
            .get(KEY)
            .is_some_and(|s| s == "Ctrl+Shift+I")
    })
    .await?;
    main.update(cx, |_, w, cx| {
        w.dispatch_keystroke(gpui::Keystroke::parse("ctrl-shift-i").unwrap(), cx)
    })?;
    wait(window, cx, "window", ready).await?;
    let child = cx
        .update(|cx| {
            cx.windows()
                .into_iter()
                .find(|h| h.window_id() != main.window_id())
        })
        .context("missing independent window")?;
    click(window, cx, "refresh").await?;
    child.update(cx, |_, w, _| w.remove_window())?;
    wait(window, cx, "child closed", |v| {
        v.plugins.view.is_none() && v.ui.advancing
    })
    .await?;
    window.update(cx, |v, _, cx| {
        v.show_quick_open(
            crate::player::player_view::quick_open::QuickOpenMode::Open,
            cx,
        )
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    window.update(cx, |v, _, cx| v.probe_entry_context(cx))?;
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    // Four built-in actions, then the plugin separator and the inspector.
    main.update(cx, |_, w, cx| {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point, px};
        let position = point(px(120.), px(211.));
        let button = MouseButton::Left;
        w.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position,
                modifiers: Default::default(),
                click_count: 1,
            }),
            cx,
        );
    })?;
    wait(window, cx, "browser", ready).await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        let session = v.plugins.view.as_ref().unwrap();
        ensure!(
            session.state.ends_with("测试/clip.mp4"),
            "missing browser selection"
        );
        v.send("togglePlugin", serde_json::json!(ID), cx);
        ensure!(
            v.plugins.view.is_none() && v.titlebar_actions(cx).is_empty(),
            "disable did not clear placements"
        );
        ensure!(
            !v.plugin_shortcuts().iter().any(|s| s.id == KEY),
            "disabled shortcut exposed"
        );
        Ok(())
    })??;
    cx.background_executor()
        .timer(Duration::from_millis(400))
        .await;
    ensure!(cx.update(|cx| cx.windows().len()) == 1, "orphaned child");
    eprintln!("CADENCE end extensions");
    Ok(())
}
