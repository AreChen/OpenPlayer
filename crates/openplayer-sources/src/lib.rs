//! Blocking source SDK. Run on host workers. One provider per connection and account.
//! Only project public metadata across the plugin boundary.

use serde::{Deserialize, Serialize};
use std::fmt;

mod discovery;
mod http;
mod jellyfin;
mod openlist;
mod planned;
pub use planned::planned_provider;
mod registration;
mod webdav;

pub use discovery::discover_jellyfin;
pub use http::endpoint;
pub use registration::Registration;

/// A fresh authenticated session scoped to one connection. Reconnect by
/// discarding the old provider and logging in again with the current secret.
pub fn login(connection: &Connection) -> Result<Box<dyn Provider>> {
    let http = http::Http::new(&connection.endpoint)?;
    match connection.protocol {
        Protocol::Jellyfin => Ok(Box::new(jellyfin::Jellyfin::login(http, connection)?)),
        Protocol::OpenList | Protocol::OpenListMedia => {
            Ok(Box::new(openlist::OpenList::login(http, connection)?))
        }
        Protocol::WebDav => Ok(Box::new(webdav::WebDav::login(http, connection)?)),
        Protocol::Plugin => Err(Error::Unsupported),
    }
}

pub const MAX_PAGE_SIZE: usize = 1000;

fn page_size(offset: usize, limit: usize) -> Result<()> {
    if !(1..=MAX_PAGE_SIZE).contains(&limit) || offset.checked_add(limit).is_none() {
        return Err(Error::InvalidInput);
    }
    Ok(())
}

pub use openplayer_plugin_sdk::SourceProtocol as Protocol;

/// Host-only login parameters. Never serialize or log these.
pub struct Connection {
    pub protocol: Protocol,
    pub endpoint: String,
    pub username: String,
    pub secret: String,
}

/// Ephemeral playback data. Headers apply only to the stream origin. Never persist,
/// log or expose the URL or headers to plugins, history or external assistants.
pub struct Stream {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub kind: String,
    pub overview: String,
    pub original_title: String,
    pub cast: Vec<String>,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub year: Option<u32>,
    pub duration_ms: Option<u64>,
    pub position_ms: u64,
    pub favorite: bool,
    pub watched: bool,
    pub has_poster: bool,
    pub primary_tag: String,
    pub backdrop_tag: String,
    pub series_id: String,
    pub season_id: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub series: String,
    pub tmdb_id: Option<u64>,
    pub modified: String,
    pub size: Option<u64>,
    pub subtitles: Vec<Subtitle>,
    pub chapters: Vec<Chapter>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subtitle {
    pub index: u32,
    pub language: String,
    pub title: String,
    pub external: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chapter {
    pub name: String,
    pub start_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Page {
    pub items: Vec<Item>,
    pub total: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    pub endpoint: String,
}

/// No response body, raw URL, user input or request error is included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    Unauthorized,
    Forbidden,
    Missing,
    Offline,
    Timeout,
    TooLarge,
    InvalidResponse,
    Unsupported,
    Http(u16),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "Invalid source address or parameters",
            Self::Unauthorized => "Source authentication required or expired",
            Self::Forbidden => "Source access denied",
            Self::Missing => "Source item not found",
            Self::Offline => "Cannot reach source",
            Self::Timeout => "Source request timed out",
            Self::TooLarge => "Source response too large",
            Self::InvalidResponse => "Invalid source response",
            Self::Unsupported => "Source operation unavailable",
            Self::Http(status) => return write!(f, "Source HTTP error {status}"),
        })
    }
}

impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub trait Provider: Send + Sync {
    fn is_active(&self) -> bool {
        true
    }
    fn test(&self) -> Result<()> {
        self.list("", 0, 1).map(|_| ())
    }
    /// Empty parent or "/" denotes the root. Offset is zero-based.
    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page>;
    /// Page through series and playable descendants. For Jellyfin, exactly
    /// "" or "/" scans the signed-in user's accessible media across libraries,
    /// while any other parent scopes the scan to that folder. Offsets are zero-based.
    fn list_recursive(&self, _parent: &str, _offset: usize, _limit: usize) -> Result<Page> {
        Err(Error::Unsupported)
    }
    fn search(&self, _query: &str, _offset: usize, _limit: usize) -> Result<Page> {
        Err(Error::Unsupported)
    }
    fn metadata(&self, id: &str) -> Result<Item>;
    fn poster(&self, _id: &str) -> Result<Vec<u8>> {
        Err(Error::Unsupported)
    }
    fn backdrop(&self, _id: &str) -> Result<Vec<u8>> {
        Err(Error::Unsupported)
    }
    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream>;
    fn start(&self, _id: &str, _position_ms: u64) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn progress(&self, _id: &str, _position_ms: u64, _paused: bool) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn stop(&self, _id: &str, _position_ms: u64) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn favorite(&self, _id: &str, _value: bool) -> Result<()> {
        Err(Error::Unsupported)
    }
}
