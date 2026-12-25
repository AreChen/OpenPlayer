use super::*;
use gpui::{AsyncApp, WindowHandle};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    time::Instant,
};

type Handle = WindowHandle<PlayerView>;

pub(super) async fn wait(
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
    wait(window, cx, "interactive", ready).await?;
    window.update(cx, |v, _, cx| {
        let view = v.plugins.view.as_ref().unwrap();
        ensure!(
            view.components.iter().any(
                |c| matches!(c,Component::Button{id:key,..}|Component::Row{id:key,..} if key==id)
                    || matches!(c,Component::Tabs{items,..} if items.iter().any(|(key,_)|key==id))
                    || matches!(c,Component::IconTabs{items,..} if items.iter().any(|tab|tab.id==id))
                    || matches!(c,Component::ActionBar{items} if items.iter().any(|action|action.id==id && action.disabled_reason.is_none()))
                    || matches!(c,Component::Search{submit,clear,..} if submit==id || clear.as_deref()==Some(id))
                    || matches!(c,Component::Choices{items,..} if items.iter().any(|item|item.id==id))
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
    if window.update(cx, |v, _, _| {
        v.plugins.view.as_ref().unwrap().export_options.is_some()
    })? {
        return super::editor::probe_export(window, cx).await;
    }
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
            .insert("url".into(), AddressInput::inline(url, cx));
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
            v.plugin_menu_rows(None, cx).is_empty(),
            "unexpected default menu entry"
        );
        for (key, _, _) in v.menu_choices() {
            v.send("toggleMenuItem", serde_json::json!(key), cx);
        }
        ensure!(
            v.plugin_menu_rows(None, cx).len() >= 2,
            "missing context menu"
        );
        v.send("resetMenu", serde_json::Value::Null, cx);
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

// Verify the native window position, not just the press that arms a drag.
async fn check_wall_pointer(window: Handle, cx: &mut AsyncApp) -> Result<()> {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point, px};
    let main = window.update(cx, |_, w, _| gpui::Window::window_handle(w))?;
    let press = |cx: &mut AsyncApp, button, position, shift| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position,
                    click_count: 1,
                    modifiers: gpui::Modifiers {
                        shift,
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                cx,
            );
        })
    };
    let release = |cx: &mut AsyncApp, button, position, shift| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    modifiers: gpui::Modifiers {
                        shift,
                        ..Default::default()
                    },
                }),
                cx,
            );
        })
    };
    let handle = window.update(cx, |_, w, _| crate::player::hwnd(w))??;
    let bounds = || -> Result<_> {
        use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::GetWindowRect};
        let mut rect = RECT::default();
        ensure!(unsafe { GetWindowRect(handle as _, &mut rect) } != 0);
        Ok((rect.left, rect.top))
    };
    let tile = point(px(150.), px(140.));
    for origin in [point(px(160.), px(22.)), tile] {
        press(cx, MouseButton::Left, origin, false)?;
        ensure!(
            window.update(cx, |v, _, _| v.drag_origin == Some(origin))?,
            "missing window drag at {origin:?}"
        );
        for delta in [point(px(18.), px(9.)), point(px(-2.), px(1.))] {
            let before = bounds()?;
            ensure!(
                window.update(cx, |v, _, _| v.drag_origin == Some(origin))?,
                "drag interrupted at {origin:?} before {delta:?}"
            );
            let scale = main.update(cx, |_, w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: origin + delta,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                w.scale_factor()
            })?;
            let expected = (
                before.0 + (f32::from(delta.x) * scale).round() as i32,
                before.1 + (f32::from(delta.y) * scale).round() as i32,
            );
            for _ in 0..40 {
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
                if bounds()? == expected {
                    break;
                }
            }
            let after = bounds()?;
            eprintln!("CADENCE drag at {origin:?}: {before:?} -> {after:?}");
            ensure!(
                after == expected,
                "expected OS window at {expected:?}, got {after:?}"
            );
        }
        release(cx, MouseButton::Left, origin, false)?;
        ensure!(
            window.update(cx, |v, _, _| v.drag_origin.is_none())?,
            "window drag not released"
        );
        // Re-arming TrackMouseEvent on release queues WM_MOUSELEAVE when
        // the physical pointer is outside this synthetic drag. Let Windows
        // deliver it before injecting the next independent press.
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    press(cx, MouseButton::Left, tile, true)?;
    ensure!(
        window.update(cx, |v, _, _| v.drag_origin.is_none())?,
        "swap started a window drag"
    );
    release(cx, MouseButton::Left, tile, true)?;
    for expected in [true, false] {
        press(cx, MouseButton::Middle, tile, false)?;
        release(cx, MouseButton::Middle, tile, false)?;
        for _ in 0..40 {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if window.update(cx, |_, w, _| w.is_fullscreen() == expected)? {
                break;
            }
        }
        ensure!(
            window.update(cx, |_, w, _| w.is_fullscreen() == expected)?,
            "middle-click fullscreen {expected}"
        );
    }
    eprintln!("CADENCE title and tile drag routing / middle-click fullscreen ok");
    Ok(())
}

/// Run only with the isolated cadence fixture, the 2.4 wall and a silent video.
pub(in crate::player::player_view) async fn probe_240(
    window: Handle,
    cx: &mut AsyncApp,
) -> Result<()> {
    use openplayer_plugin_sdk::{SessionCommand as Cmd, VideoState};
    const WALL: &str = "dev.openplayer.multi.stream.wall";
    window.update(cx, |v, _, cx| {
        v.send("openPlugins", serde_json::Value::Null, cx)
    })?;
    wait(window, cx, "2.4 discovery", |v| {
        !v.plugins.busy && v.plugins.registry.is_some()
    })
    .await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        {
            let id = WALL;
            let registry = v.plugins.registry.as_ref().unwrap();
            ensure!(
                registry.plugin(id).is_some(),
                "missing {id} from {:?}",
                v.controller.plugin_directory()
            );
            if !v.is_plugin_enabled(registry, id) {
                v.toggle_plugin(id, cx);
            }
        }
        Ok(())
    })??;
    open(window, cx, WALL).await?;
    let src = std::env::var("OPENPLAYER_BENCH_MEDIA")?;
    if let Ok(path) = std::env::var("OPENPLAYER_WALL_BENCH") {
        window.update(cx, |v, _, cx| v.add_sources(vec![path; 4], false, cx))??;
        wait(window, cx, "four active streams", |v| {
            v.plugins
                .view
                .as_ref()
                .unwrap()
                .wall
                .feeds
                .iter()
                .all(|f| f.snapshot().position_ms > 1500)
        })
        .await?;
        fn cpu() -> f64 {
            use windows::Win32::{
                Foundation::FILETIME,
                System::Threading::{GetCurrentProcess, GetProcessTimes},
            };
            let mut k = FILETIME::default();
            let mut u = FILETIME::default();
            unsafe {
                GetProcessTimes(
                    GetCurrentProcess(),
                    &mut FILETIME::default(),
                    &mut FILETIME::default(),
                    &mut k,
                    &mut u,
                )
                .unwrap();
            }
            let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
            (ticks(k) + ticks(u)) as f64 / 1e7
        }
        let counters =
            |v: &mut PlayerView, _: &mut gpui::Window, _: &mut gpui::Context<PlayerView>| {
                v.plugins
                    .view
                    .as_ref()
                    .unwrap()
                    .wall
                    .feeds
                    .iter()
                    .map(|f| (f.snapshot().position_ms, f.drawn()))
                    .collect::<Vec<_>>()
            };
        let scanning = library::scan_fixture(cx)?;
        let before = window.update(cx, counters)?;
        let start = Instant::now();
        let initial = cpu();
        let mut gaps = vec![];
        let seconds = std::env::var("OPENPLAYER_WALL_SECONDS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(12)
            .clamp(4, 3600);
        while start.elapsed() < Duration::from_secs(seconds) {
            let t = Instant::now();
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            gaps.push(t.elapsed().as_micros());
        }
        let elapsed = start.elapsed().as_secs_f64();
        let cores = (cpu() - initial) / elapsed;
        gaps.sort_unstable();
        let after = window.update(cx, counters)?;
        let rates = after
            .iter()
            .zip(&before)
            .map(|((t, b), (t0, a))| {
                (
                    t.saturating_sub(*t0),
                    ((b - a) as f64 / elapsed * 10.).round() / 10.,
                )
            })
            .collect::<Vec<_>>();
        eprintln!(
            "WALL CPU {:.2} cores {:.1}% UI timer p95 {}us max {}us (position delta ms, submitted fps) {rates:?}",
            cores,
            100. * cores / std::thread::available_parallelism()?.get() as f64,
            gaps[gaps.len() * 95 / 100],
            gaps.last().unwrap()
        );
        ensure!(
            rates.len() == 4 && rates.iter().all(|&(dt, fps)| dt > 0 && fps > 0.),
            "no frames or progress"
        );
        if let Some(task) = scanning {
            task.await?;
        }
        click(window, cx, "controls").await?;
        click(window, cx, "close-all").await?;
        click(window, cx, "stop").await?;
        return Ok(());
    }
    let preview = std::env::var_os("OPENPLAYER_WALL_PREVIEW").is_some();
    for n in [2, 4, 9, 16] {
        window.update(cx, |v, _, cx| {
            let count = v.plugins.view.as_ref().unwrap().wall.feeds.len();
            v.add_sources(vec![src.clone(); n - count], false, cx)
        })??;
        wait(window, cx, &format!("{n} distinct visible frames"), |v| {
            let wall = &v.plugins.view.as_ref().unwrap().wall;
            v.guest_surfaces.len() + v.guest_frames.len() == n
                && wall.feeds.iter().all(|f| {
                    f.snapshot().position_ms > 100
                        && ((f.bright() && v.guest_surfaces.contains_key(&f.id))
                            || v.guest_frames
                                .get(&f.id)
                                .and_then(|i| i.as_bytes(0))
                                .is_some_and(|bytes| {
                                    bytes
                                        .as_chunks::<4>()
                                        .0
                                        .iter()
                                        .step_by(79)
                                        .any(|p| p[1] > 64)
                                }))
                })
        })
        .await?;
        if n == 4 {
            wait(window, cx, "D3D11 submission statistics", |v| {
                v.plugins
                    .view
                    .as_ref()
                    .unwrap()
                    .wall
                    .feeds
                    .iter()
                    .all(|f| f.stats().submitted > 0.)
            })
            .await?;
        }
        if n == 4 && preview {
            for tab in ["watch", "layout", "controls", "watch"] {
                click(window, cx, tab).await?;
                eprintln!("PREVIEW {tab}");
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        }
        if n == 4 {
            check_wall_pointer(window, cx).await?;
            window.update(cx, |v, w, cx| v.check_wall_gestures(w, cx))??;
            wait(window, cx, "layout after closing", |v| {
                v.guest_surfaces.len() + v.guest_frames.len() == 2
            })
            .await?;
        }
    }
    click(window, cx, "controls").await?;
    click(window, cx, "pause").await?;
    wait(window, cx, "all paused", |v| {
        v.plugins
            .view
            .as_ref()
            .unwrap()
            .wall
            .feeds
            .iter()
            .all(|f| f.snapshot().state == VideoState::Paused)
    })
    .await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        let second = v.plugins.view.as_ref().unwrap().wall.feeds[1].id;
        v.session_command(Cmd::Focus { id: Some(second) }, cx)?;
        v.session_command(Cmd::Zoom { id: Some(second) }, cx)?;
        let feeds = &v.plugins.view.as_ref().unwrap().wall.feeds;
        ensure!(
            feeds.iter().filter(|f| f.snapshot().audible).count() == 1
                && feeds[1].snapshot().audible,
            "focus"
        );
        ensure!(
            v.add_sources(vec![src], false, cx).is_err(),
            "17th session accepted"
        );
        v.session_command(
            Cmd::Seek {
                id: None,
                milliseconds: 3200,
            },
            cx,
        )
    })??;
    wait(window, cx, "synchronous seek", |v| {
        v.plugins
            .view
            .as_ref()
            .unwrap()
            .wall
            .feeds
            .iter()
            .all(|f| f.snapshot().position_ms.abs_diff(3200) < 150)
    })
    .await?;
    let main = window.update(cx, |v, w, cx| {
        w.focus(&v.focus, cx);
        gpui::Window::window_handle(w)
    })?;
    for (key, target) in [("right", 8200), ("left", 3200)] {
        main.update(cx, |_, w, cx| {
            w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx)
        })?;
        wait(window, cx, &format!("seek selected view {key}"), |v| {
            let feeds = &v.plugins.view.as_ref().unwrap().wall.feeds;
            feeds[1].snapshot().audible
                && feeds.iter().enumerate().all(|(i, f)| {
                    f.snapshot()
                        .position_ms
                        .abs_diff(if i == 1 { target } else { 3200 })
                        < 150
                })
        })
        .await?;
    }
    wait(window, cx, "zoom detaches hidden surfaces", |v| {
        v.guest_surfaces.len() <= 1
    })
    .await?;
    window.update(cx, |v, _, cx| v.session_command(Cmd::Zoom { id: None }, cx))??;
    wait(window, cx, "restore paused tiles", |v| {
        v.guest_surfaces.len() + v.guest_frames.len() == 16
    })
    .await?;
    click(window, cx, "play").await?;
    click(window, cx, "watch").await?;
    wait(window, cx, "subscription", |v| {
        v.plugins
            .view
            .as_ref()
            .unwrap()
            .components
            .iter()
            .filter(|c| matches!(c, Component::SessionRow { .. }))
            .count()
            == 16
    })
    .await?;
    let workers = window.update(cx, |v, _, _| {
        v.plugins
            .view
            .as_ref()
            .unwrap()
            .wall
            .feeds
            .iter()
            .map(|f| f.lifetime())
            .collect::<Vec<_>>()
    })?;
    click(window, cx, "controls").await?;
    click(window, cx, "close-all").await?;
    click(window, cx, "stop").await?;
    wait(window, cx, "textures and decoders released", |v| {
        v.guest_surfaces.is_empty()
            && v.guest_frames.is_empty()
            && workers.iter().all(|alive| !alive())
    })
    .await?;
    click(window, cx, "network").await?;
    window.update(cx, |v, _, cx| {
        v.plugins.view.as_mut().unwrap().inputs.insert(
            "sources".into(),
            AddressInput::inline("http://127.0.0.1:1/missing".into(), cx),
        );
    })?;
    click(window, cx, "add").await?;
    wait(window, cx, "network retry", |v| {
        v.plugins
            .view
            .as_ref()
            .unwrap()
            .wall
            .feeds
            .first()
            .is_some_and(|f| f.snapshot().state == VideoState::Reconnecting)
    })
    .await?;
    window.update(cx, |v, _, cx| {
        v.add_sources(vec![std::env::var("OPENPLAYER_BENCH_MEDIA")?], false, cx)
    })??;
    wait(window, cx, "local survives broken stream", |v| {
        v.plugins.view.as_ref().unwrap().wall.feeds[1]
            .snapshot()
            .position_ms
            > 150
    })
    .await?;
    if let Ok(url) = std::env::var("OPENPLAYER_BENCH_STREAM") {
        ensure!(
            url.starts_with("http://127.0.0.1:"),
            "Use a local HTTP fixture"
        );
        wait(window, cx, "ready for HTTP", ready).await?;
        click(window, cx, "network").await?;
        window.update(cx, |v, _, cx| {
            v.plugins
                .view
                .as_mut()
                .unwrap()
                .inputs
                .insert("sources".into(), AddressInput::inline(url, cx));
        })?;
        click(window, cx, "add").await?;
        wait(window, cx, "HTTP playback", |v| {
            let feeds = &v.plugins.view.as_ref().unwrap().wall.feeds;
            feeds.len() == 3
                && feeds[2].snapshot().position_ms > 100
                && (v.guest_surfaces.contains_key(&feeds[2].id)
                    || v.guest_frames.contains_key(&feeds[2].id))
        })
        .await?;
    }
    window.update(cx, |v, _, cx| {
        let id = v.plugins.view.as_ref().unwrap().wall.feeds[1].id;
        v.session_command(
            Cmd::Seek {
                id: Some(id),
                milliseconds: 8000,
            },
            cx,
        )
    })??;
    wait(window, cx, "progress before fallback", |v| {
        v.plugins.view.as_ref().unwrap().wall.feeds[1]
            .snapshot()
            .position_ms
            >= 7900
    })
    .await?;
    window.update(cx, |v, _, _| {
        let feed = &v.plugins.view.as_ref().unwrap().wall.feeds[1];
        feed.tx.send_modify(|s| {
            s.software = true;
            s.retry += 1;
        });
    })?;
    wait(window, cx, "software fallback", |v| {
        let feed = &v.plugins.view.as_ref().unwrap().wall.feeds[1];
        !v.guest_surfaces.contains_key(&feed.id)
            && v.guest_frames.contains_key(&feed.id)
            && feed.snapshot().position_ms >= 7900
            && feed.stats().submitted > 0.
            && !feed.stats().gpu
    })
    .await?;
    window.update(cx, |v, _, cx| v.toggle_plugin(WALL, cx))?;
    wait(window, cx, "disabled", |v| {
        v.plugins.view.is_none() && v.guest_surfaces.is_empty() && v.guest_frames.is_empty()
    })
    .await?;
    Ok(())
}

const LIBRARY: &str = "dev.openplayer.media.library";

/// The caller stages the independently built Wasm in the isolated cadence profile.
async fn open_workspace(window: Handle, cx: &mut AsyncApp) -> Result<()> {
    window.update(cx, |v, _, cx| {
        v.send("openPlugins", serde_json::Value::Null, cx)
    })?;
    wait(window, cx, "library discovery", |v| {
        !v.plugins.busy && v.plugins.registry.is_some()
    })
    .await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        let registry = v.plugins.registry.as_ref().unwrap();
        ensure!(
            registry.plugin(LIBRARY).is_some(),
            "stage media-library in {:?}",
            v.controller.plugin_directory()
        );
        if !v.is_plugin_enabled(registry, LIBRARY) {
            v.toggle_plugin(LIBRARY, cx);
        }
        Ok(())
    })??;
    window.update(cx, |v, _, cx| {
        v.controller
            .set_plugin_playback_control_visible(LIBRARY, true);
        v.send("closeSettings", serde_json::Value::Null, cx);
        v.send("togglePlaybackPlugin", serde_json::json!(LIBRARY), cx);
    })?;
    wait(window, cx, "one-click media library", |v| {
        ready(v) && v.plugins.view.as_ref().unwrap().plugin == LIBRARY
    })
    .await
}

impl PlayerView {
    /// Apply a deterministic guest response in a real workspace. No catalog scan,
    /// artwork, or user library is needed to exercise the nested scroll regions.
    pub(in crate::player::player_view) async fn probe_shelves(
        window: Handle,
        cx: &mut AsyncApp,
        response: ViewResponse,
    ) -> Result<[gpui::ScrollHandle; 4]> {
        if window.update(cx, |v, _, _| v.plugins.view.is_none())? {
            open_workspace(window, cx).await?;
        }
        window.update(cx, |v, _, cx| -> Result<()> {
            v.plugins
                .view
                .as_mut()
                .context("missing workspace")?
                .expanded = true;
            v.apply_guest_response(response, BTreeMap::new(), None, None, cx)?;
            cx.notify();
            Ok(())
        })??;
        let handles = |v: &PlayerView| {
            let s = v.plugins.view.as_ref()?;
            let page = s.page_scroll.as_ref()?;
            Some([
                s.drafts.scroll.clone(),
                page.probe_shelf("row-0")?,
                page.probe_shelf("row-1")?,
                page.probe_grid()?,
            ])
        };
        wait(window, cx, "overflowing shelves", |v| {
            handles(v).is_some_and(|[body, first, second, _]| {
                body.max_offset().y > gpui::px(0.)
                    && first.max_offset().x > gpui::px(0.)
                    && second.max_offset().x > gpui::px(0.)
            })
        })
        .await?;
        window
            .update(cx, |v, _, _| handles(v))?
            .context("shelves vanished")
    }
}

pub(in crate::player::player_view) async fn probe_workspace(
    window: Handle,
    cx: &mut AsyncApp,
) -> Result<()> {
    let key = |value: &'static str| gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(value).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    open_workspace(window, cx).await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        let session = v.plugins.view.as_ref().unwrap();
        ensure!(
            !session.expanded && !session.collapsed && !v.has_playback_control_popup(),
            "playback should start docked without an intermediate menu"
        );
        let identity = session.identity.clone();
        v.send("togglePlaybackPlugin", serde_json::json!(LIBRARY), cx);
        ensure!(v.plugins.view.as_ref().unwrap().collapsed);
        v.send("togglePlaybackPlugin", serde_json::Value::Null, cx);
        ensure!(v.playback_overflow_open());
        v.send("choosePlaybackPlugin", serde_json::json!(LIBRARY), cx);
        let restored = v.plugins.view.as_ref().unwrap();
        ensure!(
            Arc::ptr_eq(&identity, &restored.identity)
                && !restored.collapsed
                && !v.has_playback_control_popup(),
            "overflow should restore the same sidebar"
        );
        let media = PathBuf::from(std::env::var("OPENPLAYER_BENCH_MEDIA")?);
        v.plugins.view = None;
        v.invoke_with_event(
            LIBRARY.into(),
            "open".into(),
            super::super::ActionOrigin::Playback,
            ViewEvent::BrowserOpen {
                folder: true,
                path: media.parent().unwrap().to_string_lossy().into_owned(),
            },
            cx,
        );
        Ok(())
    })??;
    wait(window, cx, "expanded browser selection", |v| {
        ready(v) && v.plugins.view.as_ref().unwrap().expanded
    })
    .await?;
    crate::player::player_view::mini_player::probe_mini(window, cx).await?;
    window.update(cx, |v, _, cx| {
        let s = v.plugins.view.as_mut().unwrap();
        s.expanded = true;
        s.collapsed = false;
        cx.notify();
    })?;
    click(window, cx, "preview").await?;
    click(window, cx, "back").await?;
    click(window, cx, "settings").await?;
    click(window, cx, "density").await?;
    click(window, cx, "browse").await?;
    window.update(cx, |v, w, cx| -> Result<()> {
        let guest = v.plugins.view.as_ref().unwrap();
        ensure!(
            guest
                .components
                .iter()
                .any(|item| matches!(item, Component::Page {page} if !page.items.is_empty()))
        );
        let destination = guest
            .components
            .iter()
            .find_map(|component| match component {
                Component::Page { page } => page.items.first()?.page.clone(),
                _ => None,
            })
            .context("No library destination")?;
        v.keyboard(&key("escape"), w, cx);
        ensure!(
            v.plugins
                .view
                .as_ref()
                .is_some_and(|s| !s.expanded && !s.collapsed),
            "Escape should dock the workspace"
        );
        v.guest_event(ViewEvent::Click { id: destination }, cx);
        Ok(())
    })??;
    click(window, cx, "play").await?;
    wait(window, cx, "resume playback with controls", |v| {
        v.ui.advancing && !v.guest_blocks_player() && v.has_inline_guest()
    })
    .await?;
    window.update(cx, |v, w, cx| v.keyboard(&key("space"), w, cx))?;
    wait(window, cx, "pause shortcut", |v| {
        v.ui.loaded && !v.ui.advancing
    })
    .await?;
    window.update(cx, |v, w, cx| v.keyboard(&key("space"), w, cx))?;
    wait(window, cx, "resume shortcut", |v| v.ui.advancing).await?;
    eprintln!("CADENCE end workspace310");
    Ok(())
}

pub(in crate::player::player_view) async fn probe_library_start(
    window: Handle,
    cx: &mut AsyncApp,
) -> Result<()> {
    wait(window, cx, "blank library on startup", |v| {
        ready(v)
            && v.plugins.view.as_ref().is_some_and(|s| {
                s.expanded
                    && s.catalog.is_some()
                    && s.components
                        .iter()
                        .any(|c| matches!(c,Component::Choices{items,..} if items.iter().any(|i|i.id=="local")))
            })
    })
    .await?;
    click(window, cx, "protocol.jellyfin").await?;
    window.update(cx, |v, _, _| {
        let session = v.plugins.view.as_ref().unwrap();
        ensure!(
            session.inputs.contains_key("catalog-secret") && session.inputs.contains_key("address"),
            "Missing secure sign-in fields"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    click(window, cx, "settings").await?;
    click(window, cx, "tmdb").await?;
    for (id, query) in [("language", "en"), ("catalog-secret", "testkey")] {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        let (handle, position, hwnd) = window.update(cx, |v, w, cx| -> Result<_> {
            let input = &v.plugins.view.as_ref().unwrap().inputs[id];
            let position = input.read(cx).probe_center().context("input not painted")?;
            Ok((w.window_handle(), position, crate::player::hwnd(w)?))
        })??;
        handle.update(cx, |_, w, cx| {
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
        crate::player::player_view::quick_open::address::type_keys(hwnd, cx, query).await?;
        window.update(cx, |v, w, cx| -> Result<()> {
            let field = v.plugins.view.as_ref().unwrap().inputs[id].read(cx);
            ensure!(
                field.is_focused(w),
                "click did not focus {id} at {position:?}"
            );
            ensure!(
                field.text().eq_ignore_ascii_case(query),
                "typing failed in {id}"
            );
            ensure!(field.layout_is_current(), "stale display in {id}");
            Ok(())
        })??;
    }
    click(window, cx, "back").await?;
    click(window, cx, "sections").await?;
    click(window, cx, "save-home").await?;
    click(window, cx, "home").await?;
    eprintln!("CADENCE end library-start");
    Ok(())
}
