use super::{
    Connection, Error, Item, Page, Protocol, Provider, Result, Stream,
    http::{self, Http, number, segment, string},
    page_size,
};
use reqwest::{Method, blocking::RequestBuilder};
use serde_json::{Value, json};

pub struct OpenList {
    http: Http,
    media: bool,
}

impl OpenList {
    pub fn login(mut http: Http, conn: &Connection) -> Result<Self> {
        let media = conn.protocol == Protocol::OpenListMedia;
        if conn.username.is_empty() {
            if !conn.secret.is_empty() {
                http.authorize(&conn.secret)?;
            }
        } else {
            let response = data(http.post(
                "api/auth/login",
                json!({
                    "username":conn.username, "password":conn.secret,
                }),
            )?)?;
            let token = string(&response["token"]);
            if token.is_empty() {
                return Err(Error::Unauthorized);
            }
            http.authorize(token)?;
        }
        let session = Self { http, media };
        if conn.username.is_empty() {
            session.test()?;
        }
        Ok(session)
    }

    fn get_item(&self, id: &str) -> Result<Value> {
        if self.media {
            let (item, _) = media_id(id)?;
            data(self.http.get(&format!("api/fs/media/item/{item}"))?)
        } else {
            data(self.http.post("api/fs/get", json!({"path": path(id)?}))?)
        }
    }

    fn fetch(&self, parent: &str, keyword: Option<&str>, page: usize, size: usize) -> Result<Page> {
        let response = if self.media {
            let mut url = self.http.url("api/fs/media/list")?;
            url.query_pairs_mut()
                .append_pair("media_type", "video")
                .append_pair("page", &page.to_string())
                .append_pair("page_size", &size.to_string())
                .append_pair("keyword", keyword.unwrap_or_default());
            data(self.http.request(Method::GET, url)?)?
        } else if let Some(term) = keyword {
            data(self.http.post(
                "api/fs/search",
                json!({
                    "parent":"/", "keywords":term, "page":page, "per_page":size,
                }),
            )?)?
        } else {
            data(self.http.post(
                "api/fs/list",
                json!({
                    "path":parent, "page":page, "per_page":size, "refresh":false,
                }),
            )?)?
        };
        let total = response["total"]
            .as_u64()
            .and_then(|v| v.try_into().ok())
            .ok_or(Error::InvalidResponse)?;
        if total == 0 && response["content"].is_null() {
            return Ok(Page::default());
        }
        let values = response["content"]
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        let items = values
            .iter()
            .take(size)
            .map(|v| {
                if self.media {
                    media_item(v)
                } else {
                    let folder = if keyword.is_some() {
                        path(string(&v["parent"]))?
                    } else {
                        parent.to_owned()
                    };
                    let name = segment(string(&v["name"])).map_err(|_| Error::InvalidResponse)?;
                    file_item(v, format!("{}/{name}", folder.trim_end_matches('/')))
                }
            })
            .collect::<Result<_>>()?;
        Ok(Page { items, total })
    }

    fn items(
        &self,
        parent: &str,
        keyword: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Page> {
        page_size(offset, limit)?;
        let parent = path(parent)?;
        // OpenList numbers pages from one and caps its Media API at 200.
        let size = limit.min(200);
        let mut page = offset / size + 1;
        let mut skip = offset % size;
        let mut result = Page::default();
        loop {
            let fetched = self.fetch(&parent, keyword, page, size)?;
            result.total = fetched.total;
            result.items.extend(
                fetched
                    .items
                    .into_iter()
                    .skip(skip)
                    .take(limit - result.items.len()),
            );
            if result.items.len() >= limit
                || page.saturating_mul(size) >= result.total
                || page.saturating_mul(size) >= offset + limit
            {
                break;
            }
            page += 1;
            skip = 0;
        }
        Ok(result)
    }
}

impl OpenList {
    fn artwork(&self, id: &str) -> Result<Vec<u8>> {
        let value = self.get_item(id)?;
        let cover = string(&value[if self.media { "cover" } else { "thumb" }]);
        if cover.is_empty() {
            return Err(Error::Missing);
        }
        // Never send account credentials to storage backends or third-party image hosts.
        let mut url = self
            .http
            .base
            .join(cover)
            .map_err(|_| Error::InvalidResponse)?;
        if self.media && cover.starts_with("/imgs/") {
            url = self.http.url("api/public/media/thumb")?;
            url.query_pairs_mut().append_pair("path", cover);
        }
        http::image(self.http.request(Method::GET, url)?)
    }
}

impl Provider for OpenList {
    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        if self.media && !matches!(parent, "" | "/") {
            page_size(offset, limit)?;
            return episodes(&self.get_item(parent)?, offset, limit);
        }
        self.items(parent, None, offset, limit)
    }

    fn search(&self, query: &str, offset: usize, limit: usize) -> Result<Page> {
        self.items("/", Some(query), offset, limit)
    }

    fn metadata(&self, id: &str) -> Result<Item> {
        let value = self.get_item(id)?;
        if !self.media {
            return file_item(&value, path(id)?);
        }
        if let Some(index) = media_id(id)?.1 {
            return episodes(&value, index as usize - 1, 1)?
                .items
                .into_iter()
                .find(|item| item.id == id)
                .ok_or(Error::Missing);
        }
        media_item(&value)
    }

    fn poster(&self, id: &str) -> Result<Vec<u8>> {
        if !self.media {
            return Err(Error::Unsupported);
        }
        self.artwork(id)
    }

    fn backdrop(&self, id: &str) -> Result<Vec<u8>> {
        if self.media {
            return Err(Error::Unsupported);
        }
        self.artwork(id)
    }

    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream> {
        if transcode {
            return Err(Error::Unsupported);
        }
        let value = if self.media {
            let (item, episode) = media_id(id)?;
            let mut url = self.http.url("api/fs/media/stream_url")?;
            url.query_pairs_mut().append_pair("id", &item.to_string());
            if let Some(index) = episode {
                url.query_pairs_mut()
                    .append_pair("episode", &index.to_string());
            }
            data(self.http.request(Method::GET, url)?)?
        } else {
            self.get_item(id)?
        };
        let raw = string(&value[if self.media { "url" } else { "raw_url" }]);
        if raw.is_empty() {
            return Err(Error::Missing);
        }
        let url = self
            .http
            .base
            .join(raw)
            .map_err(|_| Error::InvalidResponse)?;
        if !http::valid_url(&url) {
            return Err(Error::InvalidResponse);
        }
        // Signed download links may point at a CDN. Never attach the OpenList token.
        Ok(Stream {
            url: url.to_string(),
            headers: Vec::new(),
        })
    }
}

fn data(request: RequestBuilder) -> Result<Value> {
    let mut response = http::json(request)?;
    let code = number(&response["code"])
        .and_then(|c| c.try_into().ok())
        .ok_or(Error::InvalidResponse)?;
    if code != 200 {
        return Err(http::status(code));
    }
    if !response["data"].is_object() {
        return Err(Error::InvalidResponse);
    }
    Ok(response["data"].take())
}

fn path(id: &str) -> Result<String> {
    let id = id.trim_matches('/');
    if id.is_empty() {
        return Ok("/".to_owned());
    }
    for part in id.split('/') {
        segment(part)?;
    }
    Ok(format!("/{id}"))
}

fn file_item(value: &Value, id: String) -> Result<Item> {
    let is_folder = value["is_dir"].as_bool().ok_or(Error::InvalidResponse)?;
    Ok(Item {
        id,
        name: value["name"]
            .as_str()
            .ok_or(Error::InvalidResponse)?
            .to_owned(),
        is_folder,
        kind: if is_folder { "Folder" } else { "File" }.to_owned(),
        modified: string(&value["modified"]).to_owned(),
        size: value["size"].as_u64(),
        ..Default::default()
    })
}

fn media_id(id: &str) -> Result<(u64, Option<u32>)> {
    let (item, episode) = if let Some((item, ep)) = id.split_once(':') {
        (item, Some(ep.parse().map_err(|_| Error::InvalidInput)?))
    } else {
        (id, None)
    };
    let item = item.parse().map_err(|_| Error::InvalidInput)?;
    if item == 0 || episode == Some(0) {
        return Err(Error::InvalidInput);
    }
    Ok((item, episode))
}

fn media_item(value: &Value) -> Result<Item> {
    let is_folder = value["is_folder"] == true;
    let title = string(&value["scraped_name"]);
    let name = if title.is_empty() {
        string(&value["file_name"])
    } else {
        title
    };
    let kind = if is_folder {
        "Series"
    } else if value["video_type"] == "tv" {
        "Episode"
    } else {
        "Movie"
    };
    let plot = string(&value["plot"]);
    Ok(Item {
        id: value["id"]
            .as_u64()
            .filter(|id| *id != 0)
            .ok_or(Error::InvalidResponse)?
            .to_string(),
        name: name.to_owned(),
        is_folder,
        kind: kind.to_owned(),
        genres: string(&value["genre"])
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(32)
            .map(str::to_owned)
            .collect(),
        rating: value["rating"].as_f64().filter(|v| *v > 0.0),
        overview: if plot.is_empty() {
            string(&value["description"])
        } else {
            plot
        }
        .to_owned(),
        year: string(&value["release_date"])
            .get(..4)
            .and_then(|s| s.parse().ok()),
        season: number(&value["season"]),
        episode: number(&value["episode"]).filter(|v| *v > 0),
        size: value["file_size"].as_u64(),
        modified: string(&value["updated_at"]).to_owned(),
        duration_ms: value["duration"]
            .as_u64()
            .filter(|s| *s != 0)
            .and_then(|s| s.checked_mul(1000)),
        has_poster: !string(&value["cover"]).is_empty(),
        ..Default::default()
    })
}

fn episodes(value: &Value, offset: usize, limit: usize) -> Result<Page> {
    let parent = media_item(value)?;
    if parent.name.len() > 1024 {
        return Err(Error::InvalidResponse);
    }
    let episodes: Vec<Value> =
        serde_json::from_str(string(&value["episodes"])).map_err(|_| Error::InvalidResponse)?;
    // Season-local episode numbers repeat. OpenList's stream endpoint also
    // accepts the one-based ordinal in the flattened episodes array.
    let items = episodes
        .iter()
        .enumerate()
        .skip(offset)
        .take(limit)
        .map(|(i, ep)| {
            let index = number(&ep["index"])
                .filter(|i| *i > 0)
                .unwrap_or(i as u32 + 1);
            let title = string(&ep["title"]);
            Item {
                id: format!("{}:{}", parent.id, i + 1),
                name: if title.is_empty() {
                    string(&ep["file_name"])
                } else {
                    title
                }
                .to_owned(),
                kind: "Episode".to_owned(),
                episode: Some(index),
                series: parent.name.clone(),
                series_id: parent.id.clone(),
                season: number(&ep["season"]).or(parent.season),
                has_poster: parent.has_poster,
                ..Default::default()
            }
        })
        .collect();
    Ok(Page {
        items,
        total: episodes.len(),
    })
}
