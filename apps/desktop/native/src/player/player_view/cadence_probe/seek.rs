//! Paused 10 × 5 s arrow burst. A second mpv client timestamps restarts
//! without consuming controller events or reading optimistic UI positions.
use super::*;
use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput};
use libmpv2::events::Event;
use openplayer_core::PlaybackCommand;
use std::sync::mpsc;

pub(super) async fn measure(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let (main, mpv) = window.update(cx, |v, w, cx| {
        v.playback(PlaybackCommand::SetPaused(true), cx);
        (
            w.window_handle(),
            v.controller.plugin_media().map(|(m, _)| m),
        )
    })?;
    let mpv = mpv.context("missing media")?;
    ensure!(mpv.isolated() && mpv.get_property::<f64>("duration")? > 55.);
    let executor = cx.background_executor().clone();
    let held = std::env::var_os("OPENPLAYER_BENCH_HOLD").is_some();
    let path = mpv.get_property::<String>("hwdec-current")?;
    for run in 0..3 {
        window.update(cx, |v, _, cx| v.playback(PlaybackCommand::SeekTo(1.25), cx))?;
        executor.timer(Duration::from_millis(900)).await;
        let initial = mpv.get_property::<f64>("time-pos")?;
        ensure!(!mpv.get_property::<bool>("seeking")? && (initial - 1.25).abs() < 0.05);
        let mut events = mpv.create_client(None)?;
        let (wake, rx) = mpsc::sync_channel(1);
        events.set_wakeup_callback(move || {
            let _ = wake.try_send(());
        });
        let (tx, restarts) = mpsc::channel();
        let (stop, done) = mpsc::channel::<()>();
        let observer = std::thread::spawn(move || {
            while let Err(mpsc::TryRecvError::Empty) = done.try_recv() {
                if rx.recv_timeout(Duration::from_millis(20)).is_err() {
                    continue;
                }
                while let Some(event) = events.wait_event(0.) {
                    if matches!(event, Ok(Event::PlaybackRestart)) {
                        let _ = tx.send(Instant::now());
                    }
                }
            }
        });
        let first = Instant::now();
        let mut last = first;
        let key = Keystroke::parse("right").unwrap();
        for index in 0..10 {
            if index > 0 {
                let gap = Duration::from_millis(75).saturating_sub(last.elapsed());
                executor.timer(gap).await;
            }
            last = Instant::now();
            main.update(cx, |_, w, cx| {
                w.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: key.clone(),
                        is_held: held && index > 0,
                        prefer_character_input: false,
                    }),
                    cx,
                );
                if !held || index == 9 {
                    w.dispatch_event(
                        PlatformInput::KeyUp(KeyUpEvent {
                            keystroke: key.clone(),
                        }),
                        cx,
                    );
                }
            })?;
        }
        executor.timer(Duration::from_millis(1600)).await;
        let _ = stop.send(());
        observer.join().unwrap();
        let times: Vec<_> = restarts.try_iter().filter(|&at| at >= first).collect();
        let final_time = mpv.get_property::<f64>("time-pos")?;
        ensure!(
            mpv.get_property::<bool>("pause")?
                && !mpv.get_property::<bool>("seeking")?
                && (final_time - initial - 50.).abs() < 0.05,
            "unexpected target {initial} -> {final_time}"
        );
        let end = times
            .last()
            .and_then(|t| t.checked_duration_since(last))
            .context("missing final restart")?;
        eprintln!(
            "SEEK hw={path} held={held} run={run} span={} first={} final={} restarts={} position={final_time}",
            last.duration_since(first).as_millis(),
            times[0].duration_since(first).as_millis(),
            end.as_millis(),
            times.len()
        );
    }
    Ok(())
}
