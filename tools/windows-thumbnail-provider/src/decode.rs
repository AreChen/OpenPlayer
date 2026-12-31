use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG},
        Graphics::Gdi::*,
        Media::MediaFoundation::*,
        System::Com::{
            IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
            StructuredStorage::{PROPVARIANT, PropVariantToInt64},
        },
    },
    core::{GUID, Interface, Result},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
const MAX_PIXELS: usize = 4096 * 2160;
const RETRY_BUDGET: Duration = Duration::from_millis(600);

struct Session;
impl Drop for Session {
    fn drop(&mut self) {
        // Balanced with successful startup, after all media objects are released.
        unsafe {
            let _ = MFShutdown();
        }
    }
}

fn validate(stream: &IStream) -> Result<u64> {
    let mut stat = STATSTG::default();
    let mut header = [0u8; 16];
    let mut count = 0;
    // No paths, playlist URLs or seek through an entire file to find a frame.
    unsafe {
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        if !(128..=openplayer_isolation::thumbnail::MAX_SIZE).contains(&stat.cbSize) {
            return Err(E_INVALIDARG.into());
        }
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        stream
            .Read(header.as_mut_ptr().cast(), 16, Some(&mut count))
            .ok()?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
    }
    if count != 16 || !is_video_header(&header) {
        return Err(E_INVALIDARG.into());
    }
    Ok(stat.cbSize)
}

fn is_video_header(bytes: &[u8; 16]) -> bool {
    matches!(
        &bytes[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"
    ) || bytes.starts_with(b"\x1a\x45\xdf\xa3") // EBML
}

pub(super) fn thumbnail(stream: &IStream, edge: u32) -> Result<HBITMAP> {
    let bytes = validate(stream)?;
    // The common case stays in the Windows decoder. On systems missing
    // the required codec, reuse the player's sandboxed software decoder.
    match system_frame(stream, edge) {
        Ok(frame) => frame.bitmap(),
        Err(_) => isolated_frame(stream, bytes, edge)?.bitmap(),
    }
}

fn isolated_frame(stream: &IStream, bytes: u64, edge: u32) -> Result<Frame> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::{Win32::System::LibraryLoader::*, core::PCWSTR};
    let mut name = vec![0u16; 32768];
    let mut module = Default::default();
    // SAFETY: the address is inside this live COM server. It stays loaded
    // for this call, and FROM_ADDRESS treats the parameter as an address.
    let n = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(isolated_frame as *const () as *const u16),
            &mut module,
        )?;
        GetModuleFileNameW(Some(module), &mut name) as usize
    };
    if n == 0 || n >= name.len() {
        return Err(E_FAIL.into());
    }
    let path = PathBuf::from(OsString::from_wide(&name[..n]));
    let dir = path.parent().ok_or(E_FAIL)?;
    if dir
        .file_name()
        .is_none_or(|s| !s.eq_ignore_ascii_case("thumbnails"))
    {
        return Err(E_FAIL.into());
    }
    let root = dir.parent().ok_or(E_FAIL)?;
    let frame =
        openplayer_isolation::thumbnail::capture(root, bytes, edge as usize, |offset, buffer| {
            let mut n = 0;
            // SAFETY: a synchronous bounded read on the calling COM apartment,
            // with no caller-provided name, URL or path sent to the worker.
            unsafe {
                stream.Seek(offset as i64, STREAM_SEEK_SET, None).is_ok()
                    && stream
                        .Read(
                            buffer.as_mut_ptr().cast(),
                            buffer.len() as u32,
                            Some(&mut n),
                        )
                        .is_ok()
                    && n as usize == buffer.len()
            }
        })
        .map_err(|_| E_FAIL)?;
    Ok(Frame {
        width: frame.width,
        height: frame.height,
        pixels: frame.pixels,
    })
}

fn system_frame(stream: &IStream, edge: u32) -> Result<Frame> {
    let start = Instant::now();
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)? };
    let _session = Session;
    let reader = unsafe {
        let input = MFCreateMFByteStreamOnStream(stream)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or(E_FAIL)?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromByteStream(&input, &attrs)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        reader
    };
    let native = unsafe { reader.GetNativeMediaType(VIDEO, 0)? };
    let (width, height) = dimensions(unsafe { native.GetUINT64(&MF_MT_FRAME_SIZE)? })?;
    let rotation = unsafe { native.GetUINT32(&MF_MT_VIDEO_ROTATION) }.unwrap_or(0);
    let aspect = unsafe { native.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO) }.unwrap_or(0);
    let duration = unsafe {
        let output = MFCreateMediaType()?;
        output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(VIDEO, None, &output)?;
        // Decoder hints are optional. Avoid filling a playback queue for
        // one still image, especially at 4K or on high-core-count machines.
        if let Ok(ex) = reader.cast::<IMFSourceReaderEx>() {
            let mut transform = None;
            let mut category = GUID::zeroed();
            if ex
                .GetTransformForStream(VIDEO, 0, Some(&mut category), &mut transform)
                .is_ok()
                && category == MFT_CATEGORY_VIDEO_DECODER
                && let Some(transform) = transform
                && let Ok(attrs) = transform.GetAttributes()
            {
                let _ = attrs.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, 2);
                if width * height > 1920 * 1088 {
                    let _ = attrs.SetUINT32(&CODECAPI_AVDecVideoThumbnailGenerationMode, 1);
                }
            }
        }
        reader
            .GetPresentationAttribute(SOURCE, &MF_PD_DURATION)
            .and_then(|value| PropVariantToInt64(&value))
            .unwrap_or(0)
    };
    let mut best = None;
    let mut best_score = 0;
    for percent in [12, 37, 68] {
        let seek = duration > 0
            && unsafe {
                reader.SetCurrentPosition(
                    &GUID::zeroed(),
                    &PROPVARIANT::from(duration / 100 * percent),
                )
            }
            .is_ok();
        if !seek && percent != 12 {
            break;
        }
        match read_frame(&reader, edge as usize, rotation, aspect) {
            Ok(frame) => {
                let score = frame.score();
                if best.is_none() || score > best_score {
                    best = Some(frame);
                    best_score = score;
                }
            }
            Err(err) if best.is_none() => return Err(err),
            Err(_) => break,
        }
        if best_score >= 28 || !seek || start.elapsed() > RETRY_BUDGET {
            break;
        }
    }
    best.ok_or_else(|| E_FAIL.into())
}

fn dimensions(size: u64) -> Result<(usize, usize)> {
    let (w, h) = ((size >> 32) as usize, size as u32 as usize);
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h > MAX_PIXELS {
        return Err(E_INVALIDARG.into());
    }
    Ok((w, h))
}

fn read_frame(reader: &IMFSourceReader, edge: usize, rotation: u32, aspect: u64) -> Result<Frame> {
    // Some sources report a stream tick or format change before the sample.
    for _ in 0..6 {
        let mut flags = 0;
        let mut sample = None;
        unsafe { reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))? };
        if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
            break;
        }
        let Some(sample) = sample else { continue };
        // Recheck the negotiated format on each sample, including midstream changes.
        let (w, h, offset, stride, required, buffer) = unsafe {
            let ty = reader.GetCurrentMediaType(VIDEO)?;
            if ty.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_RGB32 {
                return Err(E_FAIL.into());
            }
            let (w, h) = dimensions(ty.GetUINT64(&MF_MT_FRAME_SIZE)?)?;
            let stride = ty
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|s| s as i32)
                .unwrap_or(-((w * 4) as i32));
            if stride.unsigned_abs() < w as u32 * 4 || stride.unsigned_abs() > 8192 * 4 {
                return Err(E_FAIL.into());
            }
            let required = stride.unsigned_abs() as usize * h;
            // H.264 often pads 1080 rows to 1088. Crop to display pixels
            // while keeping the negotiated row pitch.
            let mut area = MFVideoArea::default();
            let bytes = std::slice::from_raw_parts_mut(
                (&raw mut area).cast::<u8>(),
                size_of::<MFVideoArea>(),
            );
            let (w, h, offset) = if ty
                .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
                .is_ok()
            {
                aperture(w, h, stride, area)?
            } else {
                (w, h, 0)
            };
            if sample.GetTotalLength()? as usize > required + 4096 {
                return Err(E_FAIL.into());
            }
            let buffer = sample.ConvertToContiguousBuffer()?;
            (w, h, offset, stride, required, buffer)
        };
        let mut ptr = null_mut();
        let mut length = 0;
        // SAFETY: BGRX bytes are borrowed only during the lock. Bounds above
        // limit the required length to 256 MiB, including row padding.
        unsafe {
            buffer.Lock(&mut ptr, None, Some(&mut length))?;
            let frame = if !ptr.is_null() && required <= length as usize {
                let bytes = std::slice::from_raw_parts(ptr, required);
                Ok(scale(
                    &bytes[offset..],
                    w,
                    h,
                    stride,
                    edge,
                    rotation,
                    aspect,
                ))
            } else {
                Err(E_FAIL.into())
            };
            buffer.Unlock()?;
            return frame;
        }
    }
    Err(E_FAIL.into())
}

fn aperture(w: usize, h: usize, stride: i32, area: MFVideoArea) -> Result<(usize, usize, usize)> {
    let (x, y) = (area.OffsetX.value, area.OffsetY.value);
    let (cw, ch) = (area.Area.cx, area.Area.cy);
    if x < 0
        || y < 0
        || cw <= 0
        || ch <= 0
        || cw as usize + x as usize > w
        || ch as usize + y as usize > h
    {
        return Err(E_FAIL.into());
    }
    let first = if stride < 0 {
        h - ch as usize - y as usize
    } else {
        y as usize
    };
    let offset = first * stride.unsigned_abs() as usize + x as usize * 4;
    Ok((cw as usize, ch as usize, offset))
}

struct Frame {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

impl Frame {
    // Ignore small logos and thin letterboxing when detecting blank frames.
    fn score(&self) -> u8 {
        let mut histogram = [0usize; 256];
        for [b, g, r, _] in &self.pixels {
            histogram[(*b as usize + 2 * *g as usize + *r as usize) / 4] += 1;
        }
        let mut count = 0;
        let mut lo = 0;
        let margin = self.pixels.len() / 12;
        for (i, hits) in histogram.into_iter().enumerate() {
            count += hits;
            if count <= margin {
                lo = i + 1;
            }
            if count >= self.pixels.len() - margin {
                return (i - lo) as u8;
            }
        }
        0
    }

    fn bitmap(self) -> Result<HBITMAP> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.width as i32,
                biHeight: -(self.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        // SAFETY: CreateDIBSection allocates width * height packed 32-bit pixels.
        unsafe {
            let dib = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            std::ptr::copy_nonoverlapping(self.pixels.as_ptr(), bits.cast(), self.pixels.len());
            Ok(dib)
        }
    }
}

fn scale(
    bytes: &[u8],
    w: usize,
    h: usize,
    stride: i32,
    edge: usize,
    rotation: u32,
    aspect: u64,
) -> Frame {
    let (a, b) = ((aspect >> 32) as u32, aspect as u32);
    let ratio = (a as f64 / b as f64).clamp(0.125, 8.0);
    let display_w = if a > 0 && b > 0 {
        w as f64 * ratio
    } else {
        w as f64
    };
    let factor = (edge as f64 / display_w.max(h as f64)).min(1.0);
    let dw = (display_w * factor).round().max(1.0) as usize;
    let dh = (h as f64 * factor).round().max(1.0) as usize;
    let (width, height) = if matches!(rotation, 90 | 270) {
        (dh, dw)
    } else {
        (dw, dh)
    };
    let mut pixels = vec![[0; 4]; width * height];
    // Average four taps per output pixel, skipping full-size image copies.
    let row = |y: usize| if stride < 0 { h - 1 - y } else { y } * stride.unsigned_abs() as usize;
    for y in 0..dh {
        let y1 = row((4 * y + 1) * h / (4 * dh));
        let y2 = row((4 * y + 3) * h / (4 * dh));
        for x in 0..dw {
            let x1 = ((4 * x + 1) * w / (4 * dw)) * 4;
            let x2 = ((4 * x + 3) * w / (4 * dw)) * 4;
            let i = match rotation {
                90 => x * dh + dh - 1 - y,
                180 => pixels.len() - 1 - (y * dw + x),
                270 => (dw - 1 - x) * dh + y,
                _ => y * dw + x,
            };
            let channel = |c: usize| {
                ((bytes[y1 + x1 + c] as u16
                    + bytes[y1 + x2 + c] as u16
                    + bytes[y2 + x1 + c] as u16
                    + bytes[y2 + x2 + c] as u16
                    + 2)
                    / 4) as u8
            };
            pixels[i] = [channel(0), channel(1), channel(2), 255];
        }
    }
    Frame {
        width,
        height,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_padded_flip_rotation_and_aspect() {
        let colors = [1u8, 2, 3, 0, 4, 5, 6, 0].map(|v| [v, 0, 0, 0]);
        for (degrees, expected) in [
            (0, [1, 2, 3, 4, 5, 6]),
            (90, [4, 1, 5, 2, 6, 3]),
            (180, [6, 5, 4, 3, 2, 1]),
            (270, [3, 6, 2, 5, 1, 4]),
        ] {
            let f = scale(colors.as_flattened(), 3, 2, 16, 256, degrees, 0);
            assert_eq!(f.pixels.iter().map(|p| p[0]).collect::<Vec<_>>(), expected);
            assert!(f.pixels.iter().all(|p| p[3] == 255));
        }
        let f = scale(colors.as_flattened(), 3, 2, -16, 256, 0, (2 << 32) | 1);
        assert_eq!((f.width, f.height), (6, 2));
        assert_eq!(f.pixels[0][0], 4);
    }

    #[test]
    fn checks_size_and_crops_coded_rows() {
        assert!(dimensions((3840 << 32) | 2160).is_ok());
        assert!(dimensions((7680 << 32) | 4320).is_err());
        assert!(dimensions(u64::MAX).is_err());
        assert!(dimensions(0).is_err());
        let mut area = MFVideoArea::default();
        area.Area.cx = 1920;
        area.Area.cy = 1080;
        assert_eq!(
            aperture(1920, 1088, -7680, area).unwrap(),
            (1920, 1080, 8 * 7680)
        );
        area.OffsetY.value = 9;
        assert!(aperture(1920, 1088, 7680, area).is_err());
        area.OffsetY.value = -1;
        assert!(aperture(1920, 1088, 7680, area).is_err());
    }

    #[test]
    fn ignores_small_titles_and_flat_scenes() {
        let mut frame = Frame {
            width: 10,
            height: 10,
            pixels: vec![[0; 4]; 100],
        };
        frame.pixels[0] = [255; 4];
        assert_eq!(frame.score(), 0);
        frame.pixels[..30].fill([155; 4]);
        assert_eq!(frame.score(), 155);
    }
}
