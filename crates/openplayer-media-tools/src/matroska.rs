//! Minimal EBML traversal. Read the block header for each stream, but only
//! materialize the chosen track's payload. Skip attachments, video and audio.
use crate::{Document, Error, MAX_PACKET, MAX_TRACKS, Result, Track, reader::Reader, text::plain};

const SEGMENT: u64 = 0x18538067;
const CLUSTER: u64 = 0x1F43B675;
const TRACKS: u64 = 0x1654AE6B;
const INFO: u64 = 0x1549A966;

#[derive(Clone, Copy)]
struct Element {
    id: u64,
    start: u64,
    end: u64,
    unknown: bool,
}

impl Element {
    fn number(self, r: &mut Reader) -> Result<u64> {
        r.uint(self.start, self.end, (self.end - self.start) as usize)
    }
    fn string(self, r: &mut Reader) -> Result<String> {
        let bytes = r.bytes(self.start, self.end, 4096)?;
        Ok(String::from_utf8_lossy(&bytes)
            .trim_end_matches('\0')
            .to_owned())
    }
}

fn vint(r: &mut Reader, p: &mut u64, end: u64, id: bool) -> Result<(u64, bool)> {
    let first = r.uint(*p, end, 1)? as u8;
    let extra = first.leading_zeros() as usize;
    if extra >= 8 || (id && extra > 3) {
        return Err(Error::Invalid);
    }
    *p += 1;
    let head = if id { first } else { first & (0x7f >> extra) };
    let mut value = head as u64;
    if extra != 0 {
        value = (value << (extra * 8)) | r.uint(*p, end, extra)?;
        *p += extra as u64;
    }
    Ok((value, value == (1u64 << (7 * (extra + 1))) - 1))
}

fn next(r: &mut Reader, p: &mut u64, end: u64) -> Result<Option<Element>> {
    if *p == end {
        return Ok(None);
    }
    r.tick()?;
    let (id, _) = vint(r, p, end, true)?;
    let (len, unknown) = vint(r, p, end, false)?;
    let start = *p;
    if unknown {
        if !matches!(id, CLUSTER | SEGMENT) {
            return Err(Error::Invalid);
        }
        *p = end;
    } else {
        if len > end - start {
            return Err(Error::Invalid);
        }
        *p = start + len;
    }
    Ok(Some(Element {
        id,
        start,
        end: *p,
        unknown,
    }))
}

fn segment(r: &mut Reader) -> Result<Element> {
    let mut p = 0;
    while let Some(el) = next(r, &mut p, r.end)? {
        if el.id == SEGMENT {
            return Ok(el);
        }
    }
    Err(Error::Invalid)
}

pub fn tracks(r: &mut Reader) -> Result<Vec<Track>> {
    let seg = segment(r)?;
    let mut p = seg.start;
    let mut tracks = Vec::new();
    while let Some(el) = next(r, &mut p, seg.end)? {
        if el.id != TRACKS {
            continue;
        }
        let mut pos = el.start;
        while let Some(entry) = next(r, &mut pos, el.end)? {
            if entry.id != 0xae {
                continue;
            }
            let mut num = 0;
            let mut kind = 0;
            let mut codec = String::new();
            let mut language = None;
            let mut title = None;
            let mut encoded = false;
            let mut field = entry.start;
            while let Some(item) = next(r, &mut field, entry.end)? {
                match item.id {
                    0xd7 => num = item.number(r)?,
                    0x83 => kind = item.number(r)?,
                    0x86 => codec = item.string(r)?,
                    0x22b59c | 0x22b59d => language = Some(item.string(r)?),
                    0x536e => title = Some(item.string(r)?),
                    0x6d80 => encoded = true, // encrypted or compressed
                    _ => (),
                }
            }
            if kind != 17 {
                continue;
            }
            if num == 0 {
                return Err(Error::Invalid);
            }
            if tracks.len() >= MAX_TRACKS {
                return Err(Error::Limit);
            }
            let supported = !encoded
                && matches!(
                    codec.as_str(),
                    "S_TEXT/UTF8"
                        | "S_TEXT/ASS"
                        | "S_TEXT/SSA"
                        | "S_TEXT/WEBVTT"
                        | "D_WEBVTT/SUBTITLES"
                        | "D_WEBVTT/CAPTIONS"
                );
            tracks.push(Track {
                id: format!("mkv:{num}"),
                format: codec,
                language,
                title,
                embedded: true,
                supported,
            });
        }
        return Ok(tracks);
    }
    Err(Error::Invalid)
}

pub fn extract(r: &mut Reader, doc: &mut Document) -> Result<()> {
    let number = doc
        .track
        .id
        .strip_prefix("mkv:")
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or(Error::Invalid)?;
    let seg = segment(r)?;
    let mut p = seg.start;
    let mut scale = 1_000_000;
    while let Some(el) = next(r, &mut p, seg.end)? {
        match el.id {
            INFO => {
                let mut field = el.start;
                while let Some(item) = next(r, &mut field, el.end)? {
                    if item.id == 0x2ad7b1 {
                        scale = item.number(r)?;
                        if scale == 0 {
                            return Err(Error::Invalid);
                        }
                    }
                }
            }
            CLUSTER => {
                let mut time = None;
                let mut pos = el.start;
                while pos < el.end {
                    let before = pos;
                    let item = next(r, &mut pos, el.end)?.ok_or(Error::Invalid)?;
                    if el.unknown
                        && matches!(
                            item.id,
                            CLUSTER
                                | TRACKS
                                | INFO
                                | 0x1c53bb6b
                                | 0x1254c367
                                | 0x114d9b74
                                | 0x1941a469
                                | 0x1043a770
                        )
                    {
                        p = before;
                        break;
                    }
                    match item.id {
                        0xe7 => time = Some(item.number(r)?),
                        0xa3 | 0xa0 => {
                            block(r, item, number, time.ok_or(Error::Invalid)?, scale, doc)?
                        }
                        _ => (),
                    }
                }
            }
            _ => (),
        }
    }
    Ok(())
}

fn block(
    r: &mut Reader,
    group: Element,
    number: u64,
    time: u64,
    scale: u64,
    doc: &mut Document,
) -> Result<()> {
    let mut data = group;
    let mut duration = None;
    if group.id == 0xa0 {
        let mut p = group.start;
        while let Some(item) = next(r, &mut p, group.end)? {
            match item.id {
                0xa1 => data = item,
                0x9b => duration = Some(item.number(r)?),
                _ => (),
            }
        }
        if data.id != 0xa1 {
            return Err(Error::Invalid);
        }
    }
    let mut pos = data.start;
    if vint(r, &mut pos, data.end, false)?.0 != number {
        return Ok(());
    }
    let delta = r.uint(pos, data.end, 2)? as i16;
    let flags = r.uint(pos + 2, data.end, 1)?;
    if flags & 6 != 0 {
        return Err(Error::Unsupported);
    } // laced text
    let ticks = time
        .checked_add_signed(delta as i64)
        .ok_or(Error::Invalid)?;
    let ms =
        |v: u64| u64::try_from(v as u128 * scale as u128 / 1_000_000).map_err(|_| Error::Invalid);
    let start = ms(ticks)?;
    let end = if let Some(d) = duration {
        ms(ticks.checked_add(d).ok_or(Error::Invalid)?)?
    } else {
        doc.warn("missing subtitle duration");
        start
    };
    let bytes = r.bytes(pos + 3, data.end, MAX_PACKET)?;
    let raw = std::str::from_utf8(&bytes).map_err(|_| Error::Invalid)?;
    let text = match doc.track.format.as_str() {
        "S_TEXT/ASS" | "S_TEXT/SSA" => {
            plain(raw.splitn(9, ',').nth(8).ok_or(Error::Invalid)?, true)
        }
        "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => {
            plain(raw.splitn(3, '\n').nth(2).ok_or(Error::Invalid)?, false)
        }
        _ => plain(raw, false),
    };
    doc.add(start, end, text)
}
