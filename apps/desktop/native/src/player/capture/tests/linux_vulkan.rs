//! Exercise the same screenshot and original-stream recording commands as
//! API 2 capture tools. Generate the only input locally, with a silent track.
use super::*;
use crate::player::{isolation::playback, video::SoftwareRenderer};
use openplayer_isolation::{AccessMode, access_mode};

#[test]
#[ignore = "requires Vulkan libmpv, hardware H.264, bubblewrap and ffmpeg with libx264"]
fn sandboxed_vulkan_subtitles_and_capture() -> Result<()> {
    ensure!(std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"));
    assert_eq!(access_mode(), AccessMode::Sandbox);
    let outputs = tempfile::tempdir()?;
    let source = outputs.path().join("test.mp4");
    let sub = outputs.path().join("test.srt");
    fs::write(&sub, "1\n00:00:00,000 --> 00:00:10,000\nOpenPlayer GPU\n\n")?;
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:size=1280x720:rate=30",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-g",
            "30",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
        ])
        .arg(&source)
        .status()?;
    ensure!(status.success(), "generate capture fixture");

    let mpv = playback::start()?;
    let (mut render, _updates) = SoftwareRenderer::new(mpv.clone(), None)?;
    ensure!(
        render.uses_vulkan(),
        "offscreen Vulkan renderer unavailable"
    );
    // No window is present here. This tests the actual worker's Vulkan
    // renderer with its memory destination and the independent control pipe.
    let _ = render.draw(641, 361)?;
    mpv.set_property("hwdec", openplayer_backend_mpv::AUTO_HWDEC)?;
    mpv.set_property("mute", true)?;
    mpv.set_property("pause", true)?;
    let source = file_path(&source)?;
    mpv.command("loadfile", &[source])?;
    wait_for(&mpv, || playback_time(&mpv).is_ok())?;
    mpv.command("sub-add", &[file_path(&sub)?, "select"])?;
    mpv.command("seek", &["2", "absolute+exact"])?;
    wait_for(&mpv, || {
        mpv.get_property::<String>("sub-text")
            .is_ok_and(|s| s.contains("OpenPlayer GPU"))
            && playback_time(&mpv).is_ok_and(|pos| pos >= 1.95)
    })?;
    let hwdec = mpv.get_property::<String>("hwdec-current")?;
    if std::env::var("OPENPLAYER_LINUX_VIDEO").as_deref() == Ok("vulkan-video") {
        assert_eq!(hwdec, "vulkan");
    } else {
        ensure!(
            !matches!(hwdec.as_str(), "no" | ""),
            "expected hardware decoding"
        );
    }
    eprintln!("Vulkan capture decoder: {hwdec}");

    let capture = |subtitles| -> Result<image::RgbImage> {
        let file = Screenshot { subtitles }.save(&mpv, source, outputs.path(), ImageFormat::Png)?;
        let image = image::open(file)?.into_rgb8();
        assert_eq!(image.dimensions(), (1280, 720));
        Ok(image)
    };
    let plain = capture(false)?;
    let captioned = capture(true)?;
    assert!(plain.get_pixel(320, 360)[2] > 210);
    assert!(
        plain
            .pixels()
            .zip(captioned.pixels())
            .filter(|(a, b)| a[0].abs_diff(b[0]) > 60)
            .count()
            > 128,
        "caption missing"
    );

    let mut recording = Recording::start(&mpv, source, outputs.path(), RecordingFormat::Mkv)?;
    mpv.set_property("pause", false)?;
    wait_for(&mpv, || playback_time(&mpv).is_ok_and(|pos| pos >= 4.2))?;
    recording.stop(&mpv)?;
    let result = probe_local(&recording.finish()?)?;
    let video = result.video.context("recorded video")?;
    assert_eq!((video.width, video.height), (Some(1280), Some(720)));
    assert_eq!(result.audio.and_then(|a| a.sample_rate_hz), Some(48000));
    assert!(
        result
            .duration_seconds
            .is_some_and(|t| (1.5..4.).contains(&t))
    );
    Ok(())
}
