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
