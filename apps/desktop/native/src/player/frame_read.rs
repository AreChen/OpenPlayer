//! Independent, memory-only, video-only software decode for frame reads and
//! quick-open previews. Never attach a renderer to the playback/recording core.
use anyhow::{Context, Result, bail, ensure};
use base64::prelude::*;
use image::codecs::jpeg::JpegEncoder;
use libmpv2::Mpv;
use libmpv2_sys as sys;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, CString, c_void},
    path::Path,
    ptr::{self, NonNull},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

const CANCEL_CHECK: Duration = Duration::from_millis(12);

// Field order releases the software render context before its owning mpv core.
pub(super) struct Decoder {
    render: SoftwareRender,
    mpv: Mpv,
    pixels: Vec<u8>,
    size: [i32; 2],
    stride: usize,
    started: bool,
    loaded: bool,
    #[cfg(target_os = "macos")]
    rotation: openplayer_backend_mpv::SoftwareRotation,
}

impl Decoder {
    pub(super) fn new(width: usize, height: usize) -> Option<Self> {
        if !(1..=1920).contains(&width) || !(1..=1080).contains(&height) {
            return None;
        }
        let stride = (width * 4).next_multiple_of(64);
        let mpv = Mpv::with_initializer(|init| {
            #[cfg(target_os = "macos")]
            init.set_option("video-rotate", "no")?;
            for (key, value) in [
                ("vo", "libmpv"),
                ("config", "no"),
                ("autoload-files", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                ("demuxer-lavf-o", "protocol_whitelist=file"),
                ("stream-lavf-o", "protocol_whitelist=file"),
                ("hwdec", "no"),
                ("aid", "no"),
                ("sid", "no"),
                ("audio-display", "no"),
                ("sub-auto", "no"),
                ("audio-file-auto", "no"),
                ("load-scripts", "no"),
                ("access-references", "no"),
                ("osd-level", "0"),
                ("cache", "no"),
                ("demuxer-max-bytes", "8MiB"),
                ("demuxer-max-back-bytes", "0"),
                ("demuxer-readahead-secs", "0.25"),
                ("vd-lavc-threads", "2"),
                ("vd-lavc-dr", "no"),
                ("sws-fast", "yes"),
                // mpv's zimg repacker can abort on unaligned chroma widths.
                ("sws-allow-zimg", "no"),
            ] {
                init.set_option(key, value)?;
            }
            Ok(())
        })
        .ok()?;
        let render = SoftwareRender::new(&mpv)?;
        Some(Self {
            render,
            mpv,
            pixels: vec![0; stride * height + 63],
            stride,
            size: [width as i32, height as i32],
            started: false,
            loaded: false,
            #[cfg(target_os = "macos")]
            rotation: Default::default(),
        })
    }

    pub(super) fn set_preview_filter(&self, filter: &str) -> bool {
        self.mpv.set_property("vf", filter).is_ok()
    }

    pub(super) fn begin(&mut self, path: &CStr, options: &CStr) -> bool {
        self.started = false;
        self.loaded = false;
        while self.event().event_id != sys::mpv_event_id_MPV_EVENT_NONE {}
        if openplayer_backend_mpv::loadfile_has_playlist_index() {
            self.command(1, &[c"loadfile", path, c"replace", c"-1", options])
        } else {
            self.command(1, &[c"loadfile", path, c"replace", options])
        }
    }

    /// Acknowledge skipped frames as well, so mpv can advance and shut down.
    /// Rows have a 64-byte aligned stride, including for odd requested sizes.
    pub(super) fn next_frame(
        &mut self,
        due: Instant,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(&[u8], &Mpv)> {
        while Instant::now() < deadline {
            ensure!(!cancelled(), "frame read cancelled");
            loop {
                let event = self.event();
                match event.event_id {
                    sys::mpv_event_id_MPV_EVENT_NONE => break,
                    sys::mpv_event_id_MPV_EVENT_START_FILE => self.started = true,
                    sys::mpv_event_id_MPV_EVENT_FILE_LOADED if self.started => {
                        #[cfg(target_os = "macos")]
                        self.rotation.sync(&self.mpv)?;
                        self.loaded = true;
                    }
                    sys::mpv_event_id_MPV_EVENT_END_FILE if self.started => {
                        bail!("no frame at requested time")
                    }
                    sys::mpv_event_id_MPV_EVENT_COMMAND_REPLY
                        if event.reply_userdata == 1 && event.error < 0 =>
                    {
                        bail!("cannot load video")
                    }
                    _ => (),
                }
            }
            // FILE_LOADED and the render callback arrive on separate queues.
            // Leave an early update pending: a paused seek may only draw once.
            if self.loaded && self.render.updated() {
                let capture = self.render.frame_ready() && Instant::now() >= due;
                let offset = self.pixels.as_ptr().align_offset(64);
                let end = offset + self.stride * self.size[1] as usize;
                let pixels = &mut self.pixels[offset..end];
                if self.render.draw(pixels, self.size, self.stride, capture) {
                    return Ok((&self.pixels[offset..end], &self.mpv));
                }
            }
            // Decode completion wakes us immediately. Keep a bounded wait for
            // cancellation, load failures and events that do not draw a frame.
            let remaining = deadline.saturating_duration_since(Instant::now());
            let _ = self.render.ready.recv_timeout(remaining.min(CANCEL_CHECK));
        }
        bail!("frame read timed out")
    }

    fn command(&self, id: u64, args: &[&CStr]) -> bool {
        let mut args: Vec<_> = args
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([ptr::null()])
            .collect();
        // The asynchronous API copies the arguments before returning and does not
        // block waiting for the renderer to acknowledge a pending frame.
        unsafe { sys::mpv_command_async(self.mpv.ctx.as_ptr(), id, args.as_mut_ptr()) >= 0 }
    }

    fn event(&self) -> sys::mpv_event {
        // A zero timeout makes polling safe on the renderer thread. The event
        // address remains valid only through the next call to mpv_wait_event.
        unsafe { *sys::mpv_wait_event(self.mpv.ctx.as_ptr(), 0.0) }
    }
}

struct SoftwareRender {
    raw: NonNull<sys::mpv_render_context>,
    wake: Box<mpsc::SyncSender<()>>,
    ready: mpsc::Receiver<()>,
}

unsafe extern "C" fn wake_reader(data: *mut c_void) {
    // The boxed sender outlives the render context and never blocks mpv.
    let sender = unsafe { &*data.cast::<mpsc::SyncSender<()>>() };
    let _ = sender.try_send(());
}

impl SoftwareRender {
    fn new(mpv: &Mpv) -> Option<Self> {
        let mut context = ptr::null_mut();
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                c"sw".as_ptr().cast_mut().cast(),
            ),
            param(0, ptr::null_mut()),
        ];
        let status = unsafe {
            sys::mpv_render_context_create(&mut context, mpv.ctx.as_ptr(), params.as_mut_ptr())
        };
        if status < 0 {
            return None;
        }
        let (sender, ready) = mpsc::sync_channel(1);
        let mut render = Self {
            raw: NonNull::new(context)?,
            wake: Box::new(sender),
            ready,
        };
        unsafe {
            sys::mpv_render_context_set_update_callback(
                context,
                Some(wake_reader),
                ptr::from_mut(render.wake.as_mut()).cast(),
            );
        }
        Some(render)
    }

    fn updated(&self) -> bool {
        let update = unsafe { sys::mpv_render_context_update(self.raw.as_ptr()) };
        update & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) != 0
    }

    fn frame_ready(&self) -> bool {
        let mut info = sys::mpv_render_frame_info {
            flags: 0,
            target_time: 0,
        };
        let code = unsafe {
            sys::mpv_render_context_get_info(
                self.raw.as_ptr(),
                param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_NEXT_FRAME_INFO,
                    ptr::from_mut(&mut info).cast(),
                ),
            )
        };
        // A redraw on unpause must not advance a timestamped frame stream.
        let present = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_PRESENT);
        let redraw = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REDRAW);
        let repeat = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REPEAT);
        code >= 0 && info.flags & (present | redraw | repeat) == present
    }

    fn draw(
        &self,
        pixels: &mut [u8],
        mut size: [i32; 2],
        mut stride: usize,
        capture: bool,
    ) -> bool {
        let mut timed = 0i32;
        let mut skip = i32::from(!capture);
        let mut params = [
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
                size.as_mut_ptr().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
                c"bgr0".as_ptr().cast_mut().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
                ptr::from_mut(&mut stride).cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                pixels.as_mut_ptr().cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                ptr::from_mut(&mut timed).cast(),
            ),
            param(
                sys::mpv_render_param_type_MPV_RENDER_PARAM_SKIP_RENDERING,
                ptr::from_mut(&mut skip).cast(),
            ),
            param(0, ptr::null_mut()),
        ];
        // The aligned surface and stride remain valid for this synchronous render.
        let status =
            unsafe { sys::mpv_render_context_render(self.raw.as_ptr(), params.as_mut_ptr()) };
        status >= 0 && capture
    }
}

impl Drop for SoftwareRender {
    fn drop(&mut self) {
        unsafe {
            sys::mpv_render_context_set_update_callback(self.raw.as_ptr(), None, ptr::null_mut());
            sys::mpv_render_context_free(self.raw.as_ptr());
        }
    }
}

fn param(kind: sys::mpv_render_param_type, data: *mut c_void) -> sys::mpv_render_param {
    sys::mpv_render_param { type_: kind, data }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Coordinates are pixels of the scaled, aspect-fitted canvas. maxBytes is
/// the aggregate JPEG budget before base64 expansion.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct FrameRequest {
    pub times_ms: Vec<u64>,
    pub width: u32,
    pub height: u32,
    pub crop: Option<Crop>,
    pub quality: u8,
    pub deduplicate: bool,
    pub max_bytes: usize,
}

impl Default for FrameRequest {
    fn default() -> Self {
        Self {
            times_ms: Vec::new(),
            width: 640,
            height: 360,
            crop: None,
            quality: 80,
            deduplicate: true,
            max_bytes: 2 * 1024 * 1024,
        }
    }
}

impl FrameRequest {
    fn validate(&self) -> Result<Crop> {
        ensure!(
            (1..=8).contains(&self.times_ms.len()),
            "expected 1 to 8 frame times"
        );
        ensure!(
            (1..=1920).contains(&self.width) && (1..=1080).contains(&self.height),
            "invalid frame size"
        );
        ensure!((1..=100).contains(&self.quality), "invalid JPEG quality");
        ensure!(
            (1..=4 * 1024 * 1024).contains(&self.max_bytes),
            "invalid frame byte budget"
        );
        let crop = self.crop.unwrap_or(Crop {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        });
        ensure!(
            crop.width > 0
                && crop.height > 0
                && crop
                    .x
                    .checked_add(crop.width)
                    .is_some_and(|x| x <= self.width)
                && crop
                    .y
                    .checked_add(crop.height)
                    .is_some_and(|y| y <= self.height),
            "invalid frame crop"
        );
        Ok(crop)
    }
}

// Writing into fixed-size rows lets LLVM interleave the three channels on
// Apple Silicon without growing the vector one pixel at a time.
#[cfg(target_os = "macos")]
fn cropped_rgb(pixels: &[u8], stride: usize, crop: Crop, rgb: &mut Vec<[u8; 3]>) {
    let width = crop.width as usize;
    rgb.resize(width * crop.height as usize, [0; 3]);
    for (y, dst) in rgb.chunks_exact_mut(width).enumerate() {
        let start = (crop.y as usize + y) * stride + crop.x as usize * 4;
        let src = pixels[start..start + width * 4].as_chunks::<4>().0;
        for (out, &[b, g, r, _]) in dst.iter_mut().zip(src) {
            *out = [r, g, b];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn cropped_rgb(pixels: &[u8], stride: usize, crop: Crop, rgb: &mut Vec<[u8; 3]>) {
    rgb.clear();
    for y in crop.y..crop.y + crop.height {
        let start = y as usize * stride + crop.x as usize * 4;
        let row = &pixels[start..start + crop.width as usize * 4];
        rgb.extend(row.as_chunks::<4>().0.iter().map(|&[b, g, r, _]| [r, g, b]));
    }
}

/// Run only on a background worker with a host-authorized local file. Frames
/// never enter the preview cache and are dropped together on cancellation.
pub(super) fn read(
    path: &Path,
    request: &FrameRequest,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value> {
    static BUSY: Mutex<()> = Mutex::new(());
    let crop = request.validate()?;
    ensure!(!cancelled(), "frame read cancelled");
    let _guard = BUSY
        .try_lock()
        .map_err(|_| anyhow::anyhow!("frame decoder busy"))?;
    ensure!(path.is_absolute() && path.is_file(), "local video required");
    let path = CString::new(path.to_str().context("invalid video path")?)?;
    let mut decoder = Decoder::new(request.width as usize, request.height as usize)
        .context("cannot create frame decoder")?;
    let mut frames = Vec::new();
    let mut hashes = Vec::new();
    let mut duplicates = Vec::new();
    let mut bytes = 0;
    let stride = decoder.stride;
    // Each request has a fixed crop. Reuse both buffers across its timestamps.
    let mut rgb = Vec::with_capacity((crop.width * crop.height) as usize);
    let mut jpeg = Vec::new();
    for &requested_ms in &request.times_ms {
        ensure!(!cancelled(), "frame read cancelled");
        let options = CString::new(format!(
            "start={}.{:03},pause=yes,hr-seek=yes",
            requested_ms / 1000,
            requested_ms % 1000
        ))?;
        ensure!(decoder.begin(&path, &options), "cannot start frame decode");
        let now = Instant::now();
        let (pixels, mpv) = decoder.next_frame(now, now + Duration::from_secs(3), cancelled)?;
        let pts = mpv
            .get_property::<f64>("time-pos")
            .context("frame timestamp unavailable")?;
        ensure!(pts.is_finite() && pts >= 0.0, "invalid frame timestamp");
        let actual_ms = (pts * 1000.0).round() as u64;
        cropped_rgb(pixels, stride, crop, &mut rgb);
        if request.deduplicate {
            let hash = Sha256::digest(rgb.as_flattened());
            if let Some(index) = hashes.iter().position(|h| *h == hash) {
                duplicates.push(
                    json!({"requestedMs":requested_ms,"actualMs":actual_ms,"frameIndex":index}),
                );
                continue;
            }
            hashes.push(hash);
        }
        ensure!(!cancelled(), "frame read cancelled");
        jpeg.clear();
        JpegEncoder::new_with_quality(&mut jpeg, request.quality).encode(
            rgb.as_flattened(),
            crop.width,
            crop.height,
            image::ExtendedColorType::Rgb8,
        )?;
        bytes += jpeg.len();
        ensure!(bytes <= request.max_bytes, "frame byte budget exceeded");
        frames.push(json!({"requestedMs":requested_ms,"actualMs":actual_ms,"width":crop.width,"height":crop.height,
            "mimeType":"image/jpeg","data":BASE64_STANDARD.encode(&jpeg)}));
    }
    ensure!(!cancelled(), "frame read cancelled");
    Ok(json!({"frames":frames,"duplicates":duplicates,"bytes":bytes}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_replaces_previous_frame_and_skips_padding_and_alpha() {
        let pixels = (0..48).collect::<Vec<u8>>();
        let crop = Crop {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        };
        let mut rgb = vec![[255; 3]; 4];
        cropped_rgb(&pixels, 16, crop, &mut rgb);
        assert_eq!(
            rgb,
            [[22, 21, 20], [26, 25, 24], [38, 37, 36], [42, 41, 40]]
        );
    }

    #[test]
    fn crop_matches_scalar_pixels_for_padded_and_unaligned_rows() {
        let stride = 1984 * 4;
        let data = (0..stride * 4)
            .map(|i| (i ^ (i >> 7)) as u8)
            .collect::<Vec<_>>();
        let mut rgb = Vec::new();
        for width in [1920, 1, 15, 16, 17, 65, 1878] {
            let crop = Crop {
                x: 3,
                y: 1,
                width,
                height: 3,
            };
            cropped_rgb(&data, stride, crop, &mut rgb);
            assert_eq!(rgb.len(), 3 * width as usize);
            for (i, pixel) in rgb.iter().enumerate() {
                let pos = stride * (1 + i / width as usize) + 4 * (3 + i % width as usize);
                assert_eq!(*pixel, [data[pos + 2], data[pos + 1], data[pos]]);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires ffmpeg with -display_rotation"]
    fn rotated_movies_keep_orientation_on_paused_seeks_and_replacements() -> Result<()> {
        use std::process::Command;
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.mov");
        ensure!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=black:s=128x64:r=10:d=2,drawbox=w=64:h=64:color=white:t=fill",
                    "-c:v",
                    "mpeg4"
                ])
                .arg(&source)
                .status()?
                .success()
        );
        let mut decoder = Decoder::new(128, 128).unwrap();
        for angle in [90, 270, 180, 0, 90] {
            let movie = dir.path().join(format!("{angle}.mov"));
            ensure!(
                Command::new("ffmpeg")
                    .args([
                        "-v",
                        "error",
                        "-y",
                        "-display_rotation",
                        &angle.to_string(),
                        "-i"
                    ])
                    .arg(&source)
                    .args(["-c", "copy"])
                    .arg(&movie)
                    .status()?
                    .success()
            );
            let path = CString::new(movie.to_str().unwrap())?;
            for options in [c"start=0.2,pause=yes", c"start=1.3,pause=yes"] {
                assert!(decoder.begin(&path, options));
                let now = Instant::now();
                let (pixels, _) =
                    decoder.next_frame(now, now + Duration::from_secs(3), &|| false)?;
                let samples = [(44, 44), (84, 44), (44, 84), (84, 84)]
                    .map(|(x, y)| pixels[4 * (128 * y + x)] > 128);
                assert_eq!(
                    samples,
                    match angle {
                        90 => [false, false, true, true],
                        180 => [false, true, false, true],
                        270 => [true, true, false, false],
                        _ => [true, false, true, false],
                    },
                    "{angle} degrees at {options:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn validates_request_before_access() {
        for value in [
            json!({"timesMs":[]}),
            json!({"timesMs":[0,1,2,3,4,5,6,7,8]}),
            json!({"timesMs":[0],"width":2000}),
            json!({"timesMs":[0],"maxBytes":4194305}),
            json!({"timesMs":[0],"crop":{"x":u32::MAX,"y":0,"width":5,"height":10}}),
        ] {
            assert!(
                serde_json::from_value::<FrameRequest>(value)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let request = FrameRequest {
            times_ms: vec![0],
            ..Default::default()
        };
        assert!(
            read(Path::new("missing"), &request, &|| true)
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
    }

    #[test]
    fn reads_actual_pts_and_cropped_pixels_without_output_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.y4m");
        let mut video = b"YUV4MPEG2 W64 H48 F10:1 Ip A1:1 C420jpeg\n".to_vec();
        for i in 0..30 {
            video.extend_from_slice(b"FRAME\n");
            video.extend(std::iter::repeat_n(if i < 10 { 42 } else { 210 }, 64 * 48));
            video.extend(std::iter::repeat_n(128, 64 * 48 / 2));
        }
        std::fs::write(&path, video).unwrap();
        let mut request:FrameRequest=serde_json::from_value(json!({
            "timesMs":[200,1211,1700],"width":65,"height":49,"crop":{"x":8,"y":5,"width":35,"height":26}
        })).unwrap();
        let output = read(&path, &request, &|| false).unwrap();
        let frames = output["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(output["duplicates"][0]["frameIndex"], 1);
        let mut bytes = 0;
        for (i, frame) in frames.iter().enumerate() {
            let pts = frame["actualMs"].as_u64().unwrap();
            assert_eq!(pts % 100, 0);
            assert!(pts.abs_diff(request.times_ms[i]) < 101);
            let data = BASE64_STANDARD
                .decode(frame["data"].as_str().unwrap())
                .unwrap();
            bytes += data.len();
            let image = image::load_from_memory(&data).unwrap().into_rgb8();
            assert_eq!(image.dimensions(), (35, 26));
            assert_eq!(image.get_pixel(10, 10)[0] > 128, i == 1);
        }
        assert_eq!(output["bytes"], bytes);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        request.max_bytes = 1;
        assert!(
            read(&path, &request, &|| false)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
    }
}
