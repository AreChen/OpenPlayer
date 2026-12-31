use anyhow::{Context, Result, bail, ensure};
use libmpv2::events::Event;
use openplayer_backend_mpv::Mpv;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    time::Duration,
};

#[cfg(not(windows))]
use std::time::Instant;
#[cfg(windows)]
mod pipe;

pub(super) enum Input {
    File(String),
    #[cfg(any(windows, target_os = "macos"))]
    Granted(String),
    Relay(super::views::library::AudioRelay),
}

/// One extraction worker per speech session. At most one request is in flight.
/// Replacing the decoder on seek also drops the old reply channel, so an
/// in-progress read cannot be mistaken for the first window after the seek.
pub(super) struct Decoder {
    requests: SyncSender<(u64, u64)>,
    replies: Receiver<Result<String>>,
    pending: Option<(u64, u64)>,
    cancelled: Arc<AtomicBool>,
}

impl Decoder {
    pub(super) fn new(input: Input, aid: i64) -> Result<Self> {
        let (requests, work) = mpsc::sync_channel(1);
        let (results, replies) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        std::thread::Builder::new()
            .name("subtitle-audio".into())
            .spawn(move || {
                let mut reader = Reader::default();
                loop {
                    let (start, end) = match work.recv_timeout(Duration::from_secs(20)) {
                        Ok(range) => range,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            // Release the demuxer and any relay connection on a long pause.
                            reader = Reader::default();
                            let Ok(range) = work.recv() else { break };
                            range
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    let reply = reader.read(&input, start, end, aid, &stop);
                    if results.send(reply).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests,
            replies,
            pending: None,
            cancelled,
        })
    }

    pub(super) fn poll(&mut self, start: u64, end: u64) -> Result<Option<String>> {
        if let Some(range) = self.pending {
            ensure!(
                range == (start, end),
                "Audio window changed during extraction"
            );
        } else {
            self.requests
                .try_send((start, end))
                .context("Submit audio window")?;
            self.pending = Some((start, end));
        }
        match self.replies.try_recv() {
            Ok(result) => {
                self.pending = None;
                result.map(Some)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!("Audio worker exited"),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Reader {
    #[cfg(windows)]
    stream: Option<pipe::Stream>,
    #[cfg(any(windows, target_os = "macos"))]
    local: Option<crate::player::isolation::export::Audio>,
}

impl Reader {
    fn read(
        &mut self,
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
        // The service JSON protocol in existing plugins requires hex. Keep PCM
        // binary until this boundary and never pass the source or relay URL.
        #[cfg(any(windows, target_os = "macos"))]
        if let Input::File(path) = input {
            return crate::player::isolation::export::Audio::read(
                &mut self.local,
                Path::new(path),
                start_ms,
                end_ms,
                aid,
                cancelled,
            );
        }
        #[cfg(windows)]
        {
            if self
                .stream
                .as_ref()
                .is_none_or(|stream| stream.cursor != start_ms)
            {
                self.stream = None;
                self.stream = Some(pipe::Stream::open(input, start_ms, aid)?);
            }
            let stream = self.stream.as_mut().unwrap();
            Ok(hex::encode(stream.read_until(end_ms, cancelled)?))
        }
        #[cfg(not(windows))]
        {
            decode_range(input, start_ms, end_ms, aid, cancelled).map(hex::encode)
        }
    }
}

#[cfg(test)]
pub(super) fn audio(
    input: &Input,
    start_ms: u64,
    end_ms: u64,
    aid: i64,
    cancelled: &AtomicBool,
) -> Result<String> {
    Reader::default().read(input, start_ms, end_ms, aid, cancelled)
}

fn open_mpv(
    input: &Input,
    start_ms: u64,
    end_ms: Option<u64>,
    aid: i64,
    output: &str,
) -> Result<Mpv> {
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
        #[cfg(any(windows, target_os = "macos"))]
        Input::Granted(url) => (url.as_str(), "protocol_whitelist=file"),
    };

    let mpv = Mpv::with_initializer(|init| {
        openplayer_backend_mpv::disable_builtin_scripts(&init)?;
        for (key, value) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("terminal", "no"),
            ("autoload-files", "no"),
            ("access-references", "no"),
            ("stream-lavf-o", protocols),
            ("demuxer-lavf-o", protocols),
            ("audio-display", "no"),
            ("vid", "no"),
            ("sid", "no"),
            ("stop-playback-on-init-failure", "yes"),
            ("o", output),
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
        #[cfg(target_os = "macos")]
        if matches!(input, Input::Relay(_)) {
            // After a precise seek into short relay audio, libmpv 0.41 can
            // leave both the demux thread and encoder waiting for packets.
            // Let this bounded extraction pull packets on demand instead.
            init.set_option("demuxer-thread", "no")?;
        }
        if matches!(input, Input::Relay(_)) || end_ms.is_none() {
            // Short look-ahead windows must not fill a second video cache.
            init.set_option("cache", "no")?;
            #[cfg(windows)]
            init.set_option("demuxer-readahead-secs", "0")?;
            #[cfg(not(windows))]
            {
                // Bounded relay seeks need a small packet queue, but must not
                // wait for playback buffering before feeding the PCM encoder.
                init.set_option("demuxer-readahead-secs", "0.25")?;
                init.set_option("cache-pause", "no")?;
            }
            init.set_option("network-timeout", "8")?;
            init.set_option("hr-seek", "yes")?;
        }
        init.set_option("aid", aid.to_string().as_str())?;
        init.set_option("start", format!("{:.3}", start_ms as f64 / 1000.).as_str())?;

        if let Some(end_ms) = end_ms {
            init.set_option("end", format!("{:.3}", end_ms as f64 / 1000.).as_str())?;
        }
        Ok(())
    })?;
    #[cfg(any(windows, target_os = "macos"))]
    if matches!(input, Input::Granted(_)) {
        crate::player::isolation::input::register(&mpv)?;
    }
    mpv.command("loadfile", &[source])?;
    Ok(mpv)
}

#[cfg(windows)]
pub(in crate::player) fn serve_audio(
    io: &mut openplayer_isolation::Pipe,
    url: String,
    start: u64,
    aid: i64,
) -> Result<()> {
    use std::io::Write;
    let mut stream = pipe::Stream::open(&Input::Granted(url), start, aid)?;
    io.send(&())?;
    let stopped = AtomicBool::new(false);
    while let Ok(end) = io.recv::<u64>() {
        ensure!(
            (1..=15000).contains(&end.saturating_sub(stream.cursor)),
            "invalid PCM window"
        );
        let data = stream.read_until(end, &stopped)?;
        io.send(&data.len())?;
        io.output.write_all(data)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(in crate::player) fn serve_audio(
    io: &mut openplayer_isolation::Pipe,
    url: String,
    mut start: u64,
    aid: i64,
) -> Result<()> {
    use std::io::Write;
    let input = Input::Granted(url);
    io.send(&())?;
    while let Ok(end) = io.recv::<u64>() {
        ensure!(
            (1..=15000).contains(&end.saturating_sub(start)),
            "invalid PCM window"
        );
        let pcm = decode_range(&input, start, end, aid, &AtomicBool::new(false))?;
        io.send(&pcm.len())?;
        io.output.write_all(&pcm)?;
        start = end;
    }
    Ok(())
}
// On Unix each bounded decode owns a private temporary directory. Drop it on
// success, cancellation or error before passing only PCM to the service.
#[cfg(not(windows))]
fn decode_range(
    input: &Input,
    start_ms: u64,
    end_ms: u64,
    aid: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    let dir = matches!(input, Input::Relay(_))
        .then(tempfile::tempdir)
        .transpose()?;
    #[cfg(not(target_os = "macos"))]
    let dir = Some(tempfile::tempdir()?);
    let file = match &dir {
        Some(dir) => dir.path().join("audio.pcm"),
        None => std::path::PathBuf::from(
            std::env::var_os("OPENPLAYER_WORKSPACE").context("missing worker workspace")?,
        )
        .join("audio.pcm"),
    };
    let mpv = open_mpv(
        input,
        start_ms,
        Some(end_ms),
        aid,
        file.to_str().unwrap_or_default(),
    )?;

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        ensure!(
            !cancelled.load(Ordering::Relaxed),
            "Cancelled audio decoding"
        );
        ensure!(Instant::now() < deadline, "Audio decoding timed out");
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
    Ok(pcm)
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

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use std::time::Instant;

    fn fixture(dir: &Path) -> Input {
        let path = dir.join("windows.wav");
        let n = 32_000u32 * 20;
        let mut wav = vec![];
        wav.extend(b"RIFF");
        wav.extend((n + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
        wav.extend(n.to_le_bytes());
        for sec in 0..20 {
            wav.resize(wav.len() + 32_000, sec + 1);
        }
        std::fs::write(&path, wav).unwrap();
        Input::File(path.display().to_string())
    }

    #[test]
    fn streamed_windows_keep_samples_across_boundaries_and_seeks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = fixture(dir.path());
        let cancel = AtomicBool::new(false);
        let mut reader = Reader::default();
        // Distinct values per second make overlaps, skipped samples, stale
        // replies and missing final packets immediately observable.
        for (start, end) in [(0, 6), (6, 16), (16, 20), (2, 8)] {
            let data = reader.read(&input, start * 1000, end * 1000, 1, &cancel)?;
            let pcm = hex::decode(data)?;
            assert_eq!(pcm.len(), (end - start) as usize * 32_000);
            for (sec, block) in (start..end).zip(pcm.as_chunks::<32_000>().0) {
                assert!(block.iter().all(|byte| *byte == sec as u8 + 1));
            }
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(reader.read(&input, 8000, 9000, 1, &cancel).is_err());
        Ok(())
    }

    #[test]
    fn stopping_with_backpressure_releases_the_extraction_worker() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut decoder = Decoder::new(fixture(dir.path()), 1)?;
        let worker = Arc::downgrade(&decoder.cancelled);
        let deadline = Instant::now() + Duration::from_secs(10);
        while decoder.poll(0, 1000)?.is_none() {
            ensure!(Instant::now() < deadline, "Audio did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        // More audio is available than the pipe can hold. No subsequent
        // receive should be required to release mpv and its file handle.
        std::thread::sleep(Duration::from_millis(50));
        drop(decoder);
        while worker.strong_count() != 0 {
            ensure!(Instant::now() < deadline, "Decoder did not stop");
            std::thread::sleep(Duration::from_millis(5));
        }
        dir.close()?;
        Ok(())
    }
}
