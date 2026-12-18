use super::{
    Connection, Error, Item, Page, Provider, Result, Stream,
    http::{self, Http, segment},
    page_size,
};
use base64::prelude::*;
use percent_encoding::percent_decode_str;
use reqwest::Method;
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use url::Url;

const PROPERTIES: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop>
<D:resourcetype/><D:getlastmodified/><D:getcontentlength/>
</D:prop></D:propfind>"#;

pub struct WebDav {
    http: Http,
    last_directory: Mutex<Option<Directory>>,
}

struct Directory {
    path: String,
    fetched: Instant,
    items: Vec<Item>,
}

impl WebDav {
    pub fn login(mut http: Http, conn: &Connection) -> Result<Self> {
        if conn.username.contains(':') {
            return Err(Error::InvalidInput);
        }
        if !conn.username.is_empty() || !conn.secret.is_empty() {
            let auth = BASE64_STANDARD.encode(format!("{}:{}", conn.username, conn.secret));
            http.authorize(&format!("Basic {auth}"))?;
        }
        let dav = Self {
            http,
            last_directory: Mutex::new(None),
        };
        dav.test()?;
        Ok(dav)
    }

    fn propfind(&self, id: &str, children: bool) -> Result<Vec<Item>> {
        let mut url = self.http.url(id.trim_matches('/'))?;
        if children && !url.path().ends_with('/') {
            url.path_segments_mut()
                .map_err(|_| Error::InvalidInput)?
                .push("");
        }
        let method = Method::from_bytes(b"PROPFIND").expect("valid HTTP method");
        let request = self
            .http
            .request(method, url.clone())?
            .header("Depth", if children { "1" } else { "0" })
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(PROPERTIES);
        let body = http::read(http::send(request)?, http::MAX_RESPONSE)?;
        parse(&body, &url, id.trim_matches('/'), children)
    }
}

impl Provider for WebDav {
    fn test(&self) -> Result<()> {
        if self.metadata("")?.is_folder {
            Ok(())
        } else {
            Err(Error::InvalidResponse)
        }
    }

    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        page_size(offset, limit)?;
        // PROPFIND Depth:1 has no pagination. Reuse one bounded snapshot for subsequent pages.
        let path = parent.trim_matches('/');
        let mut snapshot = self
            .last_directory
            .lock()
            .map_err(|_| Error::InvalidResponse)?;
        if offset == 0
            || snapshot
                .as_ref()
                .is_none_or(|d| d.path != path || d.fetched.elapsed() > Duration::from_secs(60))
        {
            *snapshot = Some(Directory {
                path: path.to_owned(),
                items: self.propfind(path, true)?,
                fetched: Instant::now(),
            });
        }
        let items = &snapshot.as_ref().ok_or(Error::InvalidResponse)?.items;
        Ok(Page {
            total: items.len(),
            items: items.iter().skip(offset).take(limit).cloned().collect(),
        })
    }

    fn metadata(&self, id: &str) -> Result<Item> {
        self.propfind(id, false)?
            .into_iter()
            .next()
            .ok_or(Error::Missing)
    }

    fn poster(&self, id: &str) -> Result<Vec<u8>> {
        if !image_path(id) {
            return Err(Error::Missing);
        }
        http::image(self.http.get(id.trim_matches('/'))?)
    }

    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream> {
        if transcode {
            return Err(Error::Unsupported);
        }
        let path = id.trim_matches('/');
        if path.is_empty() {
            return Err(Error::InvalidInput);
        }
        self.http.stream(self.http.url(path)?)
    }
}

fn image_path(id: &str) -> bool {
    id.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp"
        )
    })
}

fn parse(body: &[u8], url: &Url, path: &str, children: bool) -> Result<Vec<Item>> {
    let xml = std::str::from_utf8(body).map_err(|_| Error::InvalidResponse)?;
    let opts = ParsingOptions {
        nodes_limit: 500_000,
        ..Default::default()
    };
    let doc = Document::parse_with_options(xml, opts).map_err(|_| Error::InvalidResponse)?;
    let root = doc.root_element();
    if !root.has_tag_name(("DAV:", "multistatus")) {
        return Err(Error::InvalidResponse);
    }
    let mut items = Vec::new();
    let requested = decoded_path(url)?;
    for response in root
        .children()
        .filter(|n| n.has_tag_name(("DAV:", "response")))
    {
        let href = child_text(response, "href");
        let Ok(target) = url.join(href) else { continue };
        if href.is_empty()
            || !http::valid_url(&target)
            || target.origin() != url.origin()
            || target.query().is_some()
        {
            continue;
        }
        let Ok(target_path) = decoded_path(&target) else {
            continue;
        };
        let name = if children {
            if target_path == requested {
                check_status(response)?;
                continue;
            }
            let Some(name) = target_path
                .strip_prefix(&requested)
                .and_then(|s| s.strip_prefix('/'))
            else {
                continue;
            };
            if segment(name).is_err() {
                continue;
            }
            name
        } else {
            if target_path != requested {
                continue;
            }
            path.rsplit('/').next().unwrap_or_default()
        };
        if let Err(e) = check_status(response) {
            if children {
                continue;
            }
            return Err(e);
        }
        let mut item = Item {
            id: match (children, path.is_empty()) {
                (false, _) => format!("/{path}"),
                (true, true) => format!("/{name}"),
                (true, false) => format!("/{path}/{name}"),
            },
            name: name.to_owned(),
            ..Default::default()
        };
        let mut valid = false;
        for stat in response
            .children()
            .filter(|n| n.has_tag_name(("DAV:", "propstat")))
        {
            if check_status(stat).is_err() {
                continue;
            }
            let Some(props) = stat.children().find(|n| n.has_tag_name(("DAV:", "prop"))) else {
                continue;
            };
            valid = true;
            item.is_folder |= props
                .descendants()
                .any(|n| n.has_tag_name(("DAV:", "collection")));
            if let Ok(size) = child_text(props, "getcontentlength").parse() {
                item.size = Some(size);
            }
            let modified = child_text(props, "getlastmodified");
            if !modified.is_empty() {
                item.modified = modified.to_owned();
            }
        }
        if !valid {
            continue;
        }
        item.kind = if item.is_folder { "Folder" } else { "File" }.to_owned();
        item.has_poster = !item.is_folder && image_path(&item.id);
        items.push(item);
    }
    Ok(items)
}

fn decoded_path(url: &Url) -> Result<String> {
    let mut path = String::new();
    for raw in url
        .path_segments()
        .ok_or(Error::InvalidResponse)?
        .filter(|s| !s.is_empty())
    {
        let part = percent_decode_str(raw)
            .decode_utf8()
            .map_err(|_| Error::InvalidResponse)?;
        path.push('/');
        path.push_str(segment(&part)?);
    }
    Ok(path)
}

fn child_text<'a>(node: Node<'a, '_>, tag: &str) -> &'a str {
    node.children()
        .find(|n| n.has_tag_name(("DAV:", tag)))
        .and_then(|n| n.text())
        .unwrap_or_default()
        .trim()
}

fn check_status(node: Node<'_, '_>) -> Result<()> {
    let status = child_text(node, "status");
    if status.is_empty() {
        return Ok(());
    }
    let code = status
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or(Error::InvalidResponse)?;
    if !(200..300).contains(&code) {
        return Err(http::status(code));
    }
    Ok(())
}
