//! Compare settled samples in the same process. Absolute working sets depend
//! on the graphics driver and allocator and are not pass/fail thresholds.
use super::super::QuickOpenMode;
use super::*;
use openplayer_core::PlaybackCommand;
use std::sync::Arc;
use windows_sys::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
    Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    },
};

fn report(phase: &str, index: usize) -> Result<()> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size,
        ..Default::default()
    };
    let mut handles = 0;
    // SAFETY: the process pseudo-handle is valid throughout this call and
    // the extended structure includes the counters prefix expected by K32.
    let (gdi, user) = unsafe {
        let h = GetCurrentProcess();
        ensure!(K32GetProcessMemoryInfo(h, (&raw mut memory).cast(), size) != 0);
        ensure!(GetProcessHandleCount(h, &mut handles) != 0);
        (
            GetGuiResources(h, GR_GDIOBJECTS),
            GetGuiResources(h, GR_USEROBJECTS),
        )
    };
    let mib = |bytes: usize| bytes as f64 / 1048576.;
    eprintln!(
        "MEM,{phase},{index},{:.2},{:.2},{:.2},{handles},{gdi},{user},{:.3}",
        mib(memory.PrivateUsage),
        mib(memory.PrivateWorkingSetSize),
        mib(memory.WorkingSetSize),
        tick_ms()
    );
    Ok(())
}

pub(super) async fn exercise(window: WindowHandle<PlayerView>, cx: &mut AsyncApp) -> Result<()> {
    let path = std::env::var("OPENPLAYER_BENCH_MEDIA")?;
    let cycles: usize = std::env::var("OPENPLAYER_MEMORY_CYCLES").map_or(Ok(50), |s| s.parse())?;
    ensure!((1..=10000).contains(&cycles));
    let executor = cx.background_executor().clone();
    let wait = |ms| executor.timer(Duration::from_millis(ms));
    for i in 0..cycles * 2 {
        if i > 0 {
            window.update(cx, |v, _, cx| {
                v.playback(PlaybackCommand::Open(vec![path.clone()]), cx)
            })?;
        }
        let start = Instant::now();
        loop {
            wait(65).await;
            let state = sample(window, cx)?;
            if state.ready && state.position > 0.12 {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(8),
                "cannot start {state:?}"
            );
        }
        report("play", i)?;
        let session = window
            .update(cx, |v, _, cx| {
                let session = v
                    .controller
                    .plugin_local_video()
                    .map(|(mpv, _)| Arc::downgrade(&mpv));
                v.playback(PlaybackCommand::Stop, cx);
                session
            })?
            .context("expected a local video")?;
        wait(360).await;
        report("stop", i)?;
        wait(170).await;
        ensure!(
            session.strong_count() == 0 && window.update(cx, |v, _, _| v.renderer.is_none())?,
            "previous playback still retained after stop {i}"
        );
        if (i + 1).is_multiple_of(cycles) {
            for sec in 1..=22 {
                wait(1000).await;
                report(if i < cycles { "rest1" } else { "rest2" }, sec)?;
            }
        }
    }
    for i in 1..=32 {
        window.update(cx, |v, _, cx| v.show_quick_open(QuickOpenMode::Open, cx))?;
        wait(430).await;
        window.update(cx, |v, _, cx| {
            assert!(v.quick_open.is_some());
            v.close_quick_open(cx);
        })?;
        wait(225).await;
        report("browser", i)?;
        wait(130).await;
    }
    for sec in 1..=8 {
        wait(1000).await;
        report("idle", sec)?;
    }
    eprintln!("CADENCE end memory cycles={} browser=32", cycles * 2);
    Ok(())
}
