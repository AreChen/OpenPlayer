//! Source-independent metadata extraction. Call blocking operations on a worker.
//! The caller owns source identity, field locks, caching and task cancellation.

mod artwork;
mod filename;
mod sidecar;
mod tmdb;

pub use artwork::{ArtworkCache, DEFAULT_DISK_BYTES, DEFAULT_MEMORY_BYTES, tmdb_image};
pub use filename::parse_filename;
use serde::{Deserialize, Serialize};
pub use sidecar::{parse_nfo, read_sidecars, read_sidecars_in};
pub use tmdb::{Candidate, TMDB_ATTRIBUTION, TmdbClient};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Unknown,
    Movie,
    Series,
    Episode,
    Course,
}

/// A sparse record. An episode's title is its own name, and series is the show
/// name. TMDB IDs always identify a movie or a show, never a season or episode.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub kind: Kind,
    pub title: String,
    pub original_title: String,
    pub series: String,
    pub year: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub absolute_episode: Option<u32>,
    pub overview: String,
    pub poster: String,
    pub backdrop: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub series_poster: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub series_backdrop: String,
    pub tmdb_id: Option<u64>,
    pub collection_id: Option<u64>,
    pub collection: String,
    pub cast: Vec<String>,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub runtime_minutes: Option<u32>,
    pub seasons: Vec<Metadata>,
    pub episodes: Vec<Metadata>,
}

impl Metadata {
    /// Fill in descending order of trust within a single source. Apply explicit
    /// locks (including deliberately empty values) outside of this merge.
    pub fn fill_missing(&mut self, fallback: &Self) {
        if self.kind == Kind::Unknown {
            self.kind = fallback.kind;
        }
        macro_rules! fill_empty {
            ($($field:ident),*) => {
                $(if self.$field.is_empty() {
                    self.$field.clone_from(&fallback.$field);
                })*
            }
        }
        fill_empty!(
            title,
            original_title,
            series,
            overview,
            poster,
            backdrop,
            series_poster,
            series_backdrop,
            collection,
            cast,
            genres,
            seasons,
            episodes
        );
        self.year = self.year.or(fallback.year);
        self.season = self.season.or(fallback.season);
        self.episode = self.episode.or(fallback.episode);
        self.absolute_episode = self.absolute_episode.or(fallback.absolute_episode);
        self.tmdb_id = self.tmdb_id.or(fallback.tmdb_id);
        self.collection_id = self.collection_id.or(fallback.collection_id);
        self.rating = self.rating.or(fallback.rating);
        self.runtime_minutes = self.runtime_minutes.or(fallback.runtime_minutes);
    }
}

/// Never retain transport errors, query strings, response bodies or XML input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidNfo,
    InvalidRequest,
    Unauthorized,
    Offline,
    NotFound,
    RateLimited,
    Http(u16),
    InvalidResponse,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidNfo => f.write_str("Invalid NFO metadata"),
            Self::InvalidRequest => f.write_str("Invalid TMDB request"),
            Self::Unauthorized => f.write_str("TMDB authentication failed"),
            Self::Offline => f.write_str("TMDB connection failed"),
            Self::NotFound => f.write_str("TMDB record unavailable"),
            Self::RateLimited => f.write_str("TMDB rate limit exceeded"),
            Self::Http(code) => write!(f, "TMDB HTTP {code}"),
            Self::InvalidResponse => f.write_str("Invalid TMDB response"),
        }
    }
}

impl std::error::Error for Error {}
