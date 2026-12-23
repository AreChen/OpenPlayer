//! Streaming Matroska RGBA input for FFmpeg. One cluster per submitted frame
//! gives a millisecond time base even when interpolation misses a deadline.
//! No temporary raw frame files and no constant-rate frame duplication.
use std::io::{self, Write};

fn size(n: usize) -> [u8; 4] {
    debug_assert!(n < 0x0fff_ffff);
    (0x1000_0000 | n as u32).to_be_bytes()
}
fn element(id: &[u8], payload: &[u8]) -> Vec<u8> {
    [id, &size(payload.len()), payload].concat()
}
fn number(id: &[u8], value: u32) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

pub(super) struct Matroska<W> {
    sink: W,
    frame_bytes: usize,
    last: Option<u64>,
}

impl<W: Write> Matroska<W> {
    pub fn new(mut sink: W, [width, height]: [u32; 2]) -> io::Result<Self> {
        let bytes = u64::from(width) * u64::from(height);
        if bytes == 0 || bytes > 32 * 1024 * 1024 {
            return Err(io::Error::other("Invalid video dimensions"));
        }
        let header = [
            element(&[0x42, 0x82], b"matroska"),
            number(&[0x42, 0x87], 4),
            number(&[0x42, 0x85], 2),
        ]
        .concat();
        sink.write_all(&element(&[0x1a, 0x45, 0xdf, 0xa3], &header))?;
        sink.write_all(&[
            0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ])?;
        let info = [
            number(&[0x2a, 0xd7, 0xb1], 1_000_000),
            element(&[0x4d, 0x80], b"OpenPlayer"),
            element(&[0x57, 0x41], b"OpenPlayer"),
        ]
        .concat();
        sink.write_all(&element(&[0x15, 0x49, 0xa9, 0x66], &info))?;
        let video = [
            number(&[0xb0], width),
            number(&[0xba], height),
            element(&[0x2e, 0xb5, 0x24], b"RGBA"),
        ]
        .concat();
        let track = [
            number(&[0xd7], 1),
            number(&[0x73, 0xc5], 1),
            number(&[0x83], 1),
            element(&[0x86], b"V_UNCOMPRESSED"),
            element(&[0xe0], &video),
        ]
        .concat();
        sink.write_all(&element(
            &[0x16, 0x54, 0xae, 0x6b],
            &element(&[0xae], &track),
        ))?;
        Ok(Self {
            sink,
            frame_bytes: bytes as usize * 4,
            last: None,
        })
    }

    pub fn frame(&mut self, ms: u64, rgba: &[u8]) -> io::Result<()> {
        if self.frame_bytes != rgba.len() || self.last.is_some_and(|t| ms <= t) {
            return Err(io::Error::other("Invalid video frame size or timestamp"));
        }
        let mut header = [0u8; 27];
        let mut w = header.as_mut_slice();
        w.write_all(&[0x1f, 0x43, 0xb6, 0x75])?;
        w.write_all(&size(19 + rgba.len()))?;
        w.write_all(&[0xe7, 0x88])?;
        w.write_all(&ms.to_be_bytes())?;
        w.write_all(&[0xa3])?;
        w.write_all(&size(4 + rgba.len()))?;
        w.write_all(&[0x81, 0, 0, 0x80])?;
        self.sink.write_all(&header)?;
        self.sink.write_all(rgba)?;
        self.last = Some(ms);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_mismatched_and_repeated_frames() -> io::Result<()> {
        let mut bytes = vec![];
        let mut stream = Matroska::new(&mut bytes, [2, 1])?;
        assert!(stream.frame(0, &[0; 4]).is_err());
        stream.frame(0, &[0; 8])?;
        stream.frame(17, &[1; 8])?;
        assert!(stream.frame(17, &[2; 8]).is_err());
        assert!(stream.frame(7, &[2; 8]).is_err());
        assert!(bytes.ends_with(&[1; 8]));
        Ok(())
    }
}
