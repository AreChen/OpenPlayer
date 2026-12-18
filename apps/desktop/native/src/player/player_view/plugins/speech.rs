use anyhow::{Context, Result, bail, ensure};
use libmpv2::{Mpv, events::Event};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) enum Input {
    File(String),
    Relay(super::views::library::AudioRelay),
}

pub(super) fn audio(
    input: &Input,
    start_ms: u64,
    end_ms: u64,
    aid: i64,
    cancelled: &AtomicBool,
) -> Result<String> {
    ensure!(
        start_ms < end_ms && end_ms - start_ms <= 15000 && aid > 0,
        "Invalid audio range or track"
    );
    ensure!(
        !cancelled.load(Ordering::Relaxed),
        "Cancelled audio decoding"
    );
    let (source, protocols) = match input {
        Input::File(path) => {
            ensure!(
                Path::new(path).is_absolute() && Path::new(path).is_file(),
                "Local media required"
            );
            (path.as_str(), "protocol_whitelist=file")
        }
        // The relay handles authentication and rewrites HLS references.
        // Never forward its URL, HTTP headers or credentials to the worker.
        Input::Relay(relay) => (relay.url(), "protocol_whitelist=[http,tcp,crypto]"),
    };
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("audio.pcm");
    let mpv = Mpv::with_initializer(|init| {
        for (key, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("terminal", "no"),
            ("ytdl", "no"),
            ("autoload-files", "no"),
            ("access-references", "no"),
            ("stream-lavf-o", protocols),
            ("demuxer-lavf-o", protocols),
            ("audio-display", "no"),
            ("vid", "no"),
            ("sid", "no"),
            ("stop-playback-on-init-failure", "yes"),
            ("o", file.to_str().unwrap_or_default()),
            ("of", "s16le"),
            ("oac", "pcm_s16le"),
            (
                "af",
                "lavfi=[aformat=sample_rates=16000:channel_layouts=mono:sample_fmts=s16]",
            ),
            ("audio-channels", "mono"),
            ("audio-samplerate", "16000"),
        ] {
            init.set_option(key, value)?;
        }
        if matches!(input, Input::Relay(_)) {
            // Short look-ahead windows must not fill a second video cache.
            init.set_option("cache", "no")?;
            init.set_option("demuxer-readahead-secs", "0")?;
            init.set_option("network-timeout", "8")?;
            init.set_option("hr-seek", "yes")?;
        }
        init.set_option("aid", aid.to_string().as_str())?;
        init.set_option("start", format!("{:.3}", start_ms as f64 / 1000.).as_str())?;
        init.set_option("end", format!("{:.3}", end_ms as f64 / 1000.).as_str())?;
        Ok(())
    })?;
    mpv.command("loadfile", &[source])?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        ensure!(
            !cancelled.load(Ordering::Relaxed) && Instant::now() < deadline,
            "Cancelled audio decoding"
        );
        match mpv.wait_event(0.025) {
            Some(Ok(Event::EndFile(reason)))
                if reason == libmpv2_sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF =>
            {
                break;
            }
            Some(Ok(Event::EndFile(_) | Event::Shutdown)) => bail!("Audio track unavailable"),
            Some(Err(e)) => return Err(e.into()),
            _ => {}
        }
    }
    drop(mpv);
    // 16 kHz mono s16le. mpv can emit a final packet beyond the requested
    // boundary. Do not submit overlapping audio for adjacent windows.
    let bytes = (end_ms - start_ms) * 32;
    ensure!(
        file.metadata()?.len() <= bytes + 16_000,
        "Audio seek failed"
    );
    let mut pcm = std::fs::read(file).context("Read decoded audio")?;
    pcm.truncate(bytes as usize);
    Ok(hex::encode(pcm))
}

#[cfg(test)]
#[test]
fn pcm_audio_range() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tone.wav");
    let n = 48000u32 * 2 * 2 * 3;
    let mut wav = vec![];
    wav.extend(b"RIFF");
    wav.extend((n + 36).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data");
    wav.extend(n.to_le_bytes());
    wav.resize(n as usize + 44, 5);
    std::fs::write(&path, wav).unwrap();
    let pcm = audio(
        &Input::File(path.to_str().unwrap().to_owned()),
        1000,
        2000,
        1,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(
        (61000..66000).contains(&pcm.len()),
        "{} hex bytes",
        pcm.len()
    );
}
