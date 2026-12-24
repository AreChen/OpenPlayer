//! TMDB credentials and full records stay on the host. Never retain the catalog
//! read lock across network requests, credential prompts or sidecar reads.
use super::{
    engine::Request,
    store::{Record, Source, clean},
};
use anyhow::{Context, Result, ensure};
use openplayer_metadata::{Candidate, Error, Kind, Metadata, TmdbClient, read_sidecars_in};
use openplayer_plugin_sdk::{CatalogAction, CatalogItem, CatalogPage, CatalogRequest};
use std::{collections::HashMap, path::Path, sync::atomic::Ordering};

const NAME: &str = "tmdb";
const ENDPOINT: &str = "https://api.themoviedb.org";

#[cfg(test)]
mod tests;

fn language<'a>(value: &'a str, lang: &'static str) -> Result<&'a str> {
    match value {
        "" | "auto" | "system" | "ui" | "follow" => Ok(match lang {
            "zh-Hant" => "zh-TW",
            other => other,
        }),
        "zh" => Ok("zh-CN"),
        "en" => Ok("en-US"),
        language => {
            let mut parts = language.split(['-', '_']);
            ensure!(
                (2..=3).contains(&parts.next().unwrap_or_default().len())
                    && parts.all(|s| (2..=4).contains(&s.len()))
                    && language.len() <= 12
                    && language
                        .bytes()
                        .all(|c| c.is_ascii_alphabetic() || matches!(c, b'-' | b'_')),
                "Invalid metadata language"
            );
            Ok(language)
        }
    }
}

fn configure(ctx: &Request<'_>, locale: &str) -> Result<bool> {
    let store = ctx.scan.store;
    let credential = ctx.secret.context("TMDB credential input required")?.trim();
    let locale = locale.trim();
    let resolved = language(locale, ctx.lang)?;
    let enabled = !credential.is_empty();
    if enabled {
        TmdbClient::new(credential, resolved)?.test_connection()?;
    }
    ctx.scan.checkpoint(0)?;
    let previous = store.credential(NAME, ENDPOINT)?;
    store.save_credential(NAME, ENDPOINT, enabled.then_some(credential))?;
    let result = store.change(|_, patch| {
        let options = &mut patch.config.options;
        if enabled {
            options.insert(NAME.into(), "on".into());
        } else {
            options.remove(NAME);
        }
        options.insert("language".into(), locale.into());
        Ok(())
    });
    if result.is_err() {
        store.save_credential(NAME, ENDPOINT, previous.as_deref())?;
    }
    result?;
    Ok(enabled)
}

fn client(ctx: &Request<'_>) -> Result<TmdbClient> {
    let store = ctx.scan.store;
    let credential = store
        .credential(NAME, ENDPOINT)?
        .context(crate::player::locale::label(ctx.lang, "library.tmdbSetup"))?;
    let locale = store
        .read()?
        .config
        .options
        .get("language")
        .cloned()
        .unwrap_or_default();
    Ok(TmdbClient::new(&credential, language(&locale, ctx.lang)?)?)
}

fn display_text(s: &str, max: usize) -> String {
    if s.contains("://") || s.to_ascii_lowercase().contains("api_key=") {
        String::new()
    } else {
        clean(s, max)
    }
}

fn candidate_page(candidates: Vec<Candidate>) -> CatalogPage {
    let items: Vec<_> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let m = candidate.metadata;
            let id = m.tmdb_id?;
            let title = display_text(&m.title, 384);
            if title.is_empty() {
                return None;
            }
            let category = if m.kind == Kind::Movie {
                "movie"
            } else {
                "series"
            };
            let year = m.year.map(|year| format!("{year} · ")).unwrap_or_default();
            Some(CatalogItem {
                id: format!("t{id}"),
                tmdb: Some(id),
                title,
                subtitle: format!("{year}{}% · TMDB {id}", candidate.confidence),
                original: display_text(&m.original_title, 256),
                description: display_text(&m.overview, 900),
                category: category.into(),
                year: m.year,
                ..Default::default()
            })
        })
        .take(20)
        .collect();
    CatalogPage {
        total: items.len() as u32,
        items,
        ..Default::default()
    }
}

fn eligible(row: &Record, source: &Source) -> bool {
    let meta = &row.meta;
    !row.missing
        && !row.course()
        && source.protocol != "jellyfin"
        && meta.tmdb_id.is_none()
        && meta.absolute_episode.is_none()
        && row.manual_title.is_none()
        && row.manual_notes.is_none()
        && !row.manual_series
        && (meta.kind != Kind::Episode
            || (meta.season.is_some() && meta.episode.is_some() && !meta.series.is_empty()))
}

fn merge(row: &Record, mut primary: Metadata, mut details: Metadata) -> Metadata {
    // Collection and show IDs are not item keys. Keep the selected ID, and
    // preserve authoritative fields from the server or original local NFO.
    let selected = details.tmdb_id;
    details.seasons.clear();
    details.episodes.clear();
    if details.kind == Kind::Series
        && (row.meta.kind == Kind::Episode || row.meta.episode.is_some())
    {
        // Unmapped absolute numbering: the user chose a show, not a specific
        // episode. Keep local episode names and numbering, including specials.
        details.kind = Kind::Episode;
        details.series = std::mem::replace(&mut details.title, row.meta.title.clone());
        details.season = row.meta.season;
        details.episode = row.meta.episode;
        details.absolute_episode = row.meta.absolute_episode;
    }
    primary.fill_missing(&details);
    primary.tmdb_id = selected;
    if row.manual_series {
        primary.series.clone_from(&row.meta.series);
        primary.season = row.meta.season;
        primary.episode = row.meta.episode;
        primary.absolute_episode = row.meta.absolute_episode;
        primary.kind = row.meta.kind;
    }
    primary
}

fn unchanged(current: &Record, row: &Record) -> bool {
    current.meta == row.meta
        && current.signature == row.signature
        && !current.missing
        && current.manual_title == row.manual_title
        && current.manual_notes == row.manual_notes
        && current.manual_series == row.manual_series
}

fn apply(
    ctx: &Request<'_>,
    client: &TmdbClient,
    row: &Record,
    source: &Source,
    tmdb: u64,
    series: bool,
) -> Result<()> {
    let primary = if source.local() {
        read_sidecars_in(&source.path(row)?, Path::new(&source.root))
    } else if source.protocol == "jellyfin" {
        row.meta.clone()
    } else {
        Metadata::default()
    };
    ctx.scan.checkpoint(0)?;
    let details = match (series, row.meta.season, row.meta.episode) {
        (false, _, _) => client.details(Kind::Movie, tmdb, None, None)?,
        (true, Some(s), Some(e)) => client.details(Kind::Episode, tmdb, Some(s), Some(e))?,
        (true, _, _) => client.details(Kind::Series, tmdb, None, None)?,
    };
    let merged = merge(row, primary, details);
    ctx.scan.checkpoint(0)?;
    ctx.scan.store.update(&row.id, |current| {
        ensure!(unchanged(current, row), "Media changed during matching");
        current.meta = merged;
        Ok(())
    })
}

fn auto_match(ctx: &Request<'_>, client: &TmdbClient, source: &str, item: &str) -> Result<usize> {
    let store = ctx.scan.store;
    let ids: Vec<_> = {
        let index = store.read()?;
        if !source.is_empty() {
            index.source(source)?;
        }
        if !item.is_empty() {
            index.entry(item)?;
        }
        index
            .newest
            .iter()
            .filter(|id| {
                let row = &index.records[*id];
                let origin = &index.config.sources[&row.source];
                (item.is_empty() || item == row.id)
                    && (source.is_empty() || row.source == source || origin.account == source)
                    && eligible(row, origin)
            })
            .cloned()
            .collect()
    };
    let mut matched = 0;
    // Cache the search decision only within this source and task. Each episode
    // still has independent storage, corrections, artwork and progress.
    let mut shows = HashMap::new();
    for (i, id) in ids.iter().enumerate() {
        ctx.scan.checkpoint(i)?;
        ctx.scan
            .progress
            .store((i * 100 / ids.len()) as u8, Ordering::Relaxed);
        let (row, origin) = {
            let index = store.read()?;
            let Some(row) = index.records.get(id) else {
                continue;
            };
            let origin = index.source(&row.source)?;
            if !eligible(row, origin) {
                continue;
            }
            (row.clone(), origin.clone())
        };
        let hint = &row.meta;
        let search = || -> Result<Option<(u64, bool)>> {
            Ok(client
                .search(hint)?
                .into_iter()
                .next()
                .filter(Candidate::reliable)
                .and_then(|c| Some((c.metadata.tmdb_id?, c.metadata.kind == Kind::Series))))
        };
        let choice = if hint.kind == Kind::Episode {
            let key = (row.source.clone(), hint.series.clone(), hint.year);
            match shows.entry(key) {
                std::collections::hash_map::Entry::Occupied(cached) => *cached.get(),
                std::collections::hash_map::Entry::Vacant(slot) => *slot.insert(search()?),
            }
        } else {
            search()?
        };
        if let Some((id, series)) = choice {
            match apply(ctx, client, &row, &origin, id, series) {
                Ok(()) => matched += 1,
                Err(err) if err.downcast_ref::<Error>() == Some(&Error::NotFound) => continue,
                Err(err) => return Err(err),
            }
        }
    }
    ctx.scan.progress.store(100, Ordering::Relaxed);
    Ok(matched)
}

pub(super) fn execute(ctx: &Request<'_>, req: &CatalogRequest) -> Result<CatalogPage> {
    let store = ctx.scan.store;
    ctx.scan.checkpoint(0)?;
    let message = match &req.action {
        CatalogAction::SetTmdb { language } => {
            if configure(ctx, language)? {
                crate::player::locale::label(ctx.lang, "library.tmdbConnected").into()
            } else {
                crate::player::locale::label(ctx.lang, "library.tmdbRemoved").into()
            }
        }
        CatalogAction::Candidates { id, text } => {
            let mut hint = store.read()?.entry(id)?.meta.clone();
            if !text.trim().is_empty() {
                hint = Metadata {
                    title: clean(text, 384),
                    ..Default::default()
                };
            }
            let results = client(ctx)?.search(&hint)?;
            ctx.scan.checkpoint(0)?;
            return Ok(candidate_page(results));
        }
        CatalogAction::Match { id, tmdb, series } => {
            let (row, source) = {
                let index = store.read()?;
                let row = index.entry(id)?;
                (row.clone(), index.source(&row.source)?.clone())
            };
            apply(ctx, &client(ctx)?, &row, &source, *tmdb, *series)?;
            crate::player::locale::label(ctx.lang, "library.tmdbUpdated").into()
        }
        CatalogAction::AutoMatch { source } => {
            let count = auto_match(ctx, &client(ctx)?, source, &req.query.item)?;
            format!(
                "{} {count}",
                crate::player::locale::label(ctx.lang, "library.matched")
            )
        }
        _ => anyhow::bail!("Unsupported matching request"),
    };
    let mut page = store.read()?.page(&req.query, ctx.lang)?;
    page.message = message;
    Ok(page)
}
