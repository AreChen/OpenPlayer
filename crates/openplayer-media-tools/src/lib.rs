//! Offline subtitle access. The host must authorize the local media file and
//! its directory before calling, and drop cached documents on revocation,
//! replacement of the media, or entry into a private session. No subprocess,
//! player state, network requests, or persistent caches are involved.
mod matroska;
mod mp4;
mod reader;
mod text;

use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

use reader::Reader;

const MAX_CUES: usize = 100_000;
const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_PACKET: usize = 128 * 1024;
const MAX_TRACKS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Io,
    Invalid,
    Unsupported,
    TrackNotFound,
    Limit,
    BadQuery,
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            Self::Invalid
        } else {
            Self::Io
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "subtitle operation cancelled",
            Self::Io => "cannot read local media or subtitles",
            Self::Invalid => "invalid or truncated subtitle data",
            Self::Unsupported => "unsupported subtitle codec or container layout",
            Self::TrackNotFound => "subtitle track not found",
            Self::Limit => "subtitle resource limit exceeded",
            Self::BadQuery => "invalid subtitle page or time range",
        })
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub format: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub embedded: bool,
    pub supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Select cues overlapping [start_ms, end_ms), then apply offset and limit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Query {
    pub offset: usize,
    pub limit: usize,
    pub search: Option<String>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}
impl Default for Query {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 100,
            search: None,
            start_ms: None,
            end_ms: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub track: Track,
    pub cues: Vec<Cue>,
    /// Whether the source could be fully extracted, independent of pagination.
    pub complete: bool,
    pub next_offset: Option<usize>,
    /// Number of matching cues across all pages.
    pub total: usize,
    /// Total UTF-8 bytes of the matching plain text, across all pages.
    pub text_bytes: usize,
    pub warning: Option<String>,
}

#[derive(Debug)]
pub struct Document {
    track: Track,
    cues: Vec<Cue>,
    text_bytes: usize,
    warning: Option<String>,
}

impl Document {
    fn warn(&mut self, warning: &str) {
        self.warning.get_or_insert_with(|| warning.to_owned());
    }

    fn add(&mut self, start_ms: u64, end_ms: u64, text: String) -> Result<()> {
        if end_ms < start_ms {
            self.warn("invalid cue timing");
            return Ok(());
        }
        if text.is_empty() {
            return Ok(());
        }
        if self.cues.len() >= MAX_CUES
            || text.len() > MAX_PACKET
            || self.text_bytes + text.len() > MAX_TEXT
        {
            return Err(Error::Limit);
        }
        self.text_bytes += text.len();
        self.cues.push(Cue {
            start_ms,
            end_ms,
            text,
        });
        Ok(())
    }

    pub fn page(&self, query: &Query) -> Result<Page> {
        self.page_with_cancel(query, &|| false)
    }

    pub fn page_with_cancel(&self, query: &Query, cancelled: &dyn Fn() -> bool) -> Result<Page> {
        check(cancelled)?;
        if !(1..=500).contains(&query.limit)
            || query.search.as_ref().is_some_and(|s| s.len() > 1024)
            || query.start_ms.unwrap_or(0) >= query.end_ms.unwrap_or(u64::MAX)
        {
            return Err(Error::BadQuery);
        }
        let search = query.search.as_deref().unwrap_or_default().to_lowercase();
        let mut cues = Vec::new();
        let mut total = 0;
        let mut text_bytes = 0;
        let mut page_bytes = 0;
        let mut full = false;
        for (i, cue) in self.cues.iter().enumerate() {
            if i % 128 == 0 {
                check(cancelled)?;
            }
            if query.start_ms.is_some_and(|s| cue.end_ms <= s)
                || query.end_ms.is_some_and(|e| cue.start_ms >= e)
                || (!search.is_empty() && !cue.text.to_lowercase().contains(&search))
            {
                continue;
            }
            if total >= query.offset && !full {
                page_bytes += cue.text.len();
                full = cues.len() == query.limit || page_bytes > 256 * 1024;
                if !full {
                    cues.push(cue.clone());
                }
            }
            total += 1;
            text_bytes += cue.text.len();
        }
        let next = query.offset.saturating_add(cues.len());
        Ok(Page {
            track: self.track.clone(),
            cues,
            complete: self.warning.is_none(),
            next_offset: (next < total).then_some(next),
            total,
            text_bytes,
            warning: self.warning.clone(),
        })
    }
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn open_local(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(Error::Io);
        }
    }
    if !metadata.is_file() {
        return Err(Error::Io);
    }
    Ok(file)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn sidecar(path: &Path, language: Option<String>) -> Option<Track> {
    let format = extension(path);
    if !matches!(format.as_str(), "srt" | "vtt" | "ass" | "ssa") {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_owned();
    Some(Track {
        id: format!("sidecar:{name}"),
        title: Some(name),
        format,
        language,
        embedded: false,
        supported: true,
    })
}

fn sidecars(media: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<(Track, PathBuf)>> {
    if let Some(track) = sidecar(media, None) {
        return Ok(vec![(track, media.to_owned())]);
    }
    let Some(base) = media.file_stem().and_then(|s| s.to_str()) else {
        return Ok(vec![]);
    };
    let dir = media
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tracks = Vec::new();
    for (i, entry) in fs::read_dir(dir)?.enumerate() {
        if i >= 100_000 {
            return Err(Error::Limit);
        }
        if i % 128 == 0 {
            check(cancelled)?;
        }
        let entry = entry?;
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(suffix) = stem.strip_prefix(base) else {
            continue;
        };
        // Match the desktop browser's accepted sidecar separators.
        if !suffix.is_empty() && !suffix.starts_with(['.', '-', '_']) {
            continue;
        }
        let lang = suffix
            .strip_prefix(['.', '-', '_'])
            .and_then(|s| s.split('.').next())
            .map(str::to_owned);
        if let Some(track) = sidecar(&path, lang)
            && entry.file_type()?.is_file()
        {
            if tracks.len() >= MAX_TRACKS {
                return Err(Error::Limit);
            }
            tracks.push((track, path));
        }
    }
    tracks.sort_by_cached_key(|(track, path)| {
        (
            path.file_stem() != media.file_stem(),
            track.id.to_ascii_lowercase(),
        )
    });
    Ok(tracks)
}

/// List matching sibling text files followed by embedded tracks. An empty
/// list means no recognized tracks. Unsupported codecs remain visible.
pub fn discover(media: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<Track>> {
    check(cancelled)?;
    let file = open_local(media)?;
    let mut tracks: Vec<_> = sidecars(media, cancelled)?
        .into_iter()
        .map(|(track, _)| track)
        .collect();
    let mut reader = Reader::new(file, cancelled)?;
    let embedded = match extension(media).as_str() {
        "mkv" | "mka" | "webm" => matroska::tracks(&mut reader),
        "mp4" | "m4v" | "mov" | "m4a" => mp4::tracks(&mut reader),
        _ => Ok(vec![]),
    };
    match embedded {
        Ok(items) => tracks.extend(items),
        Err(Error::Invalid | Error::Unsupported) if !tracks.is_empty() => (),
        Err(err) => return Err(err),
    }
    check(cancelled)?;
    Ok(tracks)
}

/// Never interpret the caller's track id as a path. Re-resolve it against
/// current siblings or the selected container's own track table.
pub fn extract(media: &Path, track_id: &str, cancelled: &dyn Fn() -> bool) -> Result<Document> {
    check(cancelled)?;
    let file = open_local(media)?;
    let mut reader = Reader::new(file, cancelled)?;
    let ext = extension(media);
    let (track, sidecar) = if track_id.starts_with("sidecar:") {
        let (track, path) = sidecars(media, cancelled)?
            .into_iter()
            .find(|(t, _)| t.id == track_id)
            .ok_or(Error::TrackNotFound)?;
        (track, Some(path))
    } else {
        let tracks = match ext.as_str() {
            "mkv" | "mka" | "webm" => matroska::tracks(&mut reader)?,
            "mp4" | "m4v" | "mov" | "m4a" => mp4::tracks(&mut reader)?,
            _ => return Err(Error::TrackNotFound),
        };
        (
            tracks
                .into_iter()
                .find(|t| t.id == track_id)
                .ok_or(Error::TrackNotFound)?,
            None,
        )
    };
    if !track.supported {
        return Err(Error::Unsupported);
    }
    let mut doc = Document {
        track,
        cues: Vec::new(),
        text_bytes: 0,
        warning: None,
    };
    let result = if let Some(path) = sidecar {
        text::parse(open_local(&path)?, &mut doc, cancelled)
    } else if doc.track.id.starts_with("mkv:") {
        matroska::extract(&mut reader, &mut doc)
    } else {
        mp4::extract(&mut reader, &mut doc)
    };
    match result {
        Err(err @ (Error::Limit | Error::Invalid)) if !doc.cues.is_empty() => {
            doc.warn(&err.to_string())
        }
        Err(err) => return Err(err),
        Ok(()) => (),
    }
    check(cancelled)?;
    doc.cues.sort_by_key(|c| c.start_ms);
    if doc.cues.is_empty() {
        doc.warn("no readable subtitle cues");
    }
    Ok(doc)
}
