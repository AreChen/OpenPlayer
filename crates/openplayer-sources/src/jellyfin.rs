use super::{
    Chapter, Connection, Error, Item, Page, Provider, Result, Stream, Subtitle,
    http::{self, Http, number, segment, string},
    page_size,
};
use flate2::read::MultiGzDecoder;
use reqwest::{
    Method,
    blocking::RequestBuilder,
    header::{ACCEPT_ENCODING, CONTENT_ENCODING},
};
use serde_json::{Value, json};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    sync::Mutex,
};
use url::Url;

const TICKS_PER_MS: u64 = 10_000;

enum Listing<'a> {
    Children(&'a str),
    Search(&'a str),
    Recursive(&'a str),
}

/// Only Items pages opt into compression. Limit both the original response
/// and the combined output of all gzip members before parsing the JSON.
fn items_json(request: RequestBuilder) -> Result<Value> {
    let response = http::send(request.header(ACCEPT_ENCODING, "gzip"))?;
    let mut encodings = response.headers().get_all(CONTENT_ENCODING).iter();
    let gzip = match (encodings.next(), encodings.next()) {
        (None, _) => false,
        (Some(value), None) if value.as_bytes().eq_ignore_ascii_case(b"identity") => false,
        (Some(value), None) if value.as_bytes().eq_ignore_ascii_case(b"gzip") => true,
        _ => return Err(Error::InvalidResponse),
    };
    let bytes = http::read(response, http::MAX_RESPONSE)?;
    let payload = if gzip {
        let mut decoded = Vec::new();
        MultiGzDecoder::new(bytes.as_slice())
            .take(http::MAX_RESPONSE + 1)
            .read_to_end(&mut decoded)
            .map_err(|_| Error::InvalidResponse)?;
        if decoded.len() as u64 > http::MAX_RESPONSE {
            return Err(Error::TooLarge);
        }
        decoded
    } else {
        bytes
    };
    serde_json::from_slice(&payload).map_err(|_| Error::InvalidResponse)
}

pub struct Jellyfin {
    http: Http,
    user: String,
    // The host has a single decoder. Only the current playback needs session state.
    playback: Mutex<Option<Playback>>,
}

struct Playback {
    id: String,
    session: String,
    source: String,
    transcode: bool,
}

impl Jellyfin {
    pub fn login(mut http: Http, conn: &Connection) -> Result<Self> {
        let mut device = DefaultHasher::new();
        std::env::var_os("COMPUTERNAME")
            .or_else(|| std::env::var_os("HOSTNAME"))
            .hash(&mut device);
        conn.username.hash(&mut device);
        http.base.hash(&mut device);
        let client = format!(
            r#"MediaBrowser Client="OpenPlayer", Device="Desktop", DeviceId="op-{:016x}", Version="{}""#,
            device.finish(),
            env!("CARGO_PKG_VERSION")
        );
        http.authorize(&client)?;
        let response = http::json(http.post(
            "Users/AuthenticateByName",
            json!({
                "Username": conn.username, "Pw": conn.secret,
            }),
        )?)?;
        let user = segment(string(&response["User"]["Id"]))
            .map_err(|_| Error::InvalidResponse)?
            .to_owned();
        let token = string(&response["AccessToken"]);
        if token.is_empty()
            || !token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c))
        {
            return Err(Error::InvalidResponse);
        }
        http.authorize(&format!(r#"{client}, Token="{token}""#))?;
        Ok(Self {
            http,
            user,
            playback: Mutex::new(None),
        })
    }

    fn user_url(&self, path: &str) -> Result<Url> {
        let mut url = self.http.url(path)?;
        url.query_pairs_mut().append_pair("userId", &self.user);
        Ok(url)
    }

    fn items(&self, listing: Listing<'_>, offset: usize, limit: usize) -> Result<Page> {
        page_size(offset, limit)?;
        let root = matches!(listing, Listing::Children("" | "/"));
        let mut url = self.user_url(if root { "UserViews" } else { "Items" })?;
        if !root {
            let mut params = url.query_pairs_mut();
            params
                .append_pair("startIndex", &offset.to_string())
                .append_pair("limit", &limit.to_string())
                .append_pair(
                    "fields",
                    "Overview,ProviderIds,DateCreated,People,Genres,OriginalTitle",
                )
                .append_pair("enableUserData", "true");
            match listing {
                Listing::Children(parent) => {
                    params
                        .append_pair("sortBy", "SortName")
                        .append_pair("parentId", segment(parent)?);
                }
                Listing::Search(term) => {
                    params
                        .append_pair("sortBy", "SortName")
                        .append_pair("searchTerm", term)
                        .append_pair("recursive", "true");
                }
                Listing::Recursive(parent) => {
                    // Only explicit account roots may omit the parent filter.
                    // Jellyfin also interprets an empty GUID as no parent.
                    if !matches!(parent, "" | "/") {
                        let id = segment(parent.trim())?;
                        if matches!(
                            id.trim_matches(['{', '}', '(', ')']),
                            "00000000000000000000000000000000"
                                | "00000000-0000-0000-0000-000000000000"
                        ) {
                            return Err(Error::InvalidInput);
                        }
                        params.append_pair("parentId", id);
                    }
                    params
                        .append_pair("recursive", "true")
                        .append_pair(
                            "includeItemTypes",
                            "Series,Movie,Episode,Video,MusicVideo,Trailer",
                        )
                        // Missing episodes are virtual placeholders. They still
                        // have names and IDs but no playback source.
                        .append_pair("excludeLocationTypes", "Virtual")
                        .append_pair("collapseBoxSetItems", "false")
                        .append_pair("enableImageTypes", "Primary,Backdrop")
                        .append_pair("imageTypeLimit", "1")
                        .append_pair("enableTotalRecordCount", "true")
                        // Use the same server-side tie-breaker on every page,
                        // independent of changing favorite and playback data.
                        .append_pair("sortBy", "SortName,DateCreated")
                        .append_pair("sortOrder", "Ascending,Ascending");
                }
            }
        }
        let request = self.http.request(Method::GET, url)?;
        let response = if root {
            http::json(request)?
        } else {
            items_json(request)?
        };
        let values = response["Items"].as_array().ok_or(Error::InvalidResponse)?;
        let total = response["TotalRecordCount"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok());
        let total = if matches!(listing, Listing::Recursive(_)) {
            // An incomplete scan must not turn an entire library into a
            // single page and mark every title after it as missing.
            let total = total.ok_or(Error::InvalidResponse)?;
            if values.len() > limit
                || values.len() > total.saturating_sub(offset)
                || (values.is_empty() && offset < total)
            {
                return Err(Error::InvalidResponse);
            }
            total
        } else {
            total.unwrap_or(values.len())
        };
        let items = values
            .iter()
            .skip(if root { offset } else { 0 })
            .take(limit)
            .map(item)
            .collect::<Result<_>>()?;
        Ok(Page { items, total })
    }

    fn event(&self, route: &str, id: &str, position: u64, paused: bool) -> Result<()> {
        let mut data = json!({
            "ItemId":segment(id)?, "PositionTicks":position.saturating_mul(TICKS_PER_MS),
            "IsPaused":paused, "CanSeek":true,
        });
        {
            let state = self.playback.lock().map_err(|_| Error::InvalidResponse)?;
            if let Some(p) = state.as_ref().filter(|p| p.id == id) {
                if !p.session.is_empty() {
                    data["PlaySessionId"] = json!(p.session);
                }
                if !p.source.is_empty() {
                    data["MediaSourceId"] = json!(p.source);
                }
                data["PlayMethod"] = json!(if p.transcode {
                    "Transcode"
                } else {
                    "DirectPlay"
                });
            }
        }
        http::send(self.http.post(route, data)?)?;
        Ok(())
    }

    fn transcode_url(&self, relative: &str) -> Result<Url> {
        // Jellyfin returns paths relative to its API root, including on subpath installs.
        if relative.is_empty() || relative.starts_with("//") || relative.contains('\\') {
            return Err(Error::InvalidResponse);
        }
        let mut url = self
            .http
            .base
            .join(if relative.starts_with(self.http.base.path()) {
                relative
            } else {
                relative.trim_start_matches('/')
            })
            .map_err(|_| Error::InvalidResponse)?;
        let query = url
            .query_pairs()
            .filter(|(key, _)| {
                !matches!(
                    key.to_ascii_lowercase().as_str(),
                    "api_key" | "apikey" | "token" | "access_token" | "x-emby-token"
                )
            })
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect::<Vec<_>>();
        url.set_query(None);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }
}

impl Provider for Jellyfin {
    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        self.items(Listing::Children(parent), offset, limit)
    }

    fn list_recursive(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        self.items(Listing::Recursive(parent), offset, limit)
    }

    fn search(&self, query: &str, offset: usize, limit: usize) -> Result<Page> {
        self.items(Listing::Search(query), offset, limit)
    }

    fn metadata(&self, id: &str) -> Result<Item> {
        let url = self.user_url(&format!("Items/{}", segment(id)?))?;
        item(&http::json(self.http.request(Method::GET, url)?)?)
    }

    fn poster(&self, id: &str) -> Result<Vec<u8>> {
        let mut url = self
            .http
            .url(&format!("Items/{}/Images/Primary", segment(id)?))?;
        url.query_pairs_mut()
            .append_pair("maxWidth", "720")
            .append_pair("format", "Jpg");
        http::image(self.http.request(Method::GET, url)?)
    }

    fn backdrop(&self, id: &str) -> Result<Vec<u8>> {
        let mut url = self
            .http
            .url(&format!("Items/{}/Images/Backdrop/0", segment(id)?))?;
        url.query_pairs_mut()
            .append_pair("maxWidth", "1080")
            .append_pair("format", "Jpg");
        http::image(self.http.request(Method::GET, url)?)
    }

    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream> {
        let mut body = json!({
            "UserId": self.user,
            "EnableDirectPlay": !transcode, "EnableDirectStream": !transcode,
            "EnableTranscoding": transcode, "IsPlayback": true,
        });
        if transcode {
            body["MaxStreamingBitrate"] = json!(8_000_000);
            body["DeviceProfile"] = json!({
                "Name": "OpenPlayer",
                "MaxStreamingBitrate": 8_000_000,
                "TranscodingProfiles": [{
                    "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac",
                    "Protocol": "hls", "Context": "Streaming", "MaxAudioChannels": "2"
                }]
            });
        }
        let response = http::json(
            self.http
                .post(&format!("Items/{}/PlaybackInfo", segment(id)?), body)?,
        )?;
        let sources = response["MediaSources"]
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        let source = sources
            .iter()
            .find(|s| {
                if transcode {
                    !string(&s["TranscodingUrl"]).is_empty()
                } else {
                    s["SupportsDirectPlay"] != false || s["SupportsDirectStream"] == true
                }
            })
            .ok_or(Error::Unsupported)?;
        let playback = Playback {
            id: id.to_owned(),
            source: string(&source["Id"]).to_owned(),
            session: string(&response["PlaySessionId"]).to_owned(),
            transcode,
        };
        let url = if transcode {
            self.transcode_url(string(&source["TranscodingUrl"]))?
        } else {
            let mut url = self.http.url(&format!("Videos/{id}/stream"))?;
            url.query_pairs_mut().append_pair("static", "true");
            if !playback.source.is_empty() {
                url.query_pairs_mut()
                    .append_pair("mediaSourceId", &playback.source);
            }
            url
        };
        let stream = self.http.stream(url)?;
        *self.playback.lock().map_err(|_| Error::InvalidResponse)? = Some(playback);
        Ok(stream)
    }

    fn start(&self, id: &str, position_ms: u64) -> Result<()> {
        self.event("Sessions/Playing", id, position_ms, false)
    }

    fn progress(&self, id: &str, position_ms: u64, paused: bool) -> Result<()> {
        self.event("Sessions/Playing/Progress", id, position_ms, paused)
    }

    fn stop(&self, id: &str, position_ms: u64) -> Result<()> {
        self.event("Sessions/Playing/Stopped", id, position_ms, false)
    }

    fn favorite(&self, id: &str, value: bool) -> Result<()> {
        let url = self.user_url(&format!("UserFavoriteItems/{}", segment(id)?))?;
        http::send(
            self.http
                .request(if value { Method::POST } else { Method::DELETE }, url)?,
        )?;
        Ok(())
    }
}

fn item(value: &Value) -> Result<Item> {
    let data = &value["UserData"];
    let kind = string(&value["Type"]);
    let subtitles = value["MediaStreams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["Type"] == "Subtitle")
        .filter_map(|s| {
            Some(Subtitle {
                index: number(&s["Index"])?,
                language: string(&s["Language"]).to_owned(),
                title: string(&s["DisplayTitle"]).to_owned(),
                external: s["IsExternal"] == true,
            })
        })
        .collect();
    let chapters = value["Chapters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Chapter {
                name: string(&c["Name"]).to_owned(),
                start_ms: c["StartPositionTicks"].as_u64()? / TICKS_PER_MS,
            })
        })
        .collect();
    let id = segment(string(&value["Id"])).map_err(|_| Error::InvalidResponse)?;
    // Jellyfin can omit Name on otherwise addressable folders or episodes.
    // A missing display label must not abort the page or drop the item.
    let name = ["Name", "OriginalTitle", "SortName"]
        .into_iter()
        .map(|key| string(&value[key]).trim())
        .find(|text| !text.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if kind == "Episode"
                && let Some(episode) = number(&value["IndexNumber"])
            {
                let series = string(&value["SeriesName"]);
                let season = number(&value["ParentIndexNumber"])
                    .map(|n| format!("S{n:02}"))
                    .unwrap_or_default();
                return format!("{series} {season}E{episode:02}").trim().to_owned();
            }
            id.to_owned()
        });
    Ok(Item {
        id: id.to_owned(),
        name,
        is_folder: value["IsFolder"] == true
            || matches!(
                kind,
                "Series" | "Season" | "CollectionFolder" | "BoxSet" | "Folder"
            ),
        // Preserve pagination if a server ignores the filter or the caller
        // is traversing seasons. Only playable types enter the catalog.
        kind: if kind == "Episode"
            && (value["LocationType"] == "Virtual" || value["IsMissing"] == true)
        {
            "Virtual".to_owned()
        } else {
            kind.to_owned()
        },
        overview: string(&value["Overview"]).to_owned(),
        original_title: string(&value["OriginalTitle"]).to_owned(),
        genres: value["Genres"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(32)
            .map(str::to_owned)
            .collect(),
        cast: value["People"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|person| person["Type"] == "Actor")
            .filter_map(|person| person["Name"].as_str())
            .take(32)
            .map(str::to_owned)
            .collect(),
        rating: value["CommunityRating"].as_f64(),
        year: number(&value["ProductionYear"]),
        duration_ms: value["RunTimeTicks"].as_u64().map(|v| v / TICKS_PER_MS),
        position_ms: data["PlaybackPositionTicks"].as_u64().unwrap_or_default() / TICKS_PER_MS,
        watched: data["Played"] == true,
        favorite: data["IsFavorite"] == true,
        has_poster: !string(&value["ImageTags"]["Primary"]).is_empty(),
        primary_tag: string(&value["ImageTags"]["Primary"]).to_owned(),
        backdrop_tag: string(&value["BackdropImageTags"][0]).to_owned(),
        series_id: segment(string(&value["SeriesId"]))
            .unwrap_or_default()
            .to_owned(),
        season_id: segment(string(&value["SeasonId"]))
            .unwrap_or_default()
            .to_owned(),
        season: number(if kind == "Season" {
            &value["IndexNumber"]
        } else {
            &value["ParentIndexNumber"]
        }),
        episode: (kind == "Episode")
            .then(|| number(&value["IndexNumber"]))
            .flatten(),
        series: string(&value["SeriesName"]).to_owned(),
        tmdb_id: string(&value["ProviderIds"]["Tmdb"]).parse().ok(),
        modified: string(&value["DateCreated"]).to_owned(),
        size: value["Size"].as_u64(),
        subtitles,
        chapters,
    })
}
