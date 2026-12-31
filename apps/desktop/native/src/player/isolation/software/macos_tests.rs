use super::*;
use crate::player::isolation::playback;
use std::time::Instant;

#[test]
fn macos_scaler_follows_the_local_track_and_output_size() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("uhd.y4m");
    // One neutral, silent frame is enough for mpv to report the track size
    // and cadence. Reuse the worker so a stale scaler would affect the next file.
    let slow = dir.path().join("slow.y4m");
    for (file, rate) in [(&path, 60000), (&slow, 30000)] {
        let mut media =
            format!("YUV4MPEG2 W3840 H2160 F{rate}:1001 Ip A1:1 C420jpeg\nFRAME\n").into_bytes();
        media.resize(media.len() + 3840 * 2160 * 3 / 2, 128);
        std::fs::write(file, media)?;
    }

    let mpv = playback::start()?;
    let (mut renderer, _updates) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("pause", true)?;
    let load = |path: &std::path::Path| -> Result<()> {
        mpv.command("loadfile", &[path.to_str().unwrap()])?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = mpv.wait_event(0.)
                && matches!(event?, libmpv2::events::Event::PlaybackRestart)
            {
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "no playback restart");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let check = |expected| -> Result<()> {
        assert_eq!(mpv.get_property::<String>("sws-scaler")?, expected);
        assert!(!mpv.get_property::<bool>("sws-fast")?);
        Ok(())
    };
    renderer.draw(1280, 720)?;
    load(&path)?;
    check("bicublin")?;
    renderer.draw(3840, 2160)?;
    check("lanczos")?;
    renderer.draw(1673, 961)?;
    check("bicublin")?;
    renderer.draw(3840, 1440)?;
    check("lanczos")?;
    renderer.draw(1280, 720)?;
    check("bicublin")?;
    load(&slow)?;
    check("lanczos")?;
    Ok(())
}

#[test]
fn macos_paused_frame_survives_blocked_controls_resize_and_seek() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("steps.y4m");
    let mut media = b"YUV4MPEG2 W64 H48 F10:1 Ip A1:1 C420jpeg\n".to_vec();
    for i in 0..40 {
        media.extend(b"FRAME\n");
        media.extend([if i < 20 { 200 } else { 64 }; 64 * 48]);
        media.extend([128; 64 * 48 / 2]);
    }
    std::fs::write(&path, media)?;
    let mpv = playback::start()?;
    let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("pause", true)?;
    renderer.draw(64, 48)?;
    mpv.command("loadfile", &[path.to_str().unwrap()])?;

    // Do not service render IPC until the decoder has presented its paused
    // frame. A renderer sharing the property request loop times out here.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(event) = mpv.wait_event(0.)
            && matches!(event?, libmpv2::events::Event::PlaybackRestart)
        {
            break;
        }
        ensure!(Instant::now() < deadline, "no first frame");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut wait = |w, h, bright| -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut redraw = true;
        loop {
            if (redraw || updates.try_recv().is_ok())
                && let Some(frame) = renderer.draw(w, h)?
            {
                assert_eq!(frame.len(), (w * h * 4) as usize);
                let center = ((h / 2 * w + w / 2) * 4) as usize;
                if (frame[center] > 150) == bright && frame[center] > 30 {
                    assert_eq!(frame[center + 3], 255);
                    return Ok(());
                }
            }
            redraw = false;
            ensure!(Instant::now() < deadline, "no matching frame {w}x{h}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(64, 48, true)?;
    assert_eq!(mpv.get_property::<i64>("frame-drop-count")?, 0);
    wait(325, 244, true)?;
    // Cross the shared target boundary while paused, then return to it.
    wait(1921, 1081, true)?;
    wait(64, 48, true)?;
    mpv.command("seek", &["2.5", "absolute+exact"])?;
    wait(64, 48, false)?;
    assert!(mpv.get_property::<bool>("pause")?);
    assert!(renderer.draw(64, 48)?.is_none());

    let saved = crate::player::capture::Screenshot { subtitles: false }.save(
        &mpv,
        path.to_str().unwrap(),
        dir.path(),
        openplayer_plugin_sdk::ImageFormat::Png,
    )?;
    assert_eq!(image::image_dimensions(saved)?, (64, 48));

    mpv.worker().unwrap().process.terminate();
    assert!(!mpv.alive());
    assert!(renderer.draw(64, 48).is_err());
    Ok(())
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "requires Apple Silicon GPU and a generated silent H.264 clip"]
fn apple_surface_leases() -> Result<()> {
    use apple::Pixels;
    let mpv = playback::start()?;
    let (mut renderer, _updates) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("mute", true)?;
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.command("loadfile", &[&std::env::var("OPENPLAYER_CLIP_SOURCE")?])?;
    let mut next = |w, h| -> Result<Pixels> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = mpv.wait_event(0.) {
                event?;
            }
            if let Some(frame) = renderer.draw_for_window(w, h)? {
                return Ok(frame);
            }
            ensure!(Instant::now() < deadline, "no frame at {w}x{h}");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let mut held = Vec::new();
    for _ in 0..3 {
        let Pixels::Surface(frame) = next(961, 541)? else {
            anyhow::bail!("expected direct surface");
        };
        held.push(frame.0.clone());
    }
    ensure!(matches!(next(961, 541)?, Pixels::Memory(_)));
    held.clear();
    ensure!(matches!(next(961, 541)?, Pixels::Surface(_)));
    mpv.command("seek", &["2", "absolute+exact"])?;
    mpv.set_property("pause", true)?;
    // A size change can have an exact-size local frame while the pool settles.
    for (w, h) in [
        (2560, 1440),
        (3024, 1964),
        (3456, 2234),
        (3840, 2160),
        (2234, 3456),
        (2160, 3840),
        (959, 539),
    ] {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !matches!(next(w, h)?, Pixels::Surface(_)) {
            ensure!(Instant::now() < deadline, "not sampling {w}x{h}");
        }
        eprintln!("paused direct {w}x{h}");
    }
    let Pixels::Memory(bytes) = next(4097, 513)? else {
        anyhow::bail!("over-budget shared slot")
    };
    assert_eq!(bytes.len(), 4097 * 513 * 4);
    assert_eq!(mpv.get_property::<String>("hwdec-current")?, "videotoolbox");
    std::thread::sleep(Duration::from_millis(200));
    ensure!(matches!(next(641, 359)?, Pixels::Surface(_)));
    std::thread::sleep(Duration::from_millis(200));
    renderer.draw_for_window(641, 359)?;
    let SoftwareRenderer::Gpu(_, _, host) = renderer else {
        anyhow::bail!("no GPU")
    };
    assert_eq!(host.pool_state(), ((768, 384), false));
    Ok(())
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "requires Apple Silicon GPU and a generated silent H.264 + AAC clip with matching SRT"]
fn apple_gpu_capture() -> Result<()> {
    capture_with_transport(false)
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "requires Apple Silicon GPU and a generated silent H.264 + AAC clip with matching SRT"]
fn apple_direct_capture() -> Result<()> {
    capture_with_transport(true)
}

#[cfg(target_arch = "aarch64")]
fn capture_with_transport(direct: bool) -> Result<()> {
    use crate::player::capture::{Recording, Screenshot};
    use openplayer_plugin_sdk::{ImageFormat, RecordingFormat};
    let source = std::env::var("OPENPLAYER_CLIP_SOURCE")?;
    let captions = std::path::Path::new(&source).with_extension("srt");
    let dir = tempfile::tempdir()?;
    let mpv = playback::start()?;
    let (mut renderer, mut updates) = SoftwareRenderer::new(mpv.clone())?;
    ensure!(
        matches!(renderer, SoftwareRenderer::Gpu(..)),
        "expected Metal transport"
    );
    mpv.set_property("mute", true)?;
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.set_property("demuxer-seekable-cache", "yes")?;
    mpv.set_property(
        "demuxer-max-back-bytes",
        openplayer_backend_mpv::LOCAL_RECORDING_PREROLL,
    )?;
    renderer.draw(1920, 1080)?;
    mpv.command("loadfile", &[&source])?;
    let mut play = |seconds: u64| -> Result<()> {
        let start = Instant::now();
        let mut count = 0;
        while start.elapsed() < Duration::from_secs(seconds) {
            if let Some(event) = mpv.wait_event(0.) {
                event?;
            }
            if updates.try_recv().is_ok()
                && if direct {
                    matches!(
                        renderer.draw_for_window(1920, 1080)?,
                        Some(apple::Pixels::Surface(_))
                    )
                } else {
                    renderer.draw(1920, 1080)?.is_some()
                }
            {
                count += 1;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        eprintln!(
            "frames={count} time={} drops={}",
            mpv.get_property::<f64>("time-pos")?,
            mpv.get_property::<i64>("frame-drop-count")?
        );
        ensure!(count > 8, "no playback");
        Ok(())
    };
    play(2)?;
    let decoder = mpv.get_property::<String>("hwdec-current")?;
    eprintln!("decoder={decoder}");
    assert_eq!(decoder, "videotoolbox");
    mpv.command("sub-add", &[captions.to_str().unwrap(), "select"])?;
    play(1)?;
    mpv.set_property("pause", true)?;
    let save =
        |subtitles| Screenshot { subtitles }.save(&mpv, &source, dir.path(), ImageFormat::Png);
    let with = save(true)?;
    let without = save(false)?;
    let size = image::image_dimensions(&with)?;
    assert_eq!(size, image::image_dimensions(&without)?);
    assert!(std::fs::read(with)? != std::fs::read(without)?);
    eprintln!("screenshots={size:?}");
    mpv.set_property("pause", false)?;
    let mut recording = Recording::start(&mpv, &source, dir.path(), RecordingFormat::Mkv)?;
    play(5)?;
    recording.stop(&mpv)?;
    let file = recording.finish()?;
    ensure!(file.metadata()?.len() > 0, "empty clip");
    eprintln!("recorded bytes={}", file.metadata()?.len());
    mpv.set_property("pause", true)?;
    let SoftwareRenderer::Gpu(_, _, host) = &mut renderer else {
        unreachable!()
    };
    eprintln!("completed Metal frames={}", host.shared_frames);
    if direct {
        ensure!(host.shared_frames == 0, "unexpected Metal copies");
    } else {
        ensure!(host.shared_frames > 100, "unexpected readback fallback");
    }
    // A failed blit must retire the pool and redraw even without a new tick.
    host.fail_next = true;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(frame) = renderer.draw(1280, 720)? {
            assert_eq!(frame.len(), 1280 * 720 * 4);
            ensure!(
                frame.as_chunks::<4>().0.iter().any(|p| p[1] > 80),
                "black fallback frame"
            );
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "no paused frame after failed blit"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[cfg(target_arch = "aarch64")]
#[test]
#[ignore = "offscreen transport probe; requires generated silent 4K60 H.264 clip"]
fn retina_transport_probe() -> Result<()> {
    let mpv = playback::start()?;
    let (mut renderer, mut events) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("mute", true)?;
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.command("loadfile", &[&std::env::var("OPENPLAYER_CLIP_SOURCE")?])?;
    for (w, h) in [
        (1280, 720),
        (2560, 1440),
        (3024, 1964),
        (3456, 2234),
        (3840, 2160),
        (2160, 3840),
        (1280, 720),
    ] {
        let start = Instant::now();
        let mut frames = Vec::new();
        let mut direct = 0;
        let mut hold = None;
        renderer.draw_for_window(w, h)?;
        while start.elapsed() < Duration::from_secs(4) {
            if let Some(event) = mpv.wait_event(0.) {
                event?;
            }
            if events.try_recv().is_ok()
                && let Some(frame) = renderer.draw_for_window(w, h)?
            {
                if start.elapsed() >= Duration::from_secs(1) {
                    frames.push(start.elapsed());
                    direct += usize::from(matches!(frame, apple::Pixels::Surface(_)));
                }
                hold = Some(frame);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(hold);
        ensure!(frames.len() > 2, "no frames at {w}x{h}");
        let mut d = frames.windows(2).map(|t| t[1] - t[0]).collect::<Vec<_>>();
        d.sort_unstable();
        let fps = d.len() as f64 / (*frames.last().unwrap() - frames[0]).as_secs_f64();
        eprintln!(
            "probe {w}x{h}: direct={direct} memory={} fps={fps:.2} p95={:?} hwdec={} total_drops={}",
            frames.len() - direct,
            d[d.len() * 95 / 100],
            mpv.get_property::<String>("hwdec-current")?,
            mpv.get_property::<i64>("frame-drop-count")?
        );
    }
    Ok(())
}
