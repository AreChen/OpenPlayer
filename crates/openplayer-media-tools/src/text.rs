use crate::{Document, Error, MAX_PACKET, MAX_TEXT, Result, check};
use std::{fs::File, io::Read};

pub(crate) fn parse(
    mut file: File,
    doc: &mut Document,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 32768];
    loop {
        check(cancelled)?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() > MAX_TEXT {
            doc.warn("subtitle file truncated at byte limit");
            bytes.truncate(MAX_TEXT);
            break;
        }
    }
    let raw = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        });
        if !bytes.len().is_multiple_of(2) {
            doc.warn("truncated UTF-16");
        }
        char::decode_utf16(units)
            .map(|c| {
                c.unwrap_or_else(|_| {
                    doc.warn("invalid UTF-16");
                    char::REPLACEMENT_CHARACTER
                })
            })
            .collect()
    } else {
        String::from_utf8(bytes).unwrap_or_else(|err| {
            doc.warn("invalid UTF-8");
            String::from_utf8_lossy(err.as_bytes()).into_owned()
        })
    };
    let raw = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let ass = matches!(doc.track.format.as_str(), "ass" | "ssa");
    let mut lines = raw.lines().enumerate();
    let mut events = false;
    let mut fields = (1, 2, 9);
    while let Some((i, line)) = lines.next() {
        if i % 128 == 0 {
            check(cancelled)?;
        }
        let line = line.trim();
        if line.len() > MAX_PACKET {
            return Err(Error::Limit);
        }
        if line.is_empty() {
            continue;
        }
        if ass {
            if line.starts_with('[') {
                events = line.eq_ignore_ascii_case("[events]");
            }
            if let Some((key, row)) = line.split_once(':') {
                if events && key.eq_ignore_ascii_case("Format") {
                    let cols: Vec<_> = row.split(',').take(64).map(str::trim).collect();
                    let index = |name: &str| {
                        cols.iter()
                            .position(|s| s.eq_ignore_ascii_case(name))
                            .ok_or(Error::Invalid)
                    };
                    fields = (index("Start")?, index("End")?, index("Text")?);
                } else if key.eq_ignore_ascii_case("Dialogue") {
                    let (start, end, text) = fields;
                    let values: Vec<_> = row.splitn(text + 1, ',').collect();
                    let time = |i| values.get(i).and_then(|s: &&str| timestamp(s));
                    if let (Some(a), Some(b), Some(body)) =
                        (time(start), time(end), values.get(text))
                    {
                        doc.add(a, b, plain(body, true))?;
                    } else {
                        doc.warn("invalid ASS dialogue");
                    }
                }
            }
            continue;
        }
        if doc.track.format == "vtt"
            && (line.starts_with("WEBVTT")
                || line.starts_with("NOTE ")
                || matches!(line, "NOTE" | "STYLE" | "REGION"))
        {
            for (j, row) in lines.by_ref() {
                if row.trim().is_empty() {
                    break;
                }
                if j % 128 == 0 {
                    check(cancelled)?;
                }
            }
            continue;
        }
        // SRT sequence numbers and VTT cue identifiers precede the timing line.
        let timing = if line.contains("-->") {
            line
        } else {
            lines.next().map(|(_, l)| l).unwrap_or_default()
        };
        let times = timing
            .split_once("-->")
            .and_then(|(a, b)| Some((timestamp(a)?, timestamp(b.split_whitespace().next()?)?)));
        let mut body = String::new();
        for (j, row) in lines.by_ref() {
            if j % 128 == 0 {
                check(cancelled)?;
            }
            if row.trim().is_empty() {
                break;
            }
            if body.len() + row.len() + 1 > MAX_PACKET {
                return Err(Error::Limit);
            }
            body.push_str(row);
            body.push('\n');
        }
        if let Some((start, end)) = times
            && !body.trim().is_empty()
        {
            doc.add(start, end, plain(&body, false))?;
        } else {
            doc.warn("invalid subtitle cue");
        }
    }
    Ok(())
}

fn timestamp(raw: &str) -> Option<u64> {
    let (whole, frac) = raw.trim().split_once(['.', ','])?;
    if frac.is_empty() || frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let millis =
        frac[..frac.len().min(3)].parse::<u64>().ok()? * 10u64.pow(3 - frac.len().min(3) as u32);
    let mut parts = whole.rsplit(':');
    let sec = parts.next()?.parse::<u64>().ok()?;
    let min = parts.next()?.parse::<u64>().ok()?;
    let hour = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if sec >= 60 || min >= 60 || parts.next().is_some() {
        return None;
    }
    hour.checked_mul(3600000)?
        .checked_add(min * 60000 + sec * 1000 + millis)
}

/// Strip styling without treating arbitrary subtitle text as markup.
pub(crate) fn plain(raw: &str, ass: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut drawing = false;
    while !rest.is_empty() {
        if ass && rest.starts_with('{') {
            let Some((tag, tail)) = rest.split_once('}') else {
                out.push_str(rest);
                break;
            };
            for cmd in tag.split('\\') {
                if let Some(n) = cmd
                    .strip_prefix('p')
                    .and_then(|s| s.chars().next())
                    .and_then(|c| c.to_digit(10))
                {
                    drawing = n != 0;
                }
            }
            rest = tail;
            continue;
        }
        if !ass && rest.starts_with('<') {
            let Some((tag, tail)) = rest.split_once('>') else {
                out.push_str(rest);
                break;
            };
            let name = tag[1..]
                .trim_start_matches('/')
                .split([' ', '.', '/'])
                .next()
                .unwrap_or("");
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "b" | "i" | "u" | "s" | "font" | "v" | "c" | "lang" | "ruby" | "rt" | "br"
            ) || timestamp(&tag[1..]).is_some()
            {
                if name.eq_ignore_ascii_case("br") {
                    out.push('\n');
                }
                rest = tail;
                continue;
            }
            out.push_str(tag);
            out.push('>');
            rest = tail;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        if !drawing {
            out.push(ch);
        }
        rest = &rest[ch.len_utf8()..];
    }
    if ass {
        out.trim()
            .replace("\\N", "\n")
            .replace("\\n", "\n")
            .replace("\\h", " ")
    } else {
        out.trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&nbsp;", " ")
            .replace("&amp;", "&")
    }
}
