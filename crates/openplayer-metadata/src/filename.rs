use crate::{Kind, Metadata};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! pattern {
    ($literal:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($literal).unwrap());
        &*RE
    }};
}

fn number(value: &str) -> Option<u32> {
    if let Ok(n) = value.parse() {
        return Some(n);
    }
    let mut total = 0;
    let mut digit = None;
    for c in value.chars() {
        match c {
            '十' | '百' | '千' => {
                let multiplier = match c {
                    '十' => 10,
                    '百' => 100,
                    _ => 1000,
                };
                total += digit.take().unwrap_or(1) * multiplier;
            }
            '两' => digit = Some(2),
            _ => digit = Some("零一二三四五六七八九".chars().position(|d| d == c)? as u32),
        }
    }
    Some(total + digit.unwrap_or_default())
}

fn clean(value: &str) -> String {
    value
        .trim_matches(|c: char| c.is_whitespace() || "-–—([])【】_.".contains(c))
        .replace(['.', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn name_and_year(value: &str) -> (String, Option<u32>) {
    // Keep numeric titles like "1917" or "2001 A Space Odyssey".
    if let Some(found) = pattern!(r"(?:18[89]|19[0-9]|20[0-9])[0-9]")
        .find_iter(value)
        .filter(|m| {
            let prefix = &value[..m.start()];
            !prefix.ends_with(|c: char| c.is_ascii_alphanumeric())
                && !value[m.end()..].starts_with(|c: char| c.is_ascii_alphanumeric())
                && !clean(prefix).is_empty()
        })
        .last()
    {
        return (clean(&value[..found.start()]), number(found.as_str()));
    }
    (clean(value), None)
}

pub(super) fn season_directory(dir: &str) -> Option<u32> {
    if pattern!(r"(?i)^(?:specials?|特别篇|特別篇|番外篇?|ova|oad)$").is_match(dir) {
        return Some(0);
    }
    pattern!(r"(?i)^(?:s(?:eason)?[ ._-]*|第)([0-9零一二两三四五六七八九十百]{1,4})季?$")
        .captures(dir)
        .and_then(|c| number(&c[1]))
}

/// Parse a local path or a source-relative filename without accessing storage.
/// Absolute numbering is kept separate until a season mapping is available.
pub fn parse_filename(path: &str) -> Metadata {
    let mut parts = path.split(['/', '\\']).rev();
    let leaf = parts.next().unwrap_or_default();
    let parent = parts.next().unwrap_or_default();
    let dir_season = season_directory(parent);
    let show = if dir_season.is_some() {
        parts.next().unwrap_or_default()
    } else {
        parent
    };
    let stem = leaf.rsplit_once('.').map_or(leaf, |(stem, ext)| {
        if pattern!(
            r"(?i)^(mkv|mp4|avi|mov|m4v|ts|m2ts|wmv|flv|iso|webm|mpg|mpeg|rmvb|vob|og[gv])$"
        )
        .is_match(ext)
        {
            stem
        } else {
            leaf
        }
    });
    let stem = pattern!(r"^(?:\[[^0-9\]][^\]]*\]|【[^0-9】][^】]*】)\s*(\[?[^0-9\s\[])")
        .replace(stem, "$1");
    let stem = pattern!(r"(?i)(?:^|[\s._\[\(-])(?:480[pi]|720[pi]|1080[pi]|2160p|4320p|4k|8k|web[ ._-]?(?:dl|rip)|blu[ ._-]?ray|bdrip|remux|hdtv|[hx]\.?26[45]|hevc|dvdrip|hdr(?:10)?\+?|aac|dts)\b.*$")
        .replace(&stem, "");
    let value = stem.trim();
    let mut info = Metadata::default();
    let explicit = pattern!(r"(?i)(?:s(?:eason)?[ ._-]*|第)([0-9零一二两三四五六七八九十百]{1,4})(?:季)?[ ._-]*(?:e(?:p(?:isode)?)?|第)[ ._-]*([0-9零一二两三四五六七八九十百千]{1,5})[集话話期]?")
        .captures(value)
        .or_else(|| pattern!(r"(?i)\b([0-9]{1,2})x([0-9]{1,4})\b").captures(value));
    let marker = if let Some(c) = explicit {
        info.season = number(&c[1]);
        info.episode = number(&c[2]);
        c.get(0)
    } else if let Some(c) = pattern!(r"第[ ._-]*([0-9零一二两三四五六七八九十百千]{1,5})[课課讲講章节節]")
        .captures(value).or_else(|| pattern!(r"(?i)\b(?:lesson|lecture|chapter|class)[ ._-]*([0-9]{1,5})\b").captures(value))
    {
        info.kind = Kind::Course;
        info.episode = number(&c[1]);
        c.get(0)
    } else if let Some(c) = pattern!(r"(?i)(?:\b(?:specials?|sp|ova|oad)|特别篇|特別篇|番外篇?)[ ._-]*([0-9零一二两三四五六七八九十百]{1,4})?")
        .captures(value)
        .filter(|c| !value[c.get(0).unwrap().end()..].starts_with(|d: char| d.is_ascii_alphabetic()))
    {
        info.season = Some(0);
        info.episode = c.get(1).and_then(|m| number(m.as_str()));
        c.get(0)
    } else if let Some(c) = pattern!(r"第([0-9零一二两三四五六七八九十百千]{1,5})[集话話期]").captures(value)
        .or_else(|| pattern!(r"(?i)\b(?:episode|ep|e)[ ._-]*([0-9]{1,5})").captures(value)) {
        info.episode = number(&c[1]);
        c.get(0)
    } else {
        let numbered = pattern!(r"(?i)(?:^|\[|【|[ ]+-[ ]*)([0-9]{1,4})(?:v[0-9])?(?:\]|】|\b)")
            .captures(value)
            .filter(|c| {
                let n = number(&c[1]).unwrap_or_default();
                !(1880..=2099).contains(&n) &&
                    (dir_season.is_some() || c[0] != c[1] || (c[0] == *value && c[1].len() <= 3 && !show.is_empty()))
            });
        if let Some(c) = numbered {
            if dir_season.is_some() {
                info.episode = number(&c[1]);
            } else {
                info.absolute_episode = number(&c[1]);
            }
            c.get(0)
        } else {
            None
        }
    };
    if let Some(marker) = marker {
        if info.kind != Kind::Course {
            info.kind = Kind::Episode;
        }
        info.season = info.season.or(dir_season);
        let (prefix, year) = name_and_year(&value[..marker.start()]);
        let (directory, directory_year) = name_and_year(show);
        info.series = if prefix.is_empty() { directory } else { prefix };
        info.year = year.or(directory_year);
        info.title = clean(&value[marker.end()..]);
        if info.title.is_empty() {
            info.title = clean(marker.as_str());
        }
    } else if dir_season.is_some() {
        info.kind = Kind::Episode;
        info.season = dir_season;
        (info.series, info.year) = name_and_year(show);
        info.title = clean(value);
    } else {
        (info.title, info.year) = name_and_year(value);
        if info.year.is_some() {
            info.kind = Kind::Movie;
        }
    }
    if info.title.is_empty() {
        info.title = leaf.to_owned();
    }
    info
}
