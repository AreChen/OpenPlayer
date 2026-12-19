//! A plugin can describe a different read-only web API without receiving
//! server credentials, response bodies or playable URLs. Only the host sends GETs.
use crate::{
    Error, Item, Page, Provider, Result, Stream,
    http::{self, Http},
    page_size,
};
use openplayer_plugin_sdk::{SourcePlan, SourceRequest};
use serde_json::Value;
use std::sync::Arc;
use url::Url;

pub fn planned_provider(
    endpoint: &str,
    bearer: &str,
    plan: impl Fn(SourceRequest) -> Result<SourcePlan> + Send + Sync + 'static,
) -> Result<Arc<dyn Provider>> {
    let mut http = Http::new(endpoint)?;
    if !bearer.is_empty() {
        http.authorize(&format!("Bearer {bearer}"))?;
    }
    Ok(Arc::new(Planned { http, plan }))
}

struct Planned<F> {
    http: Http,
    plan: F,
}

fn value<'a>(row: &'a Value, plan: &SourcePlan, field: &str) -> &'a Value {
    match plan.fields.get(field) {
        Some(pointer) => row.pointer(pointer).unwrap_or(&Value::Null),
        None => &row[field],
    }
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(id, "." | "..")
}

fn project(row: &Value, plan: &SourcePlan) -> Result<Item> {
    let field = |name| value(row, plan, name);
    let text = |name| field(name).as_str().unwrap_or_default();
    let id = text("id");
    let name = text("name");
    if !valid_id(id)
        || name.trim().is_empty()
        || name.len() > 512
        || name.chars().any(char::is_control)
    {
        return Err(Error::InvalidResponse);
    }
    let folder = field("folder").as_bool().unwrap_or(false);
    Ok(Item {
        id: id.into(),
        name: name.into(),
        is_folder: folder,
        kind: if folder { "Folder" } else { "Video" }.into(),
        year: http::number(field("year")),
        duration_ms: field("durationMs").as_u64(),
        overview: text("overview").chars().take(2048).collect(),
        has_poster: field("poster").as_bool().unwrap_or(false),
        ..Default::default()
    })
}
impl<F: Fn(SourceRequest) -> Result<SourcePlan>> Planned<F> {
    fn build(&self, request: SourceRequest) -> Result<(SourcePlan, Url)> {
        let plan = (self.plan)(request)?;
        plan.validate().map_err(|_| Error::InvalidInput)?;
        let mut url = self.http.url(&plan.path)?;
        if !plan.query.is_empty() {
            url.query_pairs_mut().extend_pairs(&plan.query);
        }
        Ok((plan, url))
    }

    fn page(&self, request: SourceRequest, offset: usize, limit: usize) -> Result<Page> {
        page_size(offset, limit)?;
        if offset > 1_000_000 {
            return Err(Error::InvalidInput);
        }
        let (plan, url) = self.build(request)?;
        let body = http::json(self.http.request(reqwest::Method::GET, url)?)?;
        let items = value(&body, &plan, "items")
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        let total = value(&body, &plan, "total")
            .as_u64()
            .filter(|v| *v <= 1_000_000)
            .ok_or(Error::InvalidResponse)? as usize;
        if items.len() > limit
            || (!items.is_empty() && offset + items.len() > total)
            || (items.is_empty() && offset < total)
        {
            return Err(Error::InvalidResponse);
        }
        Ok(Page {
            total,
            items: items
                .iter()
                .map(|v| project(v, &plan))
                .collect::<Result<_>>()?,
        })
    }
}

impl<F: Fn(SourceRequest) -> Result<SourcePlan> + Send + Sync> Provider for Planned<F> {
    fn list(&self, parent: &str, offset: usize, limit: usize) -> Result<Page> {
        if !parent.is_empty() && !valid_id(parent) {
            return Err(Error::InvalidInput);
        }
        self.page(
            SourceRequest::List {
                parent: parent.into(),
                offset: offset as u32,
                limit: limit as u32,
            },
            offset,
            limit,
        )
    }
    fn search(&self, text: &str, offset: usize, limit: usize) -> Result<Page> {
        if text.len() > 512 {
            return Err(Error::InvalidInput);
        }
        self.page(
            SourceRequest::Search {
                text: text.into(),
                offset: offset as u32,
                limit: limit as u32,
            },
            offset,
            limit,
        )
    }
    fn metadata(&self, id: &str) -> Result<Item> {
        if !valid_id(id) {
            return Err(Error::InvalidInput);
        }
        let (plan, url) = self.build(SourceRequest::Metadata { id: id.into() })?;
        let body = http::json(self.http.request(reqwest::Method::GET, url)?)?;
        let row = if plan.fields.contains_key("item") {
            value(&body, &plan, "item")
        } else {
            &body
        };
        let item = project(row, &plan)?;
        if item.id != id {
            return Err(Error::InvalidResponse);
        }
        Ok(item)
    }
    fn resolve(&self, id: &str, transcode: bool) -> Result<Stream> {
        if transcode {
            return Err(Error::Unsupported);
        }
        if !valid_id(id) {
            return Err(Error::InvalidInput);
        }
        self.http
            .stream(self.build(SourceRequest::Resolve { id: id.into() })?.1)
    }
    fn poster(&self, id: &str) -> Result<Vec<u8>> {
        if !valid_id(id) {
            return Err(Error::InvalidInput);
        }
        let (_, url) = self.build(SourceRequest::Poster { id: id.into() })?;
        http::image(self.http.request(reqwest::Method::GET, url)?)
    }
}
