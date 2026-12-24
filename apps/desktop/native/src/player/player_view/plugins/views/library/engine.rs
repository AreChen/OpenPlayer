use super::{store::*, *};
use openplayer_metadata::Kind;

pub(super) struct Request<'a> {
    pub scan: Scan<'a>,
    pub lang: &'static str,
    pub private: bool,
    pub picked: Option<&'a Path>,
    pub secret: Option<&'a str>,
    pub roots: Option<&'a [PathBuf]>,
    pub network: bool,
}

impl Store {
    pub fn update(&self, id: &str, op: impl FnOnce(&mut Record) -> Result<()>) -> Result<()> {
        self.change(|old, patch| {
            let mut next = old.entry(id)?.clone();
            op(&mut next)?;
            patch.put(next);
            Ok(())
        })
    }
}

impl Request<'_> {
    pub fn check_scope(&self) -> Result<()> {
        let store = self.scan.store;
        if let Some(roots) = self.roots {
            // No cross-library leakage to a tool after its caller removes an approved folder.
            let index = store.read()?;
            ensure!(
                index
                    .config
                    .sources
                    .values()
                    .filter(|s| s.local())
                    .all(|s| roots
                        .iter()
                        .any(|root| Path::new(&s.root).starts_with(root))),
                "Library includes an unapproved folder"
            );
        }
        Ok(())
    }
    pub fn run(&self, request: &CatalogRequest) -> Result<CatalogPage> {
        let mut result = self.apply(request)?;
        if self.network
            && matches!(
                request.action,
                CatalogAction::Scan { .. }
                    | CatalogAction::Refresh { .. }
                    | CatalogAction::ImportRemote { .. }
                    | CatalogAction::PickFolder
            )
            && result.options.get("scrape").is_some_and(|v| v == "on")
            && result.options.get("tmdb").is_some_and(|v| v == "on")
        {
            let source = match &request.action {
                CatalogAction::Refresh { id } => id.clone(),
                _ => result
                    .options
                    .get("activeSource")
                    .cloned()
                    .context("Missing source")?,
            };
            let mut query = request.query.clone();
            if matches!(request.action, CatalogAction::ImportRemote { .. }) {
                query = CatalogQuery {
                    section: Section::Browse,
                    source: source.clone(),
                    limit: request.query.limit,
                    ..Default::default()
                };
            } else if matches!(
                request.action,
                CatalogAction::Scan { .. } | CatalogAction::PickFolder
            ) {
                query.source = source.clone();
            }
            let update = CatalogRequest {
                action: CatalogAction::AutoMatch { source },
                query,
            };
            match matching::execute(self, &update) {
                Ok(mut page) => {
                    if let Some(id) = result.options.remove("activeSource") {
                        page.options.insert("activeSource".into(), id);
                    }
                    return Ok(page);
                }
                Err(_) => {
                    self.scan.checkpoint(0)?;
                    result.message =
                        crate::player::locale::label(self.lang, "library.indexSaved").into();
                }
            }
        }
        Ok(result)
    }
    fn apply(&self, request: &CatalogRequest) -> Result<CatalogPage> {
        use CatalogAction::*;
        let store = self.scan.store;
        self.scan.checkpoint(0)?;
        let mut q = request.query.clone();
        let lang = self.lang;
        if self.private {
            ensure!(
                matches!(
                    request.action,
                    Read | Locate { .. } | Inspect { .. } | Play { .. } | Discover | Test { .. }
                ),
                "{}",
                crate::player::locale::label(lang, "library.private")
            );
        }
        self.check_scope()?;
        let mut message = String::new();
        match &request.action {
            Read if q.section == Section::Remote => {
                ensure!(self.network, "Network access disabled");
                return remote::handle(&self.scan, request, None, lang);
            }
            Read => (),
            PickFolder | Scan { .. } => {
                let (folder, label, category, recursive) = match &request.action {
                    Scan {
                        folder,
                        label,
                        category,
                        recursive,
                    } => (
                        folder.as_str(),
                        label.as_str(),
                        category.as_str(),
                        *recursive,
                    ),
                    _ => ("", "", "", true),
                };
                let root = if let Some(roots) = self.roots {
                    authorize(folder, roots)?
                } else {
                    let allowed = self.picked.context("Select a media folder")?;
                    ensure!(
                        folder.is_empty() || Path::new(folder).canonicalize()? == allowed,
                        "Unapproved folder"
                    );
                    allowed.to_path_buf()
                };
                let source = scan::local_source(&root, label, category, recursive)?;
                q.source = source.id.clone();
                let count = self.scan.local(source)?;
                message = format!(
                    "{} {count}",
                    crate::player::locale::label(lang, "library.indexed")
                );
            }
            Refresh { id } => {
                let source = store.read()?.source(id)?.clone();
                if source.local() {
                    if let Err(err) = self.scan.local(source) {
                        self.scan.checkpoint(0)?;
                        store.change(|_, patch| {
                            if let Some(s) = patch.config.sources.get_mut(id) {
                                s.status =
                                    crate::player::locale::label(lang, "library.offline").into();
                            }
                            Ok(())
                        })?;
                        return Err(err);
                    }
                } else {
                    ensure!(self.network, "Network access disabled");
                    self.scan.remote(source)?;
                }
            }
            Edit {
                id,
                title,
                summary,
                series,
                season,
                episode,
            } => {
                store.update(id, |r| {
                    ensure!(
                        self.roots.is_none()
                            || (r.manual_title.is_none()
                                && r.manual_notes.is_none()
                                && !r.manual_series),
                        "Manual edits protected"
                    );
                    ensure!(!title.trim().is_empty(), "Missing title");
                    if title != r.title() {
                        r.manual_title = Some(clean(title, 384));
                    }
                    if summary != r.summary() {
                        r.manual_notes = Some(overview(summary));
                    }
                    if series != &r.meta.series
                        || *season != r.meta.season
                        || *episode != r.meta.episode
                    {
                        r.manual_series = true;
                    }
                    r.meta.series = clean(series, 256);
                    r.meta.season = *season;
                    r.meta.episode = *episode;
                    if episode.is_some() {
                        r.meta.kind = Kind::Episode;
                    }
                    Ok(())
                })?;
            }
            Annotate { id, title, summary } => {
                store.update(id, |r| {
                    ensure!(
                        r.manual_title.is_none() && r.manual_notes.is_none() && !r.manual_series,
                        "Manual edits protected"
                    );
                    ensure!(
                        !title.trim().is_empty() && !summary.trim().is_empty(),
                        "Missing annotation"
                    );
                    r.ai_title = clean(title, 384);
                    r.ai_notes = clean(summary, 1800);
                    Ok(())
                })?;
            }
            Favorite { id, value } => {
                let (source, record) = {
                    let index = store.read()?;
                    let row = index.entry(id)?;
                    (index.source(&row.source)?.clone(), row.clone())
                };
                if source.sync && source.protocol == "jellyfin" {
                    ensure!(self.network, "Network access disabled");
                    store.provider(&source)?.favorite(&record.locator, *value)?;
                }
                store.update(id, |r| {
                    r.favorite = *value;
                    Ok(())
                })?;
            }
            Watched { id, value, season } => {
                store.change(|old, patch| {
                    let item = old.entry(id)?;
                    for r in old.records.values().filter(|r| {
                        r.id == item.id
                            || (*season
                                && !item.meta.series.is_empty()
                                && r.source == item.source
                                && r.meta.series == item.meta.series
                                && r.meta.season == item.meta.season)
                    }) {
                        let mut next = r.clone();
                        next.watched = *value;
                        if !value && next.done() {
                            next.position = 0;
                        }
                        patch.put(next);
                    }
                    Ok(())
                })?;
            }
            Collection {
                name,
                items,
                remove,
            } => {
                let name = clean(name, 128);
                ensure!(!name.is_empty(), "Missing collection name");
                store.change(|old, patch| {
                    let groups = &mut patch.config.collections;
                    if *remove && items.is_empty() {
                        groups.remove(&name);
                        return Ok(());
                    }
                    let group = groups.entry(name).or_default();
                    for id in items {
                        old.entry(id)?;
                        if *remove {
                            group.retain(|v| v != id);
                        } else if !group.contains(id) {
                            group.push(id.clone());
                        }
                    }
                    Ok(())
                })?;
                message = crate::player::locale::label(lang, "library.updated").into();
            }
            Organize {
                name,
                from,
                to,
                delete,
            } => {
                ensure!(
                    q.section == Section::Collections && q.group.starts_with('c'),
                    "Choose a custom collection"
                );
                store.change(|_, patch| {
                    let groups = &mut patch.config.collections;
                    let old = groups
                        .keys()
                        .find(|n| key('c', &[n]) == q.group)
                        .cloned()
                        .context("Unknown collection")?;
                    let mut items = groups.remove(&old).unwrap();
                    if *delete {
                        q.group.clear();
                        q.offset = 0;
                        return Ok(());
                    }
                    let title = if name.trim().is_empty() {
                        old
                    } else {
                        clean(name, 128)
                    };
                    ensure!(!groups.contains_key(&title), "Collection exists");
                    if from != to {
                        ensure!(
                            *from > 0
                                && *to > 0
                                && *from as usize <= items.len()
                                && *to as usize <= items.len(),
                            "Invalid positions"
                        );
                        let item = items.remove(*from as usize - 1);
                        items.insert(*to as usize - 1, item);
                    }
                    q.group = key('c', &[&title]);
                    groups.insert(title, items);
                    Ok(())
                })?;
                let mut page = store.read()?.page(&q, lang)?;
                page.options.insert("activeGroup".into(), q.group);
                return Ok(page);
            }
            Remove { id } => {
                store.change(|old, patch| {
                    old.entry(id)?;
                    patch.remove(id);
                    patch.config.excluded.insert(id.clone());
                    Ok(())
                })?;
            }
            Connect { .. } | Discover | Test { .. } | ImportRemote { .. } | RemoveSource { .. } => {
                ensure!(
                    self.network || matches!(request.action, RemoveSource { .. }),
                    "Network access disabled"
                );
                return remote::handle(&self.scan, request, self.secret, lang);
            }
            Configure { key, .. } if matches!(key.as_str(), "share" | "unshare") => {
                ensure!(self.network, "Network access disabled");
                return remote::handle(&self.scan, request, None, lang);
            }
            Configure { target, key, value } if key == "markers" => {
                let (a, b) = value.split_once(',').context("Invalid markers")?;
                let intro = a.parse::<u32>()?;
                let end = b.parse::<u32>()?;
                ensure!(end == 0 || end > intro, "Invalid markers");
                store.change(|old, patch| {
                    let group = old.entry(target)?.group();
                    ensure!(!group.is_empty(), "No series");
                    for (k, seconds) in [("intro", intro), ("end", end)] {
                        patch.config.options.insert(
                            format!("{group}.{k}"),
                            (u64::from(seconds) * 1000).to_string(),
                        );
                    }
                    Ok(())
                })?;
            }
            Configure { target, key, value } => {
                store.change(|_, patch| {
                    ensure!(key.len() <= 96 && value.len() <= 512, "Invalid setting");
                    if target.is_empty() {
                        ensure!(
                            matches!(
                                key.as_str(),
                                "density"
                                    | "layout"
                                    | "spoilers"
                                    | "language"
                                    | "autoplay"
                                    | "refresh"
                                    | "cache"
                                    | "home"
                                    | "start"
                                    | "skip"
                                    | "scrape"
                                    | "theme"
                                    | "next"
                                    | "sort"
                            ),
                            "Unknown option"
                        );
                        patch.config.options.insert(key.clone(), value.clone());
                    } else {
                        let s = patch
                            .config
                            .sources
                            .get_mut(target)
                            .context("Unknown source")?;
                        match key.as_str() {
                            "label" => {
                                ensure!(!value.trim().is_empty(), "Empty name");
                                s.label = clean(value, 128);
                            }
                            "category" => s.category = clean(value, 64),
                            "sync" => s.sync = value == "on",
                            "transcode" => s.transcode = value == "on",
                            "recursive" => s.recursive = value == "on",
                            _ => anyhow::bail!("Unknown source option"),
                        }
                        if s.connection() {
                            for child in patch
                                .config
                                .sources
                                .values_mut()
                                .filter(|s| s.account == *target)
                            {
                                if key == "sync" {
                                    child.sync = value == "on";
                                }
                                if key == "transcode" {
                                    child.transcode = value == "on";
                                }
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            SetTmdb { .. } | Match { .. } | Candidates { .. } | AutoMatch { .. } => {
                ensure!(self.network, "Network access disabled");
                return matching::execute(self, request);
            }
            Picture { .. } | Export { .. } | Restore | Relocate { .. } => {
                backup::execute(
                    store,
                    &request.action,
                    self.picked.context("No file selected")?,
                )?;
                message = crate::player::locale::label(lang, "library.completed").into();
            }
            ClearCache => images::clear(store)?,
            Task { id, command } => tasks::control(store, id, command)?,
            Inspect { id } => {
                let (source, record) = {
                    let index = store.read()?;
                    let row = index.entry(id)?;
                    (index.source(&row.source)?.clone(), row.clone())
                };
                let mut page = store.read()?.page(&q, lang)?;
                let mut lines = vec![];
                if source.local() {
                    let info = crate::player::media_info::probe_local(&source.path(&record)?)?;
                    let mut fields = vec![];
                    if let Some(fmt) = info.format {
                        fields.push(fmt);
                    }
                    if let Some(bytes) = info.size_bytes {
                        fields.push(format!("{:.1} MiB", bytes as f64 / 1048576.));
                    }
                    if let Some(time) = info.duration_seconds {
                        fields.push(format!("{}:{:02}", time as u64 / 60, time as u64 % 60));
                    }
                    if let Some(video) = info.video {
                        if let (Some(w), Some(h)) = (video.width, video.height) {
                            fields.push(format!("{w} × {h}"));
                        }
                        if let Some(fps) = video.fps {
                            fields.push(format!("{fps:.2} FPS"));
                        }
                    }
                    if let Some(rate) = info.bitrate_bps {
                        fields.push(format!("{:.2} Mbps", rate as f64 / 1e6));
                    }
                    lines.push(fields.join(" · "));
                    for track in info.tracks.iter().take(40) {
                        let title = match track.kind.as_str() {
                            "audio" => crate::player::locale::label(lang, "library.audio"),
                            "video" => crate::player::locale::label(lang, "media.properties.video"),
                            _ => crate::player::locale::label(lang, "media.properties.subtitles"),
                        };
                        lines.push(format!(
                            "{title} {}   {}  {}  {}",
                            track.id,
                            track.codec.as_deref().unwrap_or_default(),
                            track.language.as_deref().unwrap_or_default(),
                            track.title.as_deref().unwrap_or_default()
                        ));
                    }
                } else {
                    ensure!(self.network, "Network access disabled");
                    let item = store.provider(&source)?.metadata(&record.locator)?;
                    lines.push(source.label);
                    if let Some(bytes) = item.size {
                        lines.push(format!("{:.1} MiB", bytes as f64 / 1048576.));
                    }
                    for sub in item.subtitles.iter().take(32) {
                        lines.push(format!(
                            "{} {} · {}",
                            crate::player::locale::label(lang, "media.properties.subtitles"),
                            sub.language,
                            sub.title
                        ));
                    }
                    for chapter in item.chapters.iter().take(32) {
                        lines.push(format!(
                            "{}:{:02}  {}",
                            chapter.start_ms / 60000,
                            chapter.start_ms / 1000 % 60,
                            chapter.name
                        ));
                    }
                }
                page.options.insert(
                    "technical".into(),
                    lines
                        .iter()
                        .map(|s| clean(s, 240))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
                return Ok(page);
            }
            Play { .. } | PlayGroup { .. } | Locate { .. } => {
                anyhow::bail!("Playback requires a player")
            }
        }
        self.scan.checkpoint(0)?;
        let mut page = store.read()?.page(&q, lang)?;
        if self.roots.is_some() && q.section == Section::Detail {
            let index = store.read()?;
            let row = index.entry(&q.item)?;
            if let Ok(path) = index.source(&row.source)?.path(row) {
                page.options.insert(
                    "mediaId".into(),
                    format!(
                        "m{}",
                        hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))
                    ),
                );
            }
        }
        if !message.is_empty() {
            page.message = message;
        }
        if !q.source.is_empty() {
            page.options.insert("activeSource".into(), q.source);
        }
        if q.section == Section::Settings {
            page.options
                .insert("cacheBytes".into(), images::usage(store)?.to_string());
        }
        if q.section == Section::Tasks {
            page.items = tasks::list(store);
        }
        Ok(page)
    }
}
