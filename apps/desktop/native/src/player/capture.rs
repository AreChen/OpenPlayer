use std::{
    fs,
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use image::{
    DynamicImage, ImageDecoder, Limits,
    codecs::{jpeg::JpegEncoder, png::PngDecoder, webp::WebPEncoder},
};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::{ImageFormat, RecordingCodec, RecordingEncoding, RecordingFormat};
use serde::Deserialize;
#[cfg(unix)]
mod linux_output;
#[cfg(target_os = "linux")]
mod linux_remux;
mod work;
pub(in crate::player) use work::cleanup;
use work::{WorkingFile, reserve_file};

use super::media_info::{MediaInfo, probe_local};

#[cfg(windows)]
mod buffers;
pub(super) mod cache;
#[cfg(windows)]
pub(in crate::player) use buffers::{FramePool, OutputStream};
#[cfg(windows)]
mod captions;
#[cfg(windows)]
use captions::composite;
mod encoder;
#[cfg(windows)]
pub(in crate::player) use encoder::realtime::EnhancedRecording;
#[cfg(any(windows, target_os = "macos"))]
pub(super) use encoder::serve_encode;

#[cfg(windows)]
pub(in crate::player) type Captions =
    std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<image::RgbaImage>>>>;
#[cfg(windows)]
pub(in crate::player) struct CaptureFeed {
    pub stream: OutputStream,
    pub captions: Option<Captions>,
}

pub(super) use encoder::export;
pub(super) use encoder::{Excerpt, recording_encoding_available};

const LIVE_TRAILER_TIMEOUT: Duration = Duration::from_secs(2);
const MINIMUM_CLIP_LENGTH: f64 = 0.05;
#[cfg(test)]
use openplayer_backend_mpv::LOCAL_RECORDING_PREROLL;
// The buffer advances to the next keyframe if playback starts between keyframes.
const CLIP_KEYFRAME_MARGIN: f64 = 2.;
const CLIP_CACHE: [(&str, &str); 3] = [
    ("demuxer-seekable-cache", "yes"),
    ("demuxer-max-back-bytes", "32MiB"),
    ("cache-secs", "30"),
];
static DOWNLOADS: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    dirs::download_dir().or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
});

pub(super) fn capture_directory(configured: Option<&Path>) -> Result<PathBuf> {
    if let Some(directory) = configured {
        ensure!(
            directory.is_absolute(),
            "The capture directory must be absolute"
        );
        return Ok(directory.to_owned());
    }
    DOWNLOADS
        .as_ref()
        .cloned()
        .context("Could not locate the Downloads folder")
}

pub(super) struct Screenshot {
    pub subtitles: bool,
    #[cfg(windows)]
    pub enhanced: Option<OutputStream>,
    #[cfg(windows)]
    pub overlay: Option<image::RgbaImage>,
}

/// Encoded, but not yet published. Dropping the pending file cancels a save.
pub(super) struct StagedScreenshot(WorkingFile);

impl StagedScreenshot {
    pub(super) fn publish(self) -> Result<PathBuf> {
        self.0.keep()
    }
}

impl Screenshot {
    pub(super) fn save(
        self,
        mpv: &Mpv,
        source: &str,
        directory: &Path,
        format: ImageFormat,
    ) -> Result<PathBuf> {
        self.stage(mpv, source, directory, format)?.publish()
    }

    pub(super) fn stage(
        self,
        mpv: &Mpv,
        source: &str,
        directory: &Path,
        format: ImageFormat,
    ) -> Result<StagedScreenshot> {
        ensure_source(mpv, source)?;
        #[cfg(windows)]
        if self.enhanced.is_some() || self.overlay.is_some() {
            let mut image = if let Some(stream) = self.enhanced {
                let frame = stream.recv_timeout(Duration::from_secs(4))?;
                let [width, height] = frame.size;
                image::RgbaImage::from_raw(width, height, frame.rgba)
                    .context("Invalid enhanced frame")?
            } else {
                let mut png = reserve_file(directory, "OpenPlayer-capture-", "png")?;
                write_screenshot(mpv, &mut png, ImageFormat::Png, self.subtitles)?;
                image::open(&png)?.into_rgba8()
            };
            composite(&mut image, self.overlay.as_ref());
            ensure_source(mpv, source)?;
            let file = reserve_file(directory, "OpenPlayer-", format.extension())?;
            let mut writer = BufWriter::new(fs::File::create(&file)?);
            let image = DynamicImage::ImageRgba8(image);
            match format {
                ImageFormat::Png => image.write_to(&mut writer, image::ImageFormat::Png)?,
                ImageFormat::Webp => {
                    image.write_with_encoder(WebPEncoder::new_lossless(&mut writer))?
                }
                ImageFormat::Jpeg => {
                    image.write_with_encoder(JpegEncoder::new_with_quality(&mut writer, 92))?
                }
            }
            writer.flush()?;
            drop(writer);
            return Ok(StagedScreenshot(file));
        }
        stage_original(mpv, source, directory, format, self.subtitles)
    }
}

#[cfg(test)]
fn save_screenshot(
    mpv: &Mpv,
    source: &str,
    directory: &Path,
    format: ImageFormat,
) -> Result<PathBuf> {
    stage_original(mpv, source, directory, format, true)?.publish()
}

fn stage_original(
    mpv: &Mpv,
    source: &str,
    directory: &Path,
    format: ImageFormat,
    subtitles: bool,
) -> Result<StagedScreenshot> {
    ensure_source(mpv, source)?;
    let mut file = reserve_file(directory, "OpenPlayer-", format.extension())?;
    if let Err(error) = write_screenshot(mpv, &mut file, format, subtitles) {
        if format == ImageFormat::Png {
            return Err(error);
        }
        // Distribution builds can omit the FFmpeg encoder for the requested format.
        let fallback = (|| -> Result<()> {
            ensure_source(mpv, source)?;
            let mut png = reserve_file(directory, "OpenPlayer-capture-", "png")?;
            write_screenshot(mpv, &mut png, ImageFormat::Png, subtitles)?;
            transcode_screenshot(&png, &file, format)
        })();
        fallback.with_context(|| format!("Could not use the image encoder after {error:#}"))?;
    }
    ensure_source(mpv, source)?;
    ensure!(
        file.metadata()?.len() > 0,
        "Could not capture the current frame"
    );
    Ok(StagedScreenshot(file))
}

fn transcode_screenshot(png: &Path, output: &Path, format: ImageFormat) -> Result<()> {
    // Keep ImageReader's default allocation checks while decoding only mpv's PNG.
    let mut limits = Limits::default();
    let input = BufReader::new(fs::File::open(png)?);
    let mut decoder = PngDecoder::with_limits(input, limits.clone())?;
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let image = DynamicImage::from_decoder(decoder)?;

    // GPUI enables many image formats. Only link the two fallback encoders here.
    let mut writer = BufWriter::new(fs::File::create(output)?);
    match format {
        ImageFormat::Jpeg => image.write_with_encoder(JpegEncoder::new(&mut writer))?,
        ImageFormat::Webp => image.write_with_encoder(WebPEncoder::new_lossless(&mut writer))?,
        ImageFormat::Png => unreachable!("PNG is the fallback source"),
    }
    writer.flush()?;
    Ok(())
}

fn write_screenshot(
    mpv: &Mpv,
    file: &mut WorkingFile,
    format: ImageFormat,
    subtitles: bool,
) -> Result<()> {
    let path = file.playback_path(mpv)?;
    // mpv detaches screenshot writing from its core using a copy of these options.
    let fast_compression = match format {
        ImageFormat::Png => Some(("screenshot-png-compression", 2)),
        ImageFormat::Webp => Some(("screenshot-webp-compression", 1)),
        ImageFormat::Jpeg => None,
    };
    let restore = fast_compression.and_then(|(name, level)| {
        let previous = mpv.get_property::<i64>(name).ok()?;
        (previous > level && mpv.set_property(name, level).is_ok()).then_some((name, previous))
    });
    let result = mpv.command(
        "screenshot-to-file",
        &[path, if subtitles { "subtitles" } else { "video" }],
    );
    if let Some((name, previous)) = restore {
        let _ = mpv.set_property(name, previous);
    }
    result.with_context(|| format!("Write {} screenshot with mpv", format.extension()))?;
    file.collect_playback()
}

fn ensure_source(mpv: &Mpv, source: &str) -> Result<()> {
    ensure!(
        mpv.get_property::<String>("path").as_deref().ok() == Some(source),
        "The active media changed"
    );
    Ok(())
}

fn file_path(file: &Path) -> Result<&str> {
    file.to_str().context("The capture path is not valid UTF-8")
}

struct CacheSettings {
    previous: Vec<(&'static str, String)>,
}

impl CacheSettings {
    fn enable(mpv: &Mpv) -> Result<Self> {
        Self::apply(mpv, &CLIP_CACHE)
    }

    fn apply(mpv: &Mpv, options: &[(&'static str, &str)]) -> Result<Self> {
        let mut settings = Self {
            previous: Vec::with_capacity(options.len()),
        };
        for &(name, value) in options {
            let apply = (|| {
                let previous = mpv.get_property::<String>(name)?;
                mpv.set_property(name, value)?;
                settings.previous.push((name, previous));
                Ok(())
            })();
            if let Err(error) = apply {
                settings.restore(mpv);
                return Err(error);
            }
        }
        Ok(settings)
    }

    fn restore(self, mpv: &Mpv) {
        for (name, previous) in self.previous.into_iter().rev() {
            let _ = mpv.set_property(name, previous);
        }
    }
}

enum RecordingState {
    Clip {
        start: f64,
        cache: CacheSettings,
    },
    Stream,
    Stopped {
        live: bool,
        bounded: Option<WorkingFile>,
    },
    Failed,
}

pub(super) struct Recording {
    source: String,
    client: Mpv,
    output: Option<WorkingFile>,
    format: RecordingFormat,
    encoding: RecordingEncoding,
    state: RecordingState,
    #[cfg(target_os = "linux")]
    recovery: Option<linux_remux::Clip>,
}

pub(super) struct SavedRecording {
    pub path: PathBuf,
    pub encoder: Option<&'static str>,
    pub warning: Option<String>,
}

impl Recording {
    #[cfg(test)]
    pub(super) fn start(
        mpv: &Mpv,
        source: &str,
        directory: &Path,
        format: RecordingFormat,
    ) -> Result<Self> {
        Self::start_with_encoding(mpv, source, directory, format, RecordingEncoding::default())
    }

    pub(super) fn start_with_encoding(
        mpv: &Mpv,
        source: &str,
        directory: &Path,
        format: RecordingFormat,
        encoding: RecordingEncoding,
    ) -> Result<Self> {
        ensure_source(mpv, source)?;
        let mut output = reserve_file(
            directory,
            "OpenPlayer-recording-",
            source_format(format, encoding).extension(),
        )?;
        let path = output.playback_path(mpv)?;
        let client = mpv.create_client(None)?;
        let seekable = mpv
            .get_property::<String>("seekable")
            .is_ok_and(|value| value == "yes");
        #[cfg(target_os = "linux")]
        let mut recovery = None;
        let state = if is_live_protocol(source) || !seekable {
            ensure!(
                mpv.get_property::<String>("stream-record")?.is_empty(),
                "A stream recording is already active"
            );
            mpv.set_property("stream-record", path)?;
            RecordingState::Stream
        } else {
            let start = playback_time(mpv)?;
            #[cfg(target_os = "linux")]
            {
                recovery = linux_remux::Clip::prepare(mpv, source, start);
            }
            let cache = CacheSettings::enable(mpv)?;
            // Start while this demuxer is active. The open-ended dump replies only
            // when stopped, so its command must not wait for that reply.
            if let Err(error) =
                mpv.command("async", &["dump-cache", &format!("{start:.6}"), "no", path])
            {
                cache.restore(mpv);
                return Err(error.into());
            }
            RecordingState::Clip { start, cache }
        };
        Ok(Self {
            source: source.to_owned(),
            client,
            output: Some(output),
            format,
            encoding,
            state,
            #[cfg(target_os = "linux")]
            recovery,
        })
    }

    /// Seal the output before a seek, track switch or file replacement can affect it.
    /// Inspecting the resulting file runs separately in `finish`.
    pub(super) fn stop(&mut self, mpv: &Mpv) -> Result<()> {
        let state = std::mem::replace(&mut self.state, RecordingState::Failed);
        match state {
            RecordingState::Clip { start, cache } => {
                let result = self.seal_clip(mpv, start);
                cache.restore(&self.client);
                self.state = RecordingState::Stopped {
                    live: false,
                    bounded: result?,
                };
            }
            RecordingState::Stream => {
                if let Err(error) = self.client.set_property("stream-record", "") {
                    self.state = RecordingState::Stream;
                    return Err(error.into());
                }
                self.state = RecordingState::Stopped {
                    live: true,
                    bounded: None,
                };
            }
            state => {
                self.state = state;
                ensure!(
                    matches!(self.state, RecordingState::Stopped { .. }),
                    "The recording could not be stopped"
                );
            }
        }
        Ok(())
    }

    fn seal_clip(&mut self, mpv: &Mpv, start: f64) -> Result<Option<WorkingFile>> {
        let end = ensure_source(mpv, &self.source)
            .and_then(|()| playback_time(mpv))
            .ok();
        let closed = close_cache_dump(&self.client);
        let Some(end) = end else {
            // A replaced or closed demuxer has already closed its recording.
            return Ok(None);
        };
        closed?;
        ensure!(
            end - start >= MINIMUM_CLIP_LENGTH,
            "Play some media before stopping the recording"
        );
        #[cfg(target_os = "linux")]
        if let Some(clip) = self.recovery.as_mut() {
            clip.set_end(end);
        }
        // The demuxer is still open now. Retain both mpv fallbacks in case the
        // later writer cannot run FFmpeg or its build lacks the fd protocol.
        Ok(self.write_bounded_clip(mpv, start, end).ok().flatten())
    }

    fn write_bounded_clip(&self, mpv: &Mpv, start: f64, end: f64) -> Result<Option<WorkingFile>> {
        if !contains_capture_range(mpv, start, end)? {
            return Ok(None);
        }
        let directory = self
            .output
            .as_deref()
            .and_then(Path::parent)
            .context("The recording directory is missing")?;
        let mut output = reserve_file(
            directory,
            "OpenPlayer-recording-",
            source_format(self.format, self.encoding).extension(),
        )?;
        mpv.command(
            "dump-cache",
            &[
                &format!("{start:.6}"),
                &format!("{end:.6}"),
                output.playback_path(mpv)?,
            ],
        )?;
        Ok(Some(output))
    }

    #[cfg(test)]
    pub(super) fn finish(self) -> Result<PathBuf> {
        Ok(self.finish_with_details(&AtomicBool::new(false))?.path)
    }

    pub(super) fn finish_with_details(mut self, cancelled: &AtomicBool) -> Result<SavedRecording> {
        #[cfg(target_os = "linux")]
        let recovered = self.recover_local(cancelled);
        #[cfg(not(target_os = "linux"))]
        let recovered = None;
        let (file, media) = recovered.map_or_else(|| self.take_source(), Ok)?;
        if self.encoding.codec == RecordingCodec::Original {
            return Ok(SavedRecording {
                path: file.keep()?,
                encoder: None,
                warning: None,
            });
        }
        let encoded = encoder::encode(&file, &media, self.format, self.encoding, cancelled)
            .and_then(|(output, encoder)| Ok((output.keep()?, encoder)));
        match encoded {
            Ok((path, encoder)) => Ok(SavedRecording {
                path,
                encoder: Some(encoder),
                warning: None,
            }),
            Err(error) => Ok(SavedRecording {
                path: file.keep()?,
                encoder: None,
                warning: Some(format!("{error:#}")),
            }),
        }
    }

    fn take_source(&mut self) -> Result<(WorkingFile, MediaInfo)> {
        let RecordingState::Stopped { live, bounded } = &mut self.state else {
            anyhow::bail!("Stop the recording before saving it");
        };
        let live = *live;
        if let Some(mut bounded) = bounded.take()
            && bounded.collect_playback().is_ok()
            && let Some(media) = self.recorded_media(&bounded)
        {
            return Ok((bounded, media));
        }
        let mut file = self
            .output
            .take()
            .context("The recording file is missing")?;
        // Live muxers can finish writing their trailers after stream-record was cleared.
        let deadline = Instant::now() + LIVE_TRAILER_TIMEOUT;
        loop {
            file.collect_playback()?;
            if let Some(media) = self.recorded_media(&file) {
                return Ok((file, media));
            }
            ensure!(
                live && Instant::now() < deadline,
                "Could not save a playable recording. Try a longer recording or a different container."
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn recorded_media(&self, file: &Path) -> Option<MediaInfo> {
        let media = playable(file)?;
        #[cfg(target_os = "linux")]
        if let Some(clip) = &self.recovery
            && !clip.complete(&media)
        {
            return None;
        }
        Some(media)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        match std::mem::replace(&mut self.state, RecordingState::Failed) {
            RecordingState::Clip { cache, .. } => {
                let _ = close_cache_dump(&self.client);
                cache.restore(&self.client);
            }
            RecordingState::Stream => {
                let _ = self.client.set_property("stream-record", "");
            }
            RecordingState::Stopped { .. } | RecordingState::Failed => {}
        }
    }
}

fn close_cache_dump(mpv: &Mpv) -> Result<()> {
    Ok(mpv.command("dump-cache", &["0", "0", ""])?)
}

fn source_format(format: RecordingFormat, encoding: RecordingEncoding) -> RecordingFormat {
    // Keep the source packet formats in a Matroska spool when encoding. The
    // selected output container need not support the original video codec.
    if encoding.codec == RecordingCodec::Original {
        format
    } else {
        RecordingFormat::Mkv
    }
}

fn playable(path: &Path) -> Option<MediaInfo> {
    path.metadata()
        .is_ok_and(|metadata| metadata.len() > 0)
        .then_some(())?;
    probe_local(path)
        .ok()
        .filter(|media| media.duration_seconds.is_none_or(|value| value > 0.))
}

fn is_live_protocol(source: &str) -> bool {
    source.split_once("://").is_some_and(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "rtmp" | "rtmps" | "rtsp" | "rtsps" | "srt" | "udp"
        )
    })
}

fn playback_time(mpv: &Mpv) -> Result<f64> {
    let position = mpv.get_property::<f64>("time-pos")?;
    ensure!(position.is_finite(), "The media position is unavailable");
    Ok(position.max(0.))
}

fn contains_capture_range(mpv: &Mpv, start: f64, end: f64) -> Result<bool> {
    cached_range(mpv, start, end, CLIP_KEYFRAME_MARGIN)
}

fn cached_range(mpv: &Mpv, start: f64, end: f64, margin: f64) -> Result<bool> {
    #[derive(Deserialize)]
    struct CacheRange {
        start: f64,
        end: f64,
    }
    #[derive(Deserialize)]
    struct CacheState {
        #[serde(rename = "seekable-ranges")]
        ranges: Vec<CacheRange>,
    }
    // libmpv serializes node-valued properties to JSON for string clients.
    let state: CacheState =
        serde_json::from_str(&mpv.get_property::<String>("demuxer-cache-state")?)
            .context("The media cache is unavailable")?;
    Ok(state.ranges.iter().any(|range| {
        range.start <= start + margin
            && (range.start < end || start == end)
            && range.end + margin >= end
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_screenshot_drops_on_cancellation_and_publishes_once() -> Result<()> {
        let root = tempfile::tempdir()?;
        let stage = || -> Result<StagedScreenshot> {
            let file = reserve_file(root.path(), "OpenPlayer-", "png")?;
            std::fs::write(&*file, b"temporary sample")?;
            Ok(StagedScreenshot(file))
        };
        drop(stage()?);
        assert_eq!(std::fs::read_dir(root.path())?.count(), 0);
        let saved = stage()?.publish()?;
        assert_eq!(std::fs::read(saved)?, b"temporary sample");
        assert_eq!(std::fs::read_dir(root.path())?.count(), 1);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    mod linux_vulkan;

    #[cfg(target_os = "linux")]
    mod linux_recording;

    #[cfg(windows)]
    #[test]
    fn video_only_output_is_opaque_and_blends_premultiplied_captions_once() {
        let mut video = image::RgbaImage::from_pixel(2, 1, image::Rgba([120, 60, 12, 0]));
        let overlay = image::RgbaImage::from_raw(2, 1, vec![100, 50, 0, 128, 0, 0, 0, 0]).unwrap();
        composite(&mut video, Some(&overlay));
        assert_eq!(video.into_raw(), [160, 80, 6, 255, 120, 60, 12, 255]);
    }

    const SAMPLE_RATE: u32 = 8_000;

    fn write_wave(path: &Path, sample_rate: u32) -> Result<()> {
        let length = sample_rate * 2 * 12;
        let mut wave = b"RIFF".to_vec();
        wave.extend_from_slice(&(length + 36).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wave.extend_from_slice(&sample_rate.to_le_bytes());
        wave.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        wave.extend_from_slice(b"\x02\0\x10\0data");
        wave.extend_from_slice(&length.to_le_bytes());
        wave.resize(wave.len() + length as usize, 0);
        Ok(fs::write(path, wave)?)
    }

    fn headless_mpv() -> Result<Mpv> {
        Ok(Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("ao", "null")?;
            init.set_option("keep-open", true)?;
            init.set_option("demuxer-seekable-cache", "yes")?;
            init.set_option("demuxer-max-back-bytes", LOCAL_RECORDING_PREROLL)?;
            init.set_option("pause", true)
        })?)
    }

    fn wait_for(mpv: &Mpv, condition: impl Fn() -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            ensure!(Instant::now() < deadline, "Timed out awaiting test media");
            mpv.wait_event(0.02);
        }
        Ok(())
    }

    #[test]
    fn screenshot_fallback_converts_rgba_and_preserves_webp_alpha() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let png = directory.path().join("source.png");
        let pixels = image::RgbaImage::from_fn(16, 8, |x, y| {
            image::Rgba([120, 80, 40, (x * 8 + y * 16 + 1) as u8])
        });
        pixels.save(&png)?;
        for format in [ImageFormat::Jpeg, ImageFormat::Webp] {
            let output = directory
                .path()
                .join(format!("frame.{}", format.extension()));
            transcode_screenshot(&png, &output, format)?;
            let decoded = image::open(output)?;
            if format == ImageFormat::Webp {
                assert_eq!(decoded.to_rgba8(), pixels);
            } else {
                assert_eq!(decoded.color(), image::ColorType::Rgb8);
                assert_eq!((decoded.width(), decoded.height()), pixels.dimensions());
                let sample = decoded.to_rgb8()[(0, 0)];
                assert!(
                    sample
                        .0
                        .iter()
                        .zip([120, 80, 40])
                        .all(|(a, b)| a.abs_diff(b) <= 2)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn screenshot_fallback_rejects_invalid_png_before_opening_output() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let png = directory.path().join("bad.png");
        let output = directory.path().join("frame.jpg");
        fs::write(&png, b"invalid")?;
        assert!(transcode_screenshot(&png, &output, ImageFormat::Jpeg).is_err());
        assert!(!output.exists());
        Ok(())
    }

    #[test]
    fn captures_all_requested_image_formats_without_overwriting() -> Result<()> {
        check_image_formats(headless_mpv()?)
    }

    fn check_image_formats(mpv: Mpv) -> Result<()> {
        let directory = tempfile::tempdir()?;
        let video = directory.path().join("sample.y4m");
        let mut frames = b"YUV4MPEG2 W16 H16 F1:1 Ip A1:1 C420jpeg\n".to_vec();
        for _ in 0..4 {
            frames.extend_from_slice(b"FRAME\n");
            frames.extend([80; 384]);
        }
        fs::write(&video, frames)?;
        let source = file_path(&video)?;
        mpv.command("loadfile", &[source])?;
        wait_for(&mpv, || {
            mpv.get_property::<i64>("video-out-params/w").is_ok()
        })?;
        let output = directory.path().join("captures");
        mpv.set_property("screenshot-png-compression", 7_i64)?;
        mpv.set_property("screenshot-webp-compression", 4_i64)?;
        for (format, signature) in [
            (ImageFormat::Png, b"\x89PNG\r\n\x1a\n".as_slice()),
            (ImageFormat::Jpeg, b"\xff\xd8"),
            (ImageFormat::Webp, b"RIFF"),
        ] {
            let first = save_screenshot(&mpv, source, &output, format)?;
            let second = save_screenshot(&mpv, source, &output, format)?;
            assert_ne!(first, second);
            for path in [first, second] {
                assert_eq!(path.extension().unwrap(), format.extension());
                let bytes = fs::read(path)?;
                assert!(bytes.starts_with(signature));
                if format == ImageFormat::Webp {
                    assert_eq!(&bytes[8..12], b"WEBP");
                }
            }
        }
        assert_eq!(mpv.get_property::<i64>("screenshot-png-compression")?, 7);
        assert_eq!(mpv.get_property::<i64>("screenshot-webp-compression")?, 4);
        assert!(save_screenshot(&mpv, "different.mp4", &output, ImageFormat::Png).is_err());
        assert_eq!(fs::read_dir(output)?.count(), 6);
        Ok(())
    }

    #[test]
    fn seals_a_short_clip_before_loading_another_file() -> Result<()> {
        check_short_clip(headless_mpv()?)
    }

    fn check_short_clip(mpv: Mpv) -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("sample.wav");
        let replacement = directory.path().join("other.wav");
        write_wave(&source, SAMPLE_RATE)?;
        write_wave(&replacement, SAMPLE_RATE * 2)?;
        mpv.set_property("speed", 4.)?;
        let cache_before = CLIP_CACHE
            .iter()
            .map(|(name, _)| mpv.get_property::<String>(name))
            .collect::<libmpv2::Result<Vec<_>>>()?;
        mpv.command("loadfile", &[file_path(&source)?])?;
        mpv.set_property("pause", false)?;
        wait_for(&mpv, || playback_time(&mpv).is_ok_and(|time| time >= 3.))?;
        mpv.set_property("pause", true)?;
        let start = playback_time(&mpv)?;

        let mut capture = Recording::start(
            &mpv,
            file_path(&source)?,
            directory.path(),
            RecordingFormat::Mkv,
        )?;
        mpv.set_property("pause", false)?;
        wait_for(&mpv, || {
            playback_time(&mpv).is_ok_and(|time| time >= start + 2.)
        })?;
        capture.stop(&mpv)?;
        mpv.command("seek", &["8", "absolute+exact"])?;
        mpv.command("loadfile", &[file_path(&replacement)?])?;
        let path = capture.finish()?;
        let clip = probe_local(&path)?;
        let duration = clip.duration_seconds.context("Clip duration unavailable")?;
        assert!(
            (1.5..4.0).contains(&duration),
            "Clip duration was {duration}"
        );
        assert_eq!(
            clip.audio.and_then(|audio| audio.sample_rate_hz),
            Some(SAMPLE_RATE)
        );
        for ((name, _), before) in CLIP_CACHE.iter().zip(cache_before) {
            assert_eq!(mpv.get_property::<String>(name)?, before, "{name}");
        }
        assert_eq!(fs::read_dir(directory.path())?.count(), 3);
        Ok(())
    }

    #[test]
    fn saves_the_continuous_recording_after_the_start_leaves_the_cache() -> Result<()> {
        check_continuous_recording(headless_mpv()?, false)
    }

    fn check_continuous_recording(mpv: Mpv, staged: bool) -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("sample.wav");
        write_wave(&source, SAMPLE_RATE)?;
        mpv.set_property("speed", 4.)?;
        mpv.command("loadfile", &[file_path(&source)?])?;
        wait_for(&mpv, || playback_time(&mpv).is_ok())?;

        let mut recording = Recording::start(
            &mpv,
            file_path(&source)?,
            directory.path(),
            RecordingFormat::Mkv,
        )?;
        let spool = recording.output.as_deref().unwrap().to_path_buf();
        let start = playback_time(&mpv)?;
        mpv.set_property("demuxer-max-back-bytes", "0")?;
        mpv.set_property("pause", false)?;
        wait_for(&mpv, || playback_time(&mpv).is_ok_and(|time| time >= 6.))?;
        assert!(!contains_capture_range(&mpv, start, playback_time(&mpv)?)?);
        recording.stop(&mpv)?;

        let continuous = fs::read(&spool)?;
        assert_eq!(
            continuous.is_empty(),
            staged,
            "Sandbox import must wait for finish()"
        );
        let path = recording.finish()?;
        assert!(!spool.exists(), "Temporary recording survived publication");
        if !staged {
            assert_eq!(
                fs::read(&path)?,
                continuous,
                "Expected the continuous spool"
            );
        }
        let clip = probe_local(&path)?;
        assert!(clip.duration_seconds.is_some_and(|duration| duration >= 5.));
        assert_eq!(fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(
        target_os = "linux",
        ignore = "requires OPENPLAYER_TEST_BWRAP=1, bubblewrap and user namespaces"
    )]
    fn sandboxed_capture_saves_screenshots_and_recordings() -> Result<()> {
        fn player() -> Result<Mpv> {
            let (mpv, worker) = crate::player::isolation::playback::headless_worker()?;
            ensure!(
                worker.process.output_directory().is_some(),
                "expected isolated capture output directory"
            );
            mpv.set_property("demuxer-seekable-cache", "yes")?;
            mpv.set_property("demuxer-max-back-bytes", LOCAL_RECORDING_PREROLL)?;
            mpv.set_property("pause", true)?;
            Ok(mpv)
        }
        check_image_formats(player()?)?;
        check_short_clip(player()?)?;
        check_continuous_recording(player()?, true)
    }

    #[test]
    fn discards_a_recording_stopped_before_playback_advances() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("sample.wav");
        write_wave(&source, SAMPLE_RATE)?;
        let mpv = headless_mpv()?;
        mpv.command("loadfile", &[file_path(&source)?])?;
        wait_for(&mpv, || playback_time(&mpv).is_ok())?;

        let mut recording = Recording::start(
            &mpv,
            file_path(&source)?,
            directory.path(),
            RecordingFormat::Mkv,
        )?;
        assert!(recording.stop(&mpv).is_err());
        assert!(recording.finish().is_err());
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn cancelling_transcoding_keeps_the_original_recorded_streams() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("sample.wav");
        write_wave(&source, SAMPLE_RATE)?;
        let mpv = headless_mpv()?;
        mpv.set_property("speed", 4.)?;
        mpv.command("loadfile", &[file_path(&source)?])?;
        wait_for(&mpv, || playback_time(&mpv).is_ok())?;
        let mut recording = Recording::start_with_encoding(
            &mpv,
            file_path(&source)?,
            directory.path(),
            RecordingFormat::Mp4,
            RecordingEncoding {
                codec: RecordingCodec::H264,
                ..RecordingEncoding::default()
            },
        )?;
        mpv.set_property("pause", false)?;
        wait_for(&mpv, || playback_time(&mpv).is_ok_and(|time| time >= 2.))?;
        recording.stop(&mpv)?;

        let saved = recording.finish_with_details(&AtomicBool::new(true))?;
        assert!(saved.warning.is_some());
        assert!(saved.encoder.is_none());
        assert_eq!(saved.path.extension().unwrap(), "mkv");
        assert_eq!(
            probe_local(&saved.path)?
                .audio
                .and_then(|audio| audio.sample_rate_hz),
            Some(SAMPLE_RATE)
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }
}
