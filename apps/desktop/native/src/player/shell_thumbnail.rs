//! Desktop previews never start the application or consult playback preferences.
//! Explorer sends a bounded stream into its own AppContainer. Linux uses the
//! usual sandboxed file-descriptor broker even if playback has full access.
#[cfg(target_os = "linux")]
use super::frame_read::Decoder as Reader;
use super::frame_read::FrameMeta;
#[cfg(windows)]
use super::frame_read::SoftwareDecoder as Reader;
use anyhow::{Context, Result, ensure};
use openplayer_backend_mpv::SoftwareRotation;
use std::{
    ffi::CStr,
    time::{Duration, Instant},
};

#[cfg(windows)]
use openplayer_isolation::thumbnail::Frame;

#[cfg(target_os = "linux")]
pub(super) struct Frame {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

pub(super) fn sample(path: &CStr, edge: usize) -> Result<Frame> {
    ensure!((1..=1024).contains(&edge), "invalid thumbnail edge");
    let mut decoder = Reader::new(edge, edge).context("preview initialization failed")?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut best = None;
    for options in [
        c"start=12%,pause=yes,hr-seek=no",
        c"start=37%,pause=yes,hr-seek=yes",
        c"start=68%,pause=yes,hr-seek=yes",
    ] {
        if Instant::now() >= deadline || !decoder.begin(path, options) {
            break;
        }
        let Ok((data, meta, rotation)) = decoder.next_frame(Instant::now(), deadline, &|| false)
        else {
            break;
        };
        let (score, frame) = extract(data, meta, rotation, edge)?;
        if score >= 28 {
            return Ok(frame);
        }
        if best.as_ref().is_none_or(|(previous, _)| score > *previous) {
            best = Some((score, frame));
        }
    }
    best.map(|(_, frame)| frame).context("no video frame")
}

fn extract(
    data: &[u8],
    meta: FrameMeta,
    rotation: SoftwareRotation,
    edge: usize,
) -> Result<(usize, Frame)> {
    let stride = (edge * 4).next_multiple_of(64);
    ensure!(data.len() == stride * edge, "invalid preview buffer");
    // The decoder has already rotated the pixels. mpv reports padding in
    // the original orientation, and the worker may supply arbitrary values.
    let [l, r, t, b] = meta.margins.map(|v| v.clamp(0, edge as i64) as usize);
    let [left, right, top, bottom] = match rotation {
        SoftwareRotation::None => [l, r, t, b],
        SoftwareRotation::Clockwise => [b, t, l, r],
        SoftwareRotation::HalfTurn => [r, l, b, t],
        SoftwareRotation::CounterClockwise => [t, b, r, l],
    };
    ensure!(
        left + right < edge && top + bottom < edge,
        "invalid preview margins"
    );
    let width = edge - left - right;
    let height = edge - top - bottom;
    let mut pixels = Vec::with_capacity(width * height);
    let mut histogram = [0usize; 256];
    for row in data.chunks_exact(stride).skip(top).take(height) {
        for p in row[left * 4..(left + width) * 4].as_chunks::<4>().0 {
            histogram[(p[0] as usize + 2 * p[1] as usize + p[2] as usize) / 4] += 1;
            pixels.push([p[0], p[1], p[2], 255]);
        }
    }
    // Disregard small corner logos and borders when retrying dark titles.
    let mut seen = 0;
    let trim = pixels.len() / 12;
    let mut low = 0;
    let mut score = 0;
    for (tone, count) in histogram.into_iter().enumerate() {
        seen += count;
        if seen <= trim {
            low = tone + 1;
        }
        if seen >= pixels.len() - trim {
            score = tone - low;
            break;
        }
    }
    Ok((
        score,
        Frame {
            width,
            height,
            pixels,
        },
    ))
}

#[cfg(target_os = "linux")]
#[path = "shell_thumbnail/linux.rs"]
mod linux;

#[cfg(target_os = "linux")]
pub(super) fn linux_command(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Option<Result<()>> {
    match args.next()?.to_str()? {
        "--openplayer-thumbnail" => Some(generate(args)),
        "--openplayer-thumbnailer" => Some(linux::configure(args)),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn generate(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    use image::ImageEncoder;
    use openplayer_isolation::{AccessMode, configure_access};
    use std::{
        ffi::CString,
        fs::OpenOptions,
        io::Write,
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
        path::PathBuf,
    };

    configure_access(AccessMode::Sandbox)?;
    let input = PathBuf::from(args.next().context("missing input")?);
    let output = PathBuf::from(args.next().context("missing output")?);
    let edge = args
        .next()
        .and_then(|v| v.to_str()?.parse::<usize>().ok())
        .context("missing size")?;
    ensure!(
        args.next().is_none() && edge > 0,
        "expected input, output and size"
    );
    let meta = input.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() >= 128,
        "expected a regular local video"
    );
    let path = CString::new(input.as_os_str().as_bytes())?;
    let frame = sample(&path, edge.min(1024))?;
    let mut rgb = Vec::with_capacity(frame.pixels.len() * 3);
    for [b, g, r, _] in frame.pixels {
        rgb.extend_from_slice(&[r, g, b]);
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &rgb,
        frame.width as u32,
        frame.height as u32,
        image::ExtendedColorType::Rgb8,
    )?;
    // Some thumbnail managers hand us an empty reservation, others an
    // unused name. Never truncate an existing image, follow a link or write
    // to a pipe/device. Do not open the destination until encoding succeeds.
    let mut options = OpenOptions::new();
    options
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut file = match options.create_new(true).open(&output) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = output.symlink_metadata()?;
            ensure!(
                meta.is_file() && meta.len() == 0 && meta.nlink() == 1,
                "expected unused thumbnail destination"
            );
            let file = options.create_new(false).open(&output)?;
            let opened = file.metadata()?;
            ensure!(
                opened.dev() == meta.dev()
                    && opened.ino() == meta.ino()
                    && opened.len() == 0
                    && opened.nlink() == 1,
                "destination changed"
            );
            file
        }
        Err(error) => return Err(error.into()),
    };
    file.write_all(&png)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_respect_aligned_rows_and_upright_margins() {
        let data = [19u8; 15 * 64];
        for rotation in [
            SoftwareRotation::None,
            SoftwareRotation::Clockwise,
            SoftwareRotation::HalfTurn,
            SoftwareRotation::CounterClockwise,
        ] {
            let meta = FrameMeta {
                margins: [0, 0, 3, 4],
                ..Default::default()
            };
            let (score, frame) = extract(&data, meta, rotation, 15).unwrap();
            let landscape = matches!(
                rotation,
                SoftwareRotation::None | SoftwareRotation::HalfTurn
            );
            assert_eq!(
                (frame.width, frame.height),
                if landscape { (15, 8) } else { (8, 15) }
            );
            assert_eq!(score, 0);
            assert_eq!(frame.pixels, vec![[19, 19, 19, 255]; 120]);
        }
    }
    #[test]
    fn invalid_frame_dimensions_are_rejected() {
        let meta = FrameMeta {
            margins: [i64::MAX, i64::MAX, 0, 0],
            ..Default::default()
        };
        assert!(extract(&[0; 128], meta, SoftwareRotation::None, 2).is_err());
        assert!(extract(&[0; 127], FrameMeta::default(), SoftwareRotation::None, 2).is_err());
    }
}
