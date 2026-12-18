use crate::{Error, Kind, Metadata};
use reqwest::{blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::Read, time::Duration};

#[cfg(test)]
mod tests;

/// Display with an approved TMDB logo in About / Credits.
/// https://developer.themoviedb.org/docs/faq
pub const TMDB_ATTRIBUTION: &str =
    "This product uses the TMDB API but is not endorsed or certified by TMDB.";

const MAX_RESPONSE: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub metadata: Metadata,
    pub confidence: u8,
}

impl Candidate {
    pub fn reliable(&self) -> bool {
        self.confidence >= 85
    }
}

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn score(query: &str, hint: &Metadata, found: &Metadata) -> u8 {
    let exact = query == normalized(&found.title) || query == normalized(&found.original_title);
    match (exact, hint.year, found.year) {
        (false, _, _) => 35,
        (true, Some(year), Some(other)) if year != other => 55,
        (true, _, _) if hint.absolute_episode.is_some() => 75,
        (true, Some(_), Some(_)) => 100,
        (true, Some(_), None) => 80,
        (true, None, _) => 85,
    }
}

/// Blocking, credential-scoped client. Create and use on a background worker.
/// Intentionally does not implement Debug or Serialize.
pub struct TmdbClient {
    http: Client,
    credential: String,
    language: String,
    base: String,
}

impl TmdbClient {
    /// Accept a v3 API key, a raw read token, or a Bearer authorization value.
    pub fn new(credential: &str, language: &str) -> Result<Self, Error> {
        let credential = credential.trim();
        if credential.is_empty() || credential.chars().any(char::is_control) {
            return Err(Error::Unauthorized);
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .redirect(Policy::none())
            .build()
            .map_err(|_| Error::Offline)?;
        let language = language.trim().replace('_', "-");
        Ok(Self {
            http,
            credential: credential.into(),
            language: if language.is_empty() {
                "en-US".into()
            } else {
                language
            },
            base: "https://api.themoviedb.org/3".into(),
        })
    }

    fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value, Error> {
        let mut request = self.http.get(format!("{}/{path}", self.base)).query(params);
        let key = &self.credential;
        request = if key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit()) {
            request.query(&[("api_key", key)])
        } else {
            request.bearer_auth(key.strip_prefix("Bearer ").unwrap_or(key))
        };
        let response = request.send().map_err(|_| Error::Offline)?;
        match response.status().as_u16() {
            200 => (),
            401 | 403 => return Err(Error::Unauthorized),
            404 => return Err(Error::NotFound),
            429 => return Err(Error::RateLimited),
            code => return Err(Error::Http(code)),
        }
        let mut data = Vec::new();
        response
            .take((MAX_RESPONSE + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| Error::Offline)?;
        if data.len() > MAX_RESPONSE {
            return Err(Error::InvalidResponse);
        }
        serde_json::from_slice(&data).map_err(|_| Error::InvalidResponse)
    }

    pub fn test_connection(&self) -> Result<(), Error> {
        match self.get("authentication", &[])?["success"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err(Error::Unauthorized),
            None => Err(Error::InvalidResponse),
        }
    }

    /// Return candidates in descending confidence. Do not silently resolve ties,
    /// mismatched years, courses or absolute numbering.
    pub fn search(&self, hint: &Metadata) -> Result<Vec<Candidate>, Error> {
        let (endpoint, title) = match hint.kind {
            Kind::Course => return Ok(Vec::new()),
            Kind::Movie => ("search/movie", &hint.title),
            Kind::Episode => ("search/tv", &hint.series),
            Kind::Series if !hint.series.is_empty() => ("search/tv", &hint.series),
            Kind::Series => ("search/tv", &hint.title),
            Kind::Unknown => ("search/multi", &hint.title),
        };
        let query = normalized(title);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let body = self.get(endpoint, &[("query", title), ("language", &self.language)])?;
        let results = body["results"].as_array().ok_or(Error::InvalidResponse)?;
        let mut candidates = Vec::new();
        for entry in results {
            let kind = match endpoint {
                "search/movie" => Kind::Movie,
                "search/tv" => Kind::Series,
                _ => match entry["media_type"].as_str() {
                    Some("movie") => Kind::Movie,
                    Some("tv") => Kind::Series,
                    _ => continue,
                },
            };
            let Some(id) = entry["id"].as_u64().filter(|id| *id > 0) else {
                continue;
            };
            let metadata = record(entry, kind, id);
            if !metadata.title.is_empty() {
                candidates.push(Candidate {
                    confidence: score(&query, hint, &metadata),
                    metadata,
                });
            }
        }
        candidates.sort_by_key(|c| std::cmp::Reverse(c.confidence));
        if candidates.len() > 1 && candidates[0].confidence == candidates[1].confidence {
            for candidate in &mut candidates {
                candidate.confidence = candidate.confidence.min(70);
            }
        }
        Ok(candidates)
    }

    fn localized(&self, path: &str, kind: Kind, id: u64) -> Result<Metadata, Error> {
        let data = self.get(
            path,
            &[
                ("language", &self.language),
                ("append_to_response", "credits"),
            ],
        )?;
        if data["id"].as_u64().is_none() {
            return Err(Error::InvalidResponse);
        }
        let mut metadata = record(&data, kind, id);
        if metadata.overview.is_empty()
            && !self.language.eq_ignore_ascii_case("en")
            && !self.language.to_ascii_lowercase().starts_with("en-")
            && let Ok(english) = self.get(path, &[("language", "en-US")])
        {
            metadata.overview = string(&english, "overview");
        }
        Ok(metadata)
    }

    /// Explicit movie or series ID, with optional season and episode selection.
    /// Loading a show does not issue one request per season or episode.
    pub fn details(
        &self,
        kind: Kind,
        id: u64,
        season: Option<u32>,
        episode: Option<u32>,
    ) -> Result<Metadata, Error> {
        if id == 0 {
            return Err(Error::InvalidRequest);
        }
        match (kind, season, episode) {
            (Kind::Movie, None, None) => self.localized(&format!("movie/{id}"), Kind::Movie, id),
            (Kind::Series | Kind::Episode, None, None) => {
                self.localized(&format!("tv/{id}"), Kind::Series, id)
            }
            (Kind::Series | Kind::Episode, Some(s), None) => self.season(id, s),
            (Kind::Series | Kind::Episode, Some(s), Some(e)) => {
                let mut item = self.localized(
                    &format!("tv/{id}/season/{s}/episode/{e}"),
                    Kind::Episode,
                    id,
                )?;
                let show = self.localized(&format!("tv/{id}"), Kind::Series, id)?;
                item.season = Some(s);
                item.episode = Some(e);
                item.series = show.title;
                item.series_poster = show.poster.clone();
                item.series_backdrop = show.backdrop.clone();
                item.poster = show.poster;
                item.genres = show.genres;
                if item.backdrop.is_empty() {
                    item.backdrop = show.backdrop;
                }
                for actor in show.cast {
                    if !item.cast.contains(&actor) {
                        item.cast.push(actor);
                    }
                }
                Ok(item)
            }
            _ => Err(Error::InvalidRequest),
        }
    }

    pub fn season(&self, id: u64, season: u32) -> Result<Metadata, Error> {
        if id == 0 {
            return Err(Error::InvalidRequest);
        }
        let mut result = self.localized(&format!("tv/{id}/season/{season}"), Kind::Series, id)?;
        result.season = Some(season);
        Ok(result)
    }
}

fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().trim().into()
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64()?.try_into().ok()
}

fn names(values: &Value) -> Vec<String> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| string(v, "name"))
        .filter(|s| !s.is_empty())
        .collect()
}

fn artwork(value: &Value, size: &str) -> String {
    if let Some(file) = value.as_str().and_then(|s| s.strip_prefix('/'))
        && !file.is_empty()
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        format!("https://image.tmdb.org/t/p/{size}/{file}")
    } else {
        String::new()
    }
}

fn record(value: &Value, kind: Kind, id: u64) -> Metadata {
    let movie = kind == Kind::Movie;
    let collection = &value["belongs_to_collection"];
    let mut metadata = Metadata {
        kind,
        tmdb_id: Some(id),
        title: string(value, if movie { "title" } else { "name" }),
        original_title: string(
            value,
            if movie {
                "original_title"
            } else {
                "original_name"
            },
        ),
        overview: string(value, "overview"),
        year: ["release_date", "first_air_date", "air_date"]
            .into_iter()
            .find_map(|key| value[key].as_str()?.get(..4)?.parse().ok()),
        season: number(&value["season_number"]),
        episode: number(&value["episode_number"]),
        cast: names(&value["credits"]["cast"]),
        genres: names(&value["genres"]),
        poster: artwork(&value["poster_path"], "w500"),
        backdrop: if kind == Kind::Episode {
            artwork(&value["still_path"], "original")
        } else {
            artwork(&value["backdrop_path"], "w1280")
        },
        rating: value["vote_average"].as_f64(),
        runtime_minutes: number(&value["runtime"])
            .or_else(|| number(&value["episode_run_time"][0])),
        collection: string(collection, "name"),
        collection_id: collection["id"].as_u64(),
        ..Default::default()
    };
    if metadata.title.is_empty() {
        metadata.title.clone_from(&metadata.original_title);
    }
    if kind == Kind::Series {
        if metadata.season.is_none() {
            metadata.seasons = value["seasons"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| number(&s["season_number"]).is_some())
                .map(|s| record(s, Kind::Series, id))
                .collect();
        } else {
            metadata.episodes = value["episodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| number(&e["episode_number"]).is_some())
                .map(|e| record(e, Kind::Episode, id))
                .collect();
        }
    }
    metadata
}
