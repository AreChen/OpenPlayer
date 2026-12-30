//! Short original recordings can fit entirely between two keyframes.
//! A metadata-only probe will accept such a file even with zero decodable frames.
use super::*;
use crate::player::isolation::playback;
use std::process::Command;

fn generate(path: &Path, subtitles: bool) -> Result<()> {
    let mut cmd = Command::new("/usr/bin/ffmpeg");
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=30",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=44100:cl=stereo",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=stereo",
    ]);
    if subtitles {
        let cue = path.with_extension("srt");
        let gap = path.with_extension("gap.srt");
        fs::write(&cue, "1\n00:00:01,100 --> 00:00:01,300\nSelected\n\n")?;
        fs::write(&gap, "1\n00:00:04,000 --> 00:00:05,000\nLater\n\n")?;
        cmd.arg("-i").arg(&cue).arg("-i").arg(&gap);
        // A small text attachment exercises the same MKV metadata as fonts.
        cmd.arg("-attach").arg(&cue).args([
            "-metadata:s:t:0",
            "mimetype=text/plain",
            "-metadata:s:t:0",
            "filename=notes.txt",
        ]);
    }
    cmd.args(["-map", "0:v", "-map", "1:a", "-map", "2:a"]);
    if subtitles {
        cmd.args([
            "-map",
            "3:s",
            "-map",
            "3:s",
            "-map",
            "4:s",
            "-c:s",
            "copy",
            "-metadata:s:s:0",
            "language=fra",
            "-metadata:s:s:1",
            "language=eng",
            "-metadata:s:s:2",
            "language=jpn",
        ]);
    }
    let generated = cmd
        .args([
            "-t",
            "12",
            "-c:a",
            "aac",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "300",
            "-sc_threshold",
            "0",
        ])
        .arg(path)
        .status()?;
    ensure!(generated.success(), "Generate long-GOP fixture");
    Ok(())
}

#[test]
#[ignore = "needs bubblewrap, system ffmpeg with libx264 and fd support, and ffprobe"]
fn sandboxed_recording_recovers_a_keyframe_from_the_original_grant() -> Result<()> {
    ensure!(std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("long-gop.mp4");
    generate(&path, false)?;
    let mpv = playback::headless()?;
    mpv.set_property("pause", true)?;
    mpv.set_property("aid", 2i64)?;
    mpv.set_property("demuxer-seekable-cache", "no")?;
    let source = file_path(&path)?;
    mpv.command("loadfile", &[source])?;
    wait_for(&mpv, || playback_time(&mpv).is_ok())?;
    // A new path occupant should never be sent to the remuxer.
    fs::remove_file(&path)?;
    fs::write(&path, "replacement")?;
    ensure!(mpv.recording_input("unrelated").is_none());
    let mut pending = Vec::new();
    for (i, format) in RecordingFormat::ALL.into_iter().enumerate() {
        let pos = 1. + i as f64 * 2.;
        mpv.command("seek", &[&pos.to_string(), "absolute+exact"])?;
        wait_for(&mpv, || {
            playback_time(&mpv).is_ok_and(|t| (t - pos).abs() < 0.1)
        })?;
        let mut rec = Recording::start(&mpv, source, dir.path(), format)?;
        ensure!(rec.recovery.is_some(), "Expected a missing cached keyframe");
        mpv.set_property("pause", false)?;
        wait_for(&mpv, || playback_time(&mpv).is_ok_and(|t| t >= pos + 0.4))?;
        mpv.set_property("pause", true)?;
        rec.stop(&mpv)?;
        pending.push((format, rec));
    }
    // Loading new media drops the old broker entry. Pending writers must
    // retain independent input positions on the unlinked original.
    let next = dir.path().join("next.wav");
    let status = Command::new("/usr/bin/ffmpeg")
        .args([
            "-nostdin", "-v", "error", "-f", "lavfi", "-i", "anullsrc", "-t", "1",
        ])
        .arg(&next)
        .status()?;
    ensure!(status.success());
    mpv.command("loadfile", &[file_path(&next)?])?;
    ensure!(mpv.recording_input(source).is_none());
    let saved = std::thread::scope(|scope| {
        let jobs = pending
            .into_iter()
            .map(|(format, rec)| (format, scope.spawn(move || rec.finish())))
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|(format, job)| (format, job.join().unwrap()))
            .collect::<Vec<_>>()
    });
    for (format, result) in saved {
        let file = result?;
        let info = probe_local(&file)?;
        assert_eq!(info.audio.and_then(|a| a.sample_rate_hz), Some(48000));
        assert_eq!(info.video.and_then(|v| v.width), Some(640));
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=flags",
                "-of",
                "csv=p=0",
            ])
            .arg(&file)
            .output()?;
        ensure!(
            probe.status.success() && probe.stdout.starts_with(b"K"),
            "Missing initial keyframe in {format:?}"
        );
        let status = Command::new("/usr/bin/ffmpeg")
            .args(["-nostdin", "-v", "error", "-xerror", "-i"])
            .arg(&file)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "2",
                "-abort_on",
                "empty_output",
                "-f",
                "null",
                "-",
            ])
            .status()?;
        ensure!(status.success(), "Cannot decode {format:?}");
    }
    assert_eq!(fs::read(&path)?, b"replacement");
    Ok(())
}

#[test]
#[ignore = "needs bubblewrap, system ffmpeg with libx264 and fd support, and ffprobe"]
fn sandboxed_recording_keeps_selected_subtitles_and_attachments() -> Result<()> {
    ensure!(std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("tracks.mkv");
    generate(&path, true)?;
    let mpv = playback::headless()?;
    mpv.set_property("pause", true)?;
    mpv.set_property("aid", 2i64)?;
    mpv.set_property("sid", 2i64)?;
    mpv.set_property("secondary-sid", 3i64)?;
    mpv.set_property("demuxer-seekable-cache", "no")?;
    let source = file_path(&path)?;
    mpv.command("loadfile", &[source])?;
    wait_for(&mpv, || playback_time(&mpv).is_ok())?;
    mpv.command("seek", &["1", "absolute+exact"])?;
    wait_for(&mpv, || {
        playback_time(&mpv).is_ok_and(|t| (t - 1.).abs() < 0.1)
    })?;
    let mut rec = Recording::start(&mpv, source, dir.path(), RecordingFormat::Mkv)?;
    ensure!(rec.recovery.is_some());
    mpv.set_property("pause", false)?;
    wait_for(&mpv, || playback_time(&mpv).is_ok_and(|t| t >= 1.4))?;
    mpv.set_property("pause", true)?;
    rec.stop(&mpv)?;
    let (file, media) = rec
        .recover_local(&AtomicBool::new(false))
        .context("Recover MKV")?;
    assert_eq!(media.audio.and_then(|a| a.sample_rate_hz), Some(48000));
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type:stream_tags=language,filename,mimetype",
            "-of",
            "compact",
        ])
        .arg(&file)
        .output()?;
    ensure!(probe.status.success());
    let streams = String::from_utf8(probe.stdout)?;
    assert_eq!(
        streams.matches("codec_type=subtitle").count(),
        2,
        "{streams}"
    );
    for tag in [
        "language=eng",
        "language=jpn",
        "filename=notes.txt",
        "mimetype=text/plain",
    ] {
        assert!(streams.contains(tag), "{streams}");
    }
    assert!(!streams.contains("language=fra"));
    Ok(())
}

#[test]
#[ignore = "needs bubblewrap and system ffmpeg with libx264"]
fn sandboxed_recording_retains_bounded_dump_when_remux_unavailable() -> Result<()> {
    ensure!(std::env::var("OPENPLAYER_TEST_BWRAP").as_deref() == Ok("1"));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cache.mp4");
    generate(&path, false)?;
    let mpv = playback::headless()?;
    mpv.set_property("pause", true)?;
    mpv.set_property("demuxer-seekable-cache", "no")?;
    let source = file_path(&path)?;
    mpv.command("loadfile", &[source])?;
    wait_for(&mpv, || playback_time(&mpv).is_ok())?;
    // Pin recovery before warming the cache. This reproduces a demuxer that
    // only gains a bounded range after the recording request.
    let clip = linux_remux::Clip::prepare(&mpv, source, 1.).context("Pin original")?;
    mpv.set_property("demuxer-seekable-cache", "yes")?;
    mpv.set_property("demuxer-max-back-bytes", "32MiB")?;
    // The seekable range isn't reported until the next keyframe or EOF.
    mpv.set_property("demuxer-readahead-secs", 15.)?;
    mpv.command("seek", &["1", "absolute+exact"])?;
    wait_for(&mpv, || {
        playback_time(&mpv).is_ok_and(|t| (t - 1.).abs() < 0.1)
            && contains_capture_range(&mpv, 1., 1.5).unwrap_or(false)
    })?;
    let mut rec = Recording::start(&mpv, source, dir.path(), RecordingFormat::Mkv)?;
    rec.recovery = Some(clip);
    mpv.set_property("pause", false)?;
    wait_for(&mpv, || playback_time(&mpv).is_ok_and(|t| t >= 1.5))?;
    mpv.set_property("pause", true)?;
    rec.stop(&mpv)?;
    let RecordingState::Stopped {
        bounded: Some(file),
        ..
    } = &mut rec.state
    else {
        anyhow::bail!("Missing bounded fallback");
    };
    file.collect_playback()?;
    let expected = fs::read(&**file)?;
    // Fail before launching FFmpeg, as on systems without a suitable binary.
    let saved = rec.finish_with_details(&AtomicBool::new(true))?;
    assert!(fs::read(saved.path)? == expected);
    assert_eq!(fs::read_dir(dir.path())?.count(), 2);
    Ok(())
}
