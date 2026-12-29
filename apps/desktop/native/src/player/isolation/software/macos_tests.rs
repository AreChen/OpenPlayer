use super::*;
use crate::player::isolation::playback;
use std::time::Instant;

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
    wait(64, 48, true)?;
    mpv.command("seek", &["2.5", "absolute+exact"])?;
    wait(64, 48, false)?;
    assert!(mpv.get_property::<bool>("pause")?);
    assert!(renderer.draw(64, 48)?.is_none());

    mpv.worker().unwrap().process.terminate();
    assert!(!mpv.alive());
    assert!(renderer.draw(64, 48).is_err());
    Ok(())
}
