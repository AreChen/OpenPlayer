//! mpv operations on the desktop-owned playback handle. No window or storage state.
mod decode;
pub use decode::{AUTO_HWDEC, DecodePath};
use libmpv2::events::Event;
mod overlay;
pub use overlay::measure_overlay;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod isolated;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use isolated::{Mpv, ReadValue as GetData};
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub use libmpv2::{GetData, Mpv};

/// Only for direct FFI calls on locally constructed contexts.
pub fn local(mpv: &Mpv) -> &libmpv2::Mpv {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    return mpv.local().expect("local mpv context required for FFI");
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    mpv
}
use libmpv2_sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF;
use openplayer_media::{ClockSample, Media, SeekMode, Track};

pub const LOCAL_RECORDING_PREROLL: &str = "4MiB";

/// Builds without Lua omit these two built-ins entirely. Continue to
/// require every other isolation option and propagate other failures.
pub fn disable_builtin_scripts(init: &libmpv2::MpvInitializer) -> libmpv2::Result<()> {
    for option in ["osc", "ytdl"] {
        match init.set_option(option, "no") {
            Ok(()) | Err(libmpv2::Error::Raw(libmpv2::mpv_error::OptionNotFound)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

// FFmpeg 8 added missing frame markers to VC-1 packets before NVDEC submission
// (FFmpeg/FFmpeg@00c50a29abdd). Older NVDEC can return corrupt frames as success,
// so mpv's usual fallback on decoder errors never runs.
#[cfg(any(target_os = "linux", test))]
fn legacy_nvdec_codecs(version: &str, codecs: &str) -> Option<String> {
    let major = version
        .trim_start_matches('n')
        .split_once('.')?
        .0
        .parse::<u32>()
        .ok()?;
    if major >= 8 || !codecs.split(',').any(|c| c == "vc1") {
        return None;
    }
    Some(
        codecs
            .split(',')
            .filter(|c| *c != "vc1")
            .collect::<Vec<_>>()
            .join(","),
    )
}

#[cfg(target_os = "linux")]
fn guard_legacy_nvdec(mpv: &Mpv) {
    use std::path::Path;
    if (Path::new("/dev/nvidiactl").exists()
        || (Path::new("/dev/dxg").exists()
            && Path::new("/usr/lib/wsl/lib/libnvcuvid.so.1").exists()))
        && let Ok(version) = mpv.get_property::<String>("ffmpeg-version")
        && let Ok(codecs) = mpv.get_property::<String>("hwdec-codecs")
        && let Some(filtered) = legacy_nvdec_codecs(&version, &codecs)
        && let Err(err) = mpv.set_property("hwdec-codecs", filtered.as_str())
    {
        eprintln!("OpenPlayer could not exclude VC-1 from legacy NVDEC: {err:?}");
    }
}

#[test]
fn legacy_nvdec_only_excludes_vc1_on_older_ffmpeg() {
    let codecs = "h264,vc1,hevc,vp9,av1";
    for version in ["6.1.1-3ubuntu5", "7.1.5-0+deb13u1", "n7.1"] {
        assert_eq!(
            legacy_nvdec_codecs(version, codecs).as_deref(),
            Some("h264,hevc,vp9,av1")
        );
    }
    for version in ["8.0", "n8.1.1", "9.1", "git-2026-11-04", ""] {
        assert_eq!(legacy_nvdec_codecs(version, codecs), None);
    }
    assert_eq!(legacy_nvdec_codecs("7.1", "h264,hevc"), None);
}

/// Configure the main player. The caller must attach a render context before loading.
pub fn create_player() -> libmpv2::Result<Mpv> {
    primary(None, false)
}

/// Skip unrelated interop probes when the target is already known.
/// The hwdec policy still selects the decoder independently.
#[cfg(windows)]
pub fn create_d3d11_player() -> libmpv2::Result<Mpv> {
    primary(Some("d3d11va"), false)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub fn create_local_worker(direct: bool) -> libmpv2::Result<Mpv> {
    primary((cfg!(windows) && direct).then_some("d3d11va"), true)
}

fn primary(interop: Option<&str>, confined: bool) -> libmpv2::Result<Mpv> {
    let mpv = Mpv::with_initializer(|init| {
        #[cfg(target_os = "linux")]
        if confined
            && std::env::var_os("PULSE_SERVER").as_deref()
                == Some(std::ffi::OsStr::new("unix:/run/pulse/native"))
        {
            // In a sandbox only the PulseAudio-compatible endpoint is mounted.
            // Skip probing the desktop's private PipeWire configuration first.
            let _ = init.set_option("ao", "pulse,");
            // PipeWire already supplies a presentation clock. Reconstructing
            // it from PulseAudio byte counters causes periodic video stalls.
            // Keep mpv's workaround for native and unidentified Pulse servers.
            if std::env::var("OPENPLAYER_PIPEWIRE_PULSE").as_deref() == Ok("1") {
                let _ = init.set_option("pulse-latency-hacks", false);
            }
        }
        if confined {
            // Keep the local recording preroll bounded. Unused forward cache
            // would otherwise become additional history during normal playback.
            // Preserve mpv's forward read-ahead and the recording cache override.
            let _ = init.set_option("demuxer-donate-buffer", "no");
            for option in [
                "config",
                "load-scripts",
                "autoload-files",
                "sub-auto",
                "audio-file-auto",
                "access-references",
                "terminal",
            ] {
                init.set_option(option, "no")?;
            }
        }
        init.set_option("vo", "libmpv")?;
        // Unix presentation applies the video rotation after rendering.
        #[cfg(unix)]
        init.set_option("video-rotate", "no")?;
        if let Some(backend) = interop {
            let _ = init.set_option("gpu-hwdec-interop", backend);
            // One current and one queued libmpv frame plus three in flight.
            // D3D11 effects consume a rendered texture, never an AVFrame.
            // This is headroom above the codec's own reference requirements.
            #[cfg(windows)]
            if confined && backend == "d3d11va" {
                let _ = init.set_option("hwdec-extra-frames", 5_i64);
            }
            // With config disabled, ~~cache may have no absolute expansion.
            // Only compiled GPU programs live here. Missing or read-only cache
            // directories must never prevent playback.
            #[cfg(windows)]
            if let Some(root) = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
                && root.is_absolute()
            {
                let cache = root
                    .join("dev.openplayer.app")
                    .join("cache")
                    .join("shaders");
                if let Some(dir) = cache.to_str()
                    && std::fs::create_dir_all(&cache).is_ok()
                {
                    let _ = init.set_option("gpu-shader-cache-dir", dir);
                }
            }
        }
        let _ = init.set_option("audio-fallback-to-null", true);
        #[cfg(unix)]
        let _ = init.set_option("sws-allow-zimg", false);
        // Linux's SW API converts every frame to BGR0. Keep the scaler and
        // output size, but allow swscale's optimized chroma/rounding paths.
        #[cfg(target_os = "linux")]
        let _ = init.set_option("sws-fast", true);
        init.set_option("hwdec", "no")?;
        init.set_option("keep-open", true)?;
        init.set_option("input-default-bindings", false)?;
        disable_builtin_scripts(&init)?;
        Ok(())
    })?;
    #[cfg(target_os = "linux")]
    guard_legacy_nvdec(&mpv);
    if let Ok(version) = mpv.get_property::<String>("mpv-version") {
        eprintln!("OpenPlayer playback core: {version}");
    }
    Ok(mpv)
}

/// Independent video viewports do not share the primary media queue or preferences.
/// Start with copy-back for software rendering. A Windows viewport switches to
/// direct decoding once its dedicated D3D11 render context is available.
pub fn create_viewport(network: bool) -> libmpv2::Result<Mpv> {
    let mpv = Mpv::with_initializer(|init| {
        disable_builtin_scripts(&init)?;
        for (key, value) in [
            ("vo", "libmpv"),
            ("config", "no"),
            ("terminal", "no"),
            ("load-scripts", "no"),
            ("autoload-files", "no"),
            // HLS must be able to fetch media segments. Network inputs keep
            // libmpv's safe origin rules and the protocol restriction below.
            ("access-references", if network { "yes" } else { "no" }),
            ("audio-display", "no"),
            ("sid", "no"),
            ("hwdec", DecodePath::Copy.hwdec()),
            ("vd-lavc-threads", "2"),
            ("mute", "yes"),
            ("network-timeout", "8"),
            ("demuxer-max-bytes", "12MiB"),
            ("demuxer-max-back-bytes", "1MiB"),
            ("keep-open", if network { "no" } else { "yes" }),
        ] {
            init.set_option(key, value)?;
        }
        let _ = init.set_option("audio-fallback-to-null", true);
        #[cfg(target_os = "linux")]
        {
            let _ = init.set_option("sws-allow-zimg", false);
            let _ = init.set_option("sws-fast", true);
        }
        #[cfg(windows)]
        let _ = init.set_option("gpu-hwdec-interop", "d3d11va");
        if network {
            // mpv parses comma-separated key/value pairs. Keep the complete
            // libavformat protocol list in a single value, including HLS over TLS.
            let protocols =
                "protocol_whitelist=[http,https,rtsp,rtsps,rtmp,rtmps,rtp,tcp,tls,udp,crypto]";
            init.set_option("demuxer-lavf-o", protocols)?;
            init.set_option("stream-lavf-o", protocols)?;
        }
        Ok(())
    })?;
    #[cfg(target_os = "linux")]
    guard_legacy_nvdec(&mpv);
    Ok(mpv)
}

#[test]
fn network_and_local_viewports_accept_their_full_option_sets() {
    for network in [true, false] {
        let mpv = create_viewport(network).unwrap();
        assert!(mpv.get_property::<bool>("mute").unwrap());
        assert_eq!(
            mpv.get_property::<bool>("access-references").unwrap(),
            network
        );
    }
}

pub fn loadfile_has_playlist_index() -> bool {
    // mpv 0.38 (client API 2.3) inserted the playlist index before file-local options.
    // SAFETY: this version query takes no pointers and needs no initialized handle.
    (unsafe { libmpv2_sys::mpv_client_api_version() }) >= (2 << 16 | 3)
}

fn load_options(media: &Media, resume: f64) -> Option<String> {
    if !media.network {
        // Keep packets already consumed by the decoder available when recording starts.
        let preroll =
            format!("demuxer-seekable-cache=yes,demuxer-max-back-bytes={LOCAL_RECORDING_PREROLL}");
        if resume > 0. {
            Some(format!("{preroll},start={resume}"))
        } else {
            Some(preroll)
        }
    } else if media.is_hls() {
        // Keep live manifests in the HLS demuxer as their media window advances.
        let options = "demuxer=+lavf,demuxer-lavf-format=hls";
        Some(if resume > 0. {
            format!("{options},start={resume}")
        } else {
            options.to_owned()
        })
    } else if resume > 0. {
        Some(format!("start={resume}"))
    } else {
        None
    }
}

pub fn can_seek(mpv: &Mpv, mode: SeekMode) -> bool {
    mode != SeekMode::Exact || mpv.get_property::<bool>("seekable").unwrap_or(false)
}

fn seek_flags(mode: SeekMode) -> Option<&'static str> {
    match mode {
        SeekMode::Exact | SeekMode::ContinueExact => Some("absolute+exact"),
        SeekMode::Preview => Some("absolute+keyframes"),
        SeekMode::Coalesce => None,
    }
}

pub fn dispatch_seek(mpv: &Mpv, target: f64, mode: SeekMode) -> libmpv2::Result<()> {
    if let Some(flags) = seek_flags(mode) {
        mpv.command("seek", &[&target.to_string(), flags])?;
    }
    Ok(())
}

pub fn loadfile(mpv: &Mpv, media: &Media, resume: f64) -> libmpv2::Result<()> {
    match load_options(media, resume) {
        Some(options) if loadfile_has_playlist_index() => {
            mpv.command("loadfile", &[&media.source, "replace", "-1", &options])
        }
        Some(options) => mpv.command("loadfile", &[&media.source, "replace", &options]),
        None => mpv.command("loadfile", &[&media.source, "replace"]),
    }
}

/// libmpv's software output can use rotated crop bounds on unrotated
/// pixels (abort on 0.40/0.41, incorrect orientation on 0.42). Disable
/// video-rotate before loading. Playback rotates before OSD, while independent
/// frame reads can rotate the smaller, already scaled output directly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoftwareRotation {
    #[default]
    None,
    Clockwise,
    HalfTurn,
    CounterClockwise,
}

impl SoftwareRotation {
    pub fn read(mpv: &Mpv) -> Self {
        let angle = mpv
            .get_property::<i64>("current-tracks/video/demux-rotation")
            .or_else(|_| mpv.get_property::<i64>("video-dec-params/rotate"))
            .unwrap_or_default();
        Self::from_degrees(angle)
    }

    pub fn from_degrees(angle: i64) -> Self {
        match angle.rem_euclid(360) {
            90 => Self::Clockwise,
            180 => Self::HalfTurn,
            270 => Self::CounterClockwise,
            _ => Self::None,
        }
    }

    pub fn sync(&mut self, mpv: &Mpv) -> libmpv2::Result<()> {
        let rotation = Self::read(mpv);
        if rotation == *self {
            return Ok(());
        }
        match rotation {
            Self::Clockwise => mpv.command("vf", &["add", "@op-rotate:lavfi=[transpose=clock]"])?,
            Self::HalfTurn => mpv.command("vf", &["add", "@op-rotate:lavfi=[hflip,vflip]"])?,
            Self::CounterClockwise => {
                mpv.command("vf", &["add", "@op-rotate:lavfi=[transpose=cclock]"])?
            }
            Self::None => mpv.command("vf", &["remove", "@op-rotate"])?,
        }
        *self = rotation;
        Ok(())
    }
}

pub fn video_aspect_ratio(mpv: &Mpv) -> Option<f64> {
    let ratio = mpv
        .get_property::<f64>("video-out-params/aspect")
        .ok()
        .filter(|ratio| ratio.is_finite() && *ratio > 0.)?;
    let rotation = mpv
        .get_property::<i64>("video-out-params/rotate")
        .unwrap_or(0);
    Some(if rotation.rem_euclid(180) == 90 {
        ratio.recip()
    } else {
        ratio
    })
}

const MAX_TRACKS: i64 = 1000;

pub fn track_count(mpv: &Mpv) -> i64 {
    mpv.get_property::<i64>("track-list/count")
        .unwrap_or(0)
        .clamp(0, MAX_TRACKS)
}

pub fn tracks(mpv: &Mpv) -> Vec<Track> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if let Some(tracks) = mpv.remote_tracks() {
        return tracks;
    }
    read_tracks(mpv).collect()
}

fn read_tracks(mpv: &Mpv) -> impl Iterator<Item = Track> + '_ {
    let optional =
        move |prefix: &str, key: &str| mpv.get_property::<String>(&format!("{prefix}/{key}")).ok();
    let count = track_count(mpv);
    (0..count).filter_map(move |index| {
        let key = format!("track-list/{index}");
        let id = mpv
            .get_property::<i64>(&format!("{key}/id"))
            .ok()?
            .try_into()
            .ok()?;
        Some(Track {
            id,
            kind: optional(&key, "type")?,
            title: optional(&key, "title"),
            language: optional(&key, "lang"),
            codec: optional(&key, "codec"),
            selected: mpv
                .get_property::<bool>(&format!("{key}/selected"))
                .unwrap_or(false),
        })
    })
}

pub fn frame_rate(mpv: &Mpv) -> Option<f64> {
    mpv.get_property::<f64>("container-fps")
        .or_else(|_| mpv.get_property::<f64>("estimated-vf-fps"))
        .ok()
        .filter(|fps| fps.is_finite() && *fps > 0.)
}

/// A bounded nonblocking poll. A new load supersedes EOF, but the previous
/// recording still needs to close when files switch within a single poll.
#[derive(Default)]
pub struct PlaybackEvents {
    pub load: Option<libmpv2::Result<()>>,
    pub tracks_changed: bool,
    pub seeked: bool,
    pub restarted: bool,
    pub file_ended: bool,
    pub eof: bool,
}

impl PlaybackEvents {
    /// Append a bounded batch without discarding a load awaiting playback restart.
    pub fn poll(&mut self, mpv: &Mpv) {
        for _ in 0..48 {
            let Some(event) = mpv.wait_event(0.) else {
                break;
            };
            self.push(event);
        }
    }

    fn push(&mut self, event: libmpv2::Result<Event<'_>>) {
        match event {
            Ok(Event::StartFile) => {
                self.load = None;
                self.seeked = false;
                self.restarted = false;
                self.eof = false;
            }
            Ok(Event::FileLoaded) => {
                self.load = Some(Ok(()));
                self.eof = false;
            }
            Ok(Event::VideoReconfig | Event::AudioReconfig) => self.tracks_changed = true,
            Ok(Event::Seek) => {
                self.seeked = true;
                self.restarted = false;
            }
            Ok(Event::PlaybackRestart) => self.restarted = true,
            Ok(Event::EndFile(reason)) => {
                self.file_ended = true;
                self.eof = reason == mpv_end_file_reason_MPV_END_FILE_REASON_EOF;
            }
            Err(err) if !matches!(self.load, Some(Ok(()))) => self.load = Some(Err(err)),
            _ => {}
        }
    }
}

pub fn poll_events(mpv: &Mpv) -> PlaybackEvents {
    let mut batch = PlaybackEvents::default();
    batch.poll(mpv);
    batch
}

/// The active track and clock for a live caption tick. A seek suppresses the
/// sample so a temporary missing track cannot restart the caption session.
#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    derive(serde::Serialize, serde::Deserialize)
)]
#[derive(Debug, PartialEq)]
pub struct CaptionSample {
    pub position: Option<f64>,
    pub track: i64,
}

fn read_caption_sample(mpv: &libmpv2::Mpv, speech: bool) -> Option<CaptionSample> {
    if mpv.get_property::<bool>("seeking").unwrap_or(false) {
        return None;
    }
    Some(CaptionSample {
        position: mpv
            .get_property::<f64>("time-pos")
            .ok()
            .filter(|v| v.is_finite()),
        track: mpv
            .get_property::<i64>(if speech { "aid" } else { "sid" })
            .unwrap_or(0),
    })
}

pub fn caption_sample(mpv: &Mpv, speech: bool) -> Option<CaptionSample> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if mpv.isolated() {
        return mpv.remote_caption_sample(speech);
    }
    read_caption_sample(local(mpv), speech)
}

/// Fixed, read-only worker query. Call on a low-frequency background sampler.
/// Packet rates are recent estimates. Never substitute the file average.
#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    derive(serde::Serialize, serde::Deserialize)
)]
#[derive(Default, Debug)]
pub struct DecodeMetrics {
    pub video_bps: Option<u64>,
    pub audio_bps: Option<u64>,
    pub dropped: Option<u64>,
    pub decoder_dropped: Option<u64>,
    pub resolution: Option<(u32, u32)>,
    pub decoder: Option<String>,
}

fn read_decode_metrics(mpv: &libmpv2::Mpv) -> DecodeMetrics {
    let count = |key| u64::try_from(mpv.get_property::<i64>(key).ok()?).ok();
    let positive = |key| count(key).filter(|n| *n > 0);
    let dimension = |key| u32::try_from(positive(key)?).ok();
    DecodeMetrics {
        video_bps: positive("video-bitrate"),
        audio_bps: positive("audio-bitrate"),
        dropped: count("frame-drop-count"),
        decoder_dropped: count("decoder-frame-drop-count"),
        resolution: dimension("width").zip(dimension("height")),
        decoder: mpv.get_property::<String>("hwdec-current").ok(),
    }
}

pub fn decode_metrics(mpv: &Mpv) -> Option<DecodeMetrics> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if mpv.isolated() {
        return mpv.remote_decode_metrics();
    }
    Some(read_decode_metrics(local(mpv)))
}

pub fn clock(mpv: &Mpv, ended: bool) -> ClockSample {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if mpv.isolated() {
        return mpv.remote_clock(ended).unwrap_or(ClockSample {
            paused: true,
            eof: ended,
            ..Default::default()
        });
    }
    ClockSample {
        eof: ended || mpv.get_property::<bool>("eof-reached").unwrap_or(false),
        paused: mpv.get_property("pause").unwrap_or(true),
        buffering: mpv.get_property("paused-for-cache").unwrap_or(false),
        seeking: mpv.get_property("seeking").unwrap_or(false),
        position: mpv.get_property("time-pos").ok(),
        duration: mpv.get_property("duration").ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_only_dispatched_positions() {
        assert_eq!(
            super::seek_flags(super::SeekMode::Exact),
            Some("absolute+exact")
        );
        assert_eq!(
            super::seek_flags(super::SeekMode::ContinueExact),
            Some("absolute+exact")
        );
        assert_eq!(
            super::seek_flags(super::SeekMode::Preview),
            Some("absolute+keyframes")
        );
        assert_eq!(super::seek_flags(super::SeekMode::Coalesce), None);
    }

    #[test]
    fn a_new_seek_invalidates_an_earlier_restart_in_the_same_poll() {
        let mut batch = PlaybackEvents::default();
        batch.push(Ok(Event::PlaybackRestart));
        batch.push(Ok(Event::Seek));
        assert!(batch.seeked && !batch.restarted);
        batch.push(Ok(Event::PlaybackRestart));
        assert!(batch.restarted);
        batch.push(Ok(Event::StartFile));
        assert!(!batch.seeked && !batch.restarted);
    }

    #[test]
    fn a_new_file_supersedes_queued_eof_but_closes_the_old_recording() {
        let mut batch = PlaybackEvents::default();
        batch.push(Ok(Event::EndFile(
            mpv_end_file_reason_MPV_END_FILE_REASON_EOF,
        )));
        assert!(batch.eof);
        batch.push(Ok(Event::StartFile));
        assert!(batch.load.is_none());
        batch.push(Ok(Event::FileLoaded));
        batch.push(Ok(Event::VideoReconfig));
        assert!(matches!(batch.load, Some(Ok(()))));
        assert!(!batch.eof && batch.file_ended && batch.tracks_changed);
    }

    #[test]
    fn file_options_preserve_recording_and_stream_behavior() {
        let file = Media::local("clip.mp4".into());
        assert_eq!(
            load_options(&file, 2.5).as_deref(),
            Some("demuxer-seekable-cache=yes,demuxer-max-back-bytes=4MiB,start=2.5")
        );
        let live = Media::stream("https://example.org/live.m3u8?key=1".into(), "Live".into());
        assert_eq!(
            load_options(&live, 0.).as_deref(),
            Some("demuxer=+lavf,demuxer-lavf-format=hls")
        );
        assert_eq!(
            load_options(&live, 42.5).as_deref(),
            Some("demuxer=+lavf,demuxer-lavf-format=hls,start=42.5")
        );
        let url = Media::stream("https://example.org/test".into(), "Stream".into());
        assert_eq!(load_options(&url, 0.), None);
    }
}
