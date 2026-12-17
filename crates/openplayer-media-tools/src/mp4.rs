//! ISO BMFF timed text. Walk the selected track's sample tables only, with
//! every payload constrained to a local mdat. Never resolve a data reference.
use crate::{
    Document, Error, MAX_CUES, MAX_PACKET, MAX_TRACKS, Result, Track, reader::Reader, text::plain,
};

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    start: u64,
    end: u64,
}
impl Atom {
    fn next(r: &mut Reader, p: &mut u64, end: u64) -> Result<Option<Self>> {
        if *p == end {
            return Ok(None);
        }
        r.tick()?;
        let mut header = [0; 8];
        r.read(*p, end, &mut header)?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        let (len, header_len) = match size {
            0 => (end - *p, 8),
            1 => (r.uint(*p + 8, end, 8)?, 16),
            _ => (size, 8),
        };
        if len < header_len || len > end - *p {
            return Err(Error::Invalid);
        }
        let start = *p + header_len;
        *p += len;
        Ok(Some(Self {
            kind: header[4..].try_into().unwrap(),
            start,
            end: *p,
        }))
    }
    fn find(self, r: &mut Reader, kind: &[u8; 4]) -> Result<Option<Self>> {
        let mut p = self.start;
        while let Some(atom) = Self::next(r, &mut p, self.end)? {
            if atom.kind == *kind {
                return Ok(Some(atom));
            }
        }
        Ok(None)
    }
    fn child(self, r: &mut Reader, kind: &[u8; 4]) -> Result<Self> {
        self.find(r, kind)?.ok_or(Error::Invalid)
    }
    fn word(self, r: &mut Reader, offset: u64) -> Result<u64> {
        r.uint(self.start + offset, self.end, 4)
    }
    fn version(self, r: &mut Reader) -> Result<u64> {
        match r.uint(self.start, self.end, 1)? {
            v @ (0 | 1) => Ok(v),
            _ => Err(Error::Unsupported),
        }
    }
    fn timed_field(self, r: &mut Reader) -> Result<u64> {
        let offset = 12 + 8 * self.version(r)?;
        let value = self.word(r, offset)?;
        if value == 0 {
            return Err(Error::Invalid);
        }
        Ok(value)
    }
    fn count(self, r: &mut Reader, offset: u64) -> Result<u64> {
        let count = self.word(r, offset)?;
        if count > MAX_CUES as u64 * 3 {
            return Err(Error::Limit);
        }
        Ok(count)
    }
}

fn movie(r: &mut Reader) -> Result<Atom> {
    Atom {
        kind: *b"root",
        start: 0,
        end: r.end,
    }
    .child(r, b"moov")
}

fn table(r: &mut Reader, mdia: Atom) -> Result<Atom> {
    mdia.child(r, b"minf")?.child(r, b"stbl")
}

pub fn tracks(r: &mut Reader) -> Result<Vec<Track>> {
    let moov = movie(r)?;
    let fragmented = moov.find(r, b"mvex")?.is_some();
    let mut p = moov.start;
    let mut tracks = Vec::new();
    while let Some(trak) = Atom::next(r, &mut p, moov.end)? {
        if trak.kind != *b"trak" {
            continue;
        }
        let mdia = trak.child(r, b"mdia")?;
        let handler = mdia.child(r, b"hdlr")?;
        let kind = (handler.word(r, 8)? as u32).to_be_bytes();
        if !matches!(&kind, b"text" | b"sbtl" | b"subt" | b"clcp") {
            continue;
        }
        if tracks.len() >= MAX_TRACKS {
            return Err(Error::Limit);
        }
        let id = trak.child(r, b"tkhd")?.timed_field(r)?;
        let mdhd = mdia.child(r, b"mdhd")?;
        let off = mdhd.start + 20 + 12 * mdhd.version(r)?;
        let lang = r.uint(off, mdhd.end, 2)?;
        let code: String = [10, 5, 0]
            .map(|shift| (((lang >> shift) & 31) as u8 + 96) as char)
            .iter()
            .collect();
        let language = code.chars().all(|c| c.is_ascii_lowercase()).then_some(code);
        let title = if handler.end > handler.start + 24 {
            let bytes = r.bytes(handler.start + 24, handler.end, 4096)?;
            Some(
                String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\0')
                    .to_owned(),
            )
        } else {
            None
        };
        let stsd = table(r, mdia)?.child(r, b"stsd")?;
        let mut entry = stsd.start + 8;
        let codec = Atom::next(r, &mut entry, stsd.end)?
            .ok_or(Error::Invalid)?
            .kind;
        let supported =
            !fragmented && matches!(&codec, b"tx3g" | b"text" | b"wvtt") && stsd.word(r, 4)? == 1;
        tracks.push(Track {
            id: format!("mp4:{id}"),
            format: String::from_utf8_lossy(&codec).to_string(),
            language,
            title,
            embedded: true,
            supported,
        });
    }
    Ok(tracks)
}

// Leading empty edits shift the first sample. A single normal-rate media edit
// can then trim the samples. Do not pretend to support splices or looping.
fn edit(r: &mut Reader, moov: Atom, trak: Atom, scale: u64) -> Result<(i128, Option<i128>)> {
    let Some(edts) = trak.find(r, b"edts")? else {
        return Ok((0, None));
    };
    let Some(elst) = edts.find(r, b"elst")? else {
        return Ok((0, None));
    };
    let movie_scale = moov.child(r, b"mvhd")?.timed_field(r)?;
    let width = (4 + 4 * elst.version(r)?) as usize;
    let mut pos = elst.start + 8;
    let mut shift = 0;
    let mut end = None;
    let mut has_media = false;
    for _ in 0..elst.count(r, 4)? {
        r.tick()?;
        let duration = r.uint(pos, elst.end, width)? as i128 * scale as i128 / movie_scale as i128;
        pos += width as u64;
        let value = r.uint(pos, elst.end, width)?;
        let time = if width == 4 {
            value as i32 as i64
        } else {
            value as i64
        };
        pos += width as u64;
        if has_media || r.uint(pos, elst.end, 4)? != 0x10000 {
            return Err(Error::Unsupported);
        }
        pos += 4;
        if time == -1 {
            shift += duration;
        } else if time >= 0 {
            if duration > 0 {
                end = Some(shift + duration);
            }
            shift -= time as i128;
            has_media = true;
        } else {
            return Err(Error::Invalid);
        }
    }
    Ok((shift, end))
}

fn timing(r: &mut Reader, runs: Atom, count: usize, signed: bool) -> Result<Vec<i64>> {
    let mut result = Vec::with_capacity(count);
    for i in 0..runs.count(r, 4)? {
        r.tick()?;
        let n = runs.word(r, 8 + i * 8)? as usize;
        let value = runs.word(r, 12 + i * 8)?;
        if result.len() + n > count {
            return Err(Error::Invalid);
        }
        result.resize(
            result.len() + n,
            if signed {
                value as i32 as i64
            } else {
                value as i64
            },
        );
    }
    if result.len() != count {
        return Err(Error::Invalid);
    }
    Ok(result)
}

fn sample_text(
    r: &mut Reader,
    pos: u64,
    end: u64,
    doc: &mut Document,
    start_ms: u64,
    end_ms: u64,
) -> Result<()> {
    if pos == end {
        return Ok(());
    }
    if end - pos > MAX_PACKET as u64 {
        return Err(Error::Limit);
    }
    if doc.track.format == "wvtt" {
        let mut p = pos;
        while let Some(item) = Atom::next(r, &mut p, end)? {
            if item.kind == *b"vttc" {
                let body = item.child(r, b"payl")?;
                let bytes = r.bytes(body.start, body.end, MAX_PACKET)?;
                let raw = std::str::from_utf8(&bytes).map_err(|_| Error::Invalid)?;
                doc.add(start_ms, end_ms, plain(raw, false))?;
            }
        }
    } else {
        let n = r.uint(pos, end, 2)?;
        if n > end - pos - 2 {
            return Err(Error::Invalid);
        }
        let bytes = r.bytes(pos + 2, pos + 2 + n, MAX_PACKET)?;
        let raw = std::str::from_utf8(&bytes).map_err(|_| Error::Invalid)?;
        doc.add(
            start_ms,
            end_ms,
            plain(raw.trim_start_matches('\u{feff}'), false),
        )?;
    }
    Ok(())
}

pub fn extract(r: &mut Reader, doc: &mut Document) -> Result<()> {
    let moov = movie(r)?;
    let mut p = 0;
    let mut data = Vec::new();
    while let Some(atom) = Atom::next(r, &mut p, r.end)? {
        if atom.kind == *b"mdat" {
            if data.len() >= 65_536 {
                return Err(Error::Limit);
            }
            data.push(atom);
        }
    }
    p = moov.start;
    let trak = loop {
        let trak = Atom::next(r, &mut p, moov.end)?.ok_or(Error::TrackNotFound)?;
        if trak.kind == *b"trak"
            && format!("mp4:{}", trak.child(r, b"tkhd")?.timed_field(r)?) == doc.track.id
        {
            break trak;
        }
    };
    let mdia = trak.child(r, b"mdia")?;
    let scale = mdia.child(r, b"mdhd")?.timed_field(r)?;
    let (shift, stop) = edit(r, moov, trak, scale)?;
    let stbl = table(r, mdia)?;
    let sizes = stbl.child(r, b"stsz")?;
    let fixed = sizes.word(r, 4)?;
    let count = sizes.count(r, 8)? as usize;
    let stts = stbl.child(r, b"stts")?;
    let duration = timing(r, stts, count, false)?;
    let composition = if let Some(ctts) = stbl.find(r, b"ctts")? {
        let signed = ctts.version(r)? == 1;
        timing(r, ctts, count, signed)?
    } else {
        vec![0; count]
    };
    let stsc = stbl.child(r, b"stsc")?;
    let (offsets, width) = if let Some(stco) = stbl.find(r, b"stco")? {
        (stco, 4)
    } else {
        (stbl.child(r, b"co64")?, 8)
    };
    let chunks = offsets.count(r, 4)?;
    let mut runs = Vec::new();
    let mut previous = 0;
    for i in 0..stsc.count(r, 4)? {
        r.tick()?;
        let first = stsc.word(r, 8 + i * 12)?;
        let n = stsc.word(r, 12 + i * 12)?;
        if first <= previous || first > chunks || n == 0 || (previous == 0 && first != 1) {
            return Err(Error::Invalid);
        }
        if stsc.word(r, 16 + i * 12)? != 1 {
            return Err(Error::Unsupported);
        }
        previous = first;
        runs.push((first, n));
    }
    let mut index = 0;
    let mut ticks = shift;
    let mut runs = runs.into_iter().peekable();
    let to_ms =
        |v: i128| u64::try_from(v.max(0) * 1000 / scale as i128).map_err(|_| Error::Invalid);
    while let Some((first, n)) = runs.next() {
        let last = runs.peek().map_or(chunks + 1, |run| run.0);
        for chunk in first..last {
            let mut pos = r.uint(
                offsets.start + 8 + (chunk - 1) * width,
                offsets.end,
                width as usize,
            )?;
            let boundary = data.partition_point(|atom| atom.end <= pos);
            let mdat = data
                .get(boundary)
                .filter(|atom| atom.start <= pos)
                .ok_or(Error::Invalid)?;
            for _ in 0..n {
                r.tick()?;
                if index >= count {
                    return Err(Error::Invalid);
                }
                let size = if fixed == 0 {
                    sizes.word(r, 12 + index as u64 * 4)?
                } else {
                    fixed
                };
                if size > mdat.end - pos {
                    return Err(Error::Invalid);
                }
                let start = ticks + composition[index] as i128;
                let end = (start + duration[index] as i128).min(stop.unwrap_or(i128::MAX));
                if end > 0 && end >= start {
                    sample_text(r, pos, pos + size, doc, to_ms(start)?, to_ms(end)?)?;
                }
                ticks += duration[index] as i128;
                pos += size;
                index += 1;
            }
        }
    }
    if index != count {
        return Err(Error::Invalid);
    }
    Ok(())
}
