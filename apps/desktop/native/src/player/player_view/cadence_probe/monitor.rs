//! Opt-in D3D11 observer overhead probe. Uses the normal isolated smoke
//! profile and a silent fixture. Source timestamps are independent of the UI.
use super::*;
use openplayer_plugin_runtime::PluginRegistry;
use openplayer_plugin_sdk::{ViewCommand, ViewEvent, ViewRequest};
use std::sync::Arc;

const GUEST: &str = "example.frame.sample";

fn guest(registry: &PluginRegistry, event: ViewEvent) -> Result<bool> {
    let response = registry
        .dispatch_view(
            GUEST,
            ViewRequest {
                action: "open".into(),
                event,
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
    Ok(matches!(
        response.command,
        Some(ViewCommand::ReadDiagnostics {})
    ))
}

pub(super) async fn exercise(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
    mode: &str,
) -> Result<()> {
    ensure!(
        matches!(mode, "off" | "sampling" | "visible" | "readers"),
        "unknown state"
    );
    let seconds = std::env::var("OPENPLAYER_SAMPLE_SECONDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30);
    ensure!((3..=90).contains(&seconds), "bad probe duration");
    let registry = if mode == "readers" {
        let path =
            std::env::var_os("OPENPLAYER_FRAME_MANIFEST").context("build frame_sample first")?;
        let registry = Arc::new(
            PluginRegistry::load_single(std::path::Path::new(&path)).map_err(anyhow::Error::msg)?,
        );
        ensure!(
            registry.approval_key(GUEST).is_some(),
            "frame sample manifest missing"
        );
        ensure!(
            guest(
                &registry,
                ViewEvent::Click {
                    id: "sample".into()
                }
            )?,
            "expected typed read"
        );
        Some(registry)
    } else {
        None
    };
    window.update(cx, |v, _, cx| {
        v.set_monitor(matches!(mode, "visible" | "readers"), cx);
        if mode == "sampling" {
            v.request_diagnostics(cx);
        }
    })?;
    // Warm actual media, controller, shaders and sample buffer.
    for _ in 0..5 {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        if mode == "sampling" {
            window.update(cx, |v, _, cx| v.request_diagnostics(cx))?;
        }
    }
    let start_stats = window.update(cx, |v, _, _| -> Result<_> {
        let (mpv, _) = v.controller.plugin_media().context("missing media")?;
        let metrics = openplayer_backend_mpv::decode_metrics(&mpv).context("before")?;
        let renderer = v.renderer.as_mut().context("renderer")?;
        let mut probe = crate::player::video::SourceProbe::default();
        probe.gaps.reserve(8192);
        renderer.probe_sources = Some(probe);
        Ok((metrics, v.observations.reads, v.observations.draws))
    })??;
    eprintln!("OP44-BEGIN {mode}");
    let start = Instant::now();
    let mut calls = 0;
    let mut matched = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        if let Some(registry) = &registry {
            let data = window.update(cx, |v, _, cx| -> Result<_> {
                let mcp = v.monitor_probe_call(cx)?;
                v.request_diagnostics(cx);
                let sample = v.diagnostics();
                ensure!(
                    mcp["sample"]["mediaGeneration"] == sample.media_generation,
                    "different media"
                );
                ensure!(
                    mcp["sample"]["submissions"] == serde_json::to_value(&sample.submissions)?,
                    "inconsistent snapshots"
                );
                if sample.submissions.is_some() {
                    matched += 1;
                }
                Ok(serde_json::to_string(&sample)?)
            })??;
            let r = registry.clone();
            cx.background_executor()
                .spawn(async move {
                    ensure!(
                        guest(
                            &r,
                            ViewEvent::Click {
                                id: "sample".into()
                            }
                        )?,
                        "guest read"
                    );
                    ensure!(
                        !guest(&r, ViewEvent::Completed { text: data })?,
                        "recursive read"
                    );
                    anyhow::Ok(())
                })
                .await?;
            calls += 1;
        } else if mode == "sampling" {
            window.update(cx, |v, _, cx| v.request_diagnostics(cx))?;
        }
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
    }
    let elapsed = start.elapsed().as_secs_f64();
    eprintln!("OP44-END {mode}");
    window.update(cx,|v,_,cx|->Result<()>{
        let (mpv,_)=v.controller.plugin_media().context("missing playback")?;
        let after=openplayer_backend_mpv::decode_metrics(&mpv).context("after")?;
        let renderer=v.renderer.as_mut().context("renderer")?;
        let mut probe=renderer.probe_sources.take().context("probe lost")?;
        let reads=v.observations.reads-start_stats.1;
        let draws=v.observations.draws-start_stats.2;
        let visible=matches!(mode,"visible"|"readers");
        ensure!(v.memory_monitor.is_some()==visible,"memory monitor visibility mismatch");
        if visible {ensure!(renderer.monitor_rows().is_some(),"missing presentation counters");}
        let n=probe.gaps.len();
        ensure!(n>5,"no frames");
        probe.gaps.sort_unstable();
        let ms=|q:usize|probe.gaps[((n-1)*q)/100].as_secs_f64()*1e3;
        let delta=|a:Option<u64>,b:Option<u64>|a.zip(b).and_then(|(a,b)|a.checked_sub(b));
        eprintln!("OP44-RESULT {}",json!({
          "case":mode,"seconds":elapsed,"p50":ms(50),"p95":ms(95),"p99":ms(99),"max":ms(100),"count":probe.local,"fps":probe.local as f64/elapsed,
          "decodeDrops":delta(after.decoder_dropped,start_stats.0.decoder_dropped),"mpvDrops":delta(after.dropped,start_stats.0.dropped),
          "decoder":after.decoder,"renderer":renderer.render_path(),"calls":calls,"matched":matched,"reads":reads,"draws":draws,"sample":v.diagnostics()
        }));
        if mode=="off" {ensure!(reads==0 && v.decode_stats.is_none(),"sampling while idle");}
        else {ensure!(reads>0 && reads<=(seconds as usize)*2+1,"unexpected sample frequency");}
        if mode=="readers" {ensure!(matched>0,"no shared samples");}
        v.set_monitor(false,cx);
        Ok(())
    })??;
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    window.update(cx, |v, _, _| -> Result<()> {
        ensure!(v.memory_monitor.is_none(), "hidden memory sampler");
        ensure!(
            v.renderer.as_ref().and_then(|r| r.monitor_rows()).is_none(),
            "hidden presentation counters"
        );
        Ok(())
    })??;
    if matches!(mode, "sampling" | "readers") {
        cx.background_executor()
            .timer(Duration::from_millis(3650))
            .await;
        ensure!(
            window.update(cx, |v, _, _| v.decode_stats.is_none())?,
            "last observation did not expire"
        );
    }
    Ok(())
}
