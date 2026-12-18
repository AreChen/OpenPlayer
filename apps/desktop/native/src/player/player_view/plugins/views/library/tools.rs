//! Project one catalog response to its declared MCP schema. In particular do
//! not serialize raw pages, settings, locators, server status or artwork URLs.
use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::{CatalogItem, CatalogPage, CatalogRequest};
use serde_json::{Value, json};

fn opaque(value: &str) -> Result<&str> {
    ensure!(
        (1..=96).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid catalog identifier"
    );
    Ok(value)
}

fn display(value: &str, max: usize) -> String {
    let lower = value.to_ascii_lowercase();
    if value.contains('\\')
        || value.contains(":/")
        || lower.split_whitespace().any(|part| {
            part.trim_start_matches(['(', '[', '"', '\'', '='])
                .starts_with('/')
        })
        || [
            "api_key=",
            "api-key=",
            "apikey=",
            "password=",
            "token=",
            "bearer ",
            "authorization:",
            "secret=",
        ]
        .iter()
        .any(|pattern| lower.contains(pattern))
    {
        return String::new();
    }
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

fn media(item: &CatalogItem, detail: bool) -> Result<Value> {
    let mut result = json!({
        "id":opaque(&item.id)?,
        "title":display(&item.title,384),
        "manual":item.protected,
        "summarized":item.has_notes,
        "hidden":item.hidden,
        "unavailable":item.unavailable,
    });
    if !item.group.is_empty() {
        result["group"] = json!(opaque(&item.group)?);
    }
    if let Some(n) = item.season {
        result["season"] = json!(n);
    }
    if let Some(n) = item.episode {
        result["episode"] = json!(n);
    }
    if let Some(n) = item.tmdb {
        result["tmdb"] = json!(n);
    }
    if detail {
        result["positionMs"] = json!(item.position);
        result["durationMs"] = json!(item.duration);
        result["watched"] = json!(item.watched);
        result["favorite"] = json!(item.favorite);
        if let Some(n) = item.year {
            result["year"] = json!(n);
        }
        result["series"] = json!(display(&item.series, 256));
        if !item.hidden {
            result["summary"] = json!(display(&item.description, 1800));
            result["cast"] = json!(display(&item.cast, 512));
            result["genres"] = json!(display(&item.genres, 160));
            result["rating"] = json!(display(&item.rating, 32));
        }
    }
    Ok(result)
}

fn project(tool: &str, item: &CatalogItem) -> Result<Value> {
    let id = opaque(&item.id)?;
    let title = display(&item.title, 384);
    Ok(match tool {
        "sources" => {
            let mut result = json!({"id":id,"title":title,"protocol":display(&item.original,32),"connection":item.folder});
            if !item.group.is_empty() {
                result["account"] = json!(opaque(&item.group)?);
            }
            result
        }
        "remote" => json!({"id":id,"title":title,"folder":item.folder}),
        "collections" => json!({"id":id,"title":title}),
        "tasks" => json!({"id":id,"percent":item.position.min(100),"paused":item.watched}),
        "candidates" => {
            let mut result = json!({
                "id":id, "title":title, "tmdb":item.tmdb.context("Missing TMDB ID")?,
                "series":item.category == "series", "subtitle":display(&item.subtitle,128)
            });
            if let Some(year) = item.year {
                result["year"] = json!(year);
            }
            result
        }
        "list" | "search" | "episodes" | "unmatched" => media(item, false)?,
        _ => anyhow::bail!("Unknown catalog listing"),
    })
}

pub(super) fn output(tool: &str, request: &CatalogRequest, page: &CatalogPage) -> Result<Value> {
    match tool {
        "scan" | "create" => {
            let source = opaque(
                page.options
                    .get("activeSource")
                    .context("Missing library ID")?,
            )?;
            Ok(
                json!({"source":source, "scanned":page.total,"total":page.total,"nextOffset":page.total}),
            )
        }
        "play" => Ok(json!({"playing":true})),
        "auto" => Ok(json!({"completed":true})),
        "annotate" | "collection" | "progress" | "favorite" | "refresh" | "match" | "task"
        | "update" => Ok(json!({"updated":true})),
        "details" => {
            let item = page.feature.as_ref().context("Missing media item")?;
            ensure!(item.id == request.query.item, "Unexpected media ID");
            let mut detail = media(item, true)?;
            if let Some(media_id) = page.options.get("mediaId")
                && let Some(hash) = media_id.strip_prefix('m')
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                detail["mediaId"] = json!(media_id);
            }
            Ok(detail)
        }
        "list" | "search" | "episodes" | "unmatched" | "collections" | "sources" | "tasks"
        | "remote" | "candidates" => {
            let q = &request.query;
            let limit = if q.limit == 0 {
                20
            } else {
                q.limit.min(20) as usize
            };
            // The index already paged media and remote records. Only the small
            // source/task lists are delivered unsliced by the host.
            let (slice, total, skip) = match tool {
                "sources" => (&page.sources, page.sources.len() as u32, q.offset as usize),
                "tasks" => (&page.items, page.items.len() as u32, q.offset as usize),
                _ => (&page.items, page.total, 0),
            };
            let items = slice
                .iter()
                .skip(skip)
                .take(limit)
                .map(|item| project(tool, item))
                .collect::<Result<Vec<_>>>()?;
            let next = q.offset.saturating_add(items.len() as u32).min(total);
            Ok(json!({"items":items,"total":total,"nextOffset":next}))
        }
        _ => anyhow::bail!("Unknown catalog tool"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openplayer_plugin_sdk::CatalogQuery;

    #[test]
    fn search_does_not_apply_offset_twice() {
        let req = CatalogRequest {
            query: CatalogQuery {
                offset: 40,
                limit: 100,
                ..Default::default()
            },
            ..Default::default()
        };
        let page = CatalogPage {
            items: (40..75)
                .map(|i| CatalogItem {
                    id: format!("m{i}"),
                    title: "Episode".into(),
                    ..Default::default()
                })
                .collect(),
            total: 75,
            ..Default::default()
        };
        let result = output("search", &req, &page).unwrap();
        assert_eq!(result["items"].as_array().unwrap().len(), 20);
        assert_eq!(result["items"][0]["id"], "m40");
        assert_eq!(result["nextOffset"], 60);
    }

    #[test]
    fn detail_omits_hidden_or_private_fields() {
        let mut req = CatalogRequest::default();
        req.query.item = "m23".into();
        let page = CatalogPage {
            feature: Some(CatalogItem {
                id: "m23".into(),
                title: "Episode 7".into(),
                hidden: true,
                description: "Plot".into(),
                series: r"D:\private\show".into(),
                image: "https://server.invalid/current".into(),
                cast: "Spoiler".into(),
                source: "private".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut page = page;
        page.options
            .insert("mediaId".into(), format!("m{}", "a".repeat(64)));
        let detail = output("details", &req, &page).unwrap();
        assert_eq!(detail["mediaId"], page.options["mediaId"]);
        let result = detail.to_string();
        for secret in ["Plot", "private", "Spoiler", "server.invalid"] {
            assert!(!result.contains(secret));
        }
        for text in [
            "/home/user/private",
            "https://user:p@host",
            "Bearer token",
            "api_key=private",
        ] {
            assert!(display(text, 100).is_empty());
        }
        assert!(opaque("D:/file").is_err());
    }
}
