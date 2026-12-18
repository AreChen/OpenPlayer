use super::{
    Chapter, Connection, Error, Item, Page, Provider, Result, Stream, Subtitle,
    http::{self, Http, number, segment, string},
    page_size,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Mutex,
};
use url::Url;

const TICKS_PER_MS: u64 = 10_000;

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

    fn items(
        &self,
        parent: &str,
        query: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Page> {
        page_size(offset, limit)?;
        let root = matches!(parent, "" | "/") && query.is_none();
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
                .append_pair("enableUserData", "true")
                .append_pair("sortBy", "SortName");
            if let Some(term) = query {
                params
                    .append_pair("searchTerm", term)
                    .append_pair("recursive", "true");
            } else {
                params.append_pair("parentId", segment(parent)?);
            }
        }
        let response = http::json(self.http.request(Method::GET, url)?)?;
        let values = response["Items"].as_array().ok_or(Error::InvalidResponse)?;
        let total = response["TotalRecordCount"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .unwrap_or(values.len());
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
        self.items(parent, None, offset, limit)
    }

    fn search(&self, query: &str, offset: usize, limit: usize) -> Result<Page> {
        self.items("", Some(query), offset, limit)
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
        kind: kind.to_owned(),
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
