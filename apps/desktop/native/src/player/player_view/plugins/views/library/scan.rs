use super::{store::*, *};
use openplayer_metadata::{Kind, parse_filename, read_sidecars_in};
use std::collections::{HashMap, HashSet};

pub(super) fn local_source(
    folder: &Path,
    label: &str,
    category: &str,
    recursive: bool,
) -> Result<Source> {
    let root = folder.canonicalize()?;
    ensure!(root.is_dir(), "Please select a folder");
    let name = root.file_name().and_then(|n| n.to_str()).unwrap_or("Media");
    let root = root.to_str().context("Non UTF-8 folder")?;
    Ok(Source {
        id: key('s', &["local", root]),
        label: clean(if label.trim().is_empty() { name } else { label }, 128),
        protocol: "local".into(),
        root: root.into(),
        category: clean(category, 64),
        recursive,
        ..Default::default()
    })
}

fn stamp(meta: &fs::Metadata) -> String {
    let time = meta
        .modified()
        .ok()
        .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|v| v.as_nanos())
        .unwrap_or_default();
    format!("{time}/{}", meta.len())
}

pub(super) struct Scan<'a> {
    pub store: &'a Store,
    pub cancelled: &'a AtomicBool,
    pub progress: &'a AtomicU8,
    pub history: &'a [PlaybackHistoryEntry],
}

impl Scan<'_> {
    pub fn checkpoint(&self, n: usize) -> Result<()> {
        tasks::pause_point(self.store, self.cancelled);
        ensure!(!self.cancelled.load(Ordering::Acquire), "Cancelled");
        let delay = openplayer_tasks::BACKGROUND.load().scan_delay(n);
        if !delay.is_zero() {
            std::thread::sleep(delay);
            ensure!(!self.cancelled.load(Ordering::Acquire), "Cancelled");
        }
        Ok(())
    }

    pub fn local(&self, source: Source) -> Result<usize> {
        let root = Path::new(&source.root);
        ensure!(
            root.canonicalize()? == root && root.is_dir(),
            "Folder offline"
        );
        let history: HashMap<_, _> = self
            .history
            .iter()
            .filter_map(|h| {
                let path = Path::new(&h.path);
                if !path.is_absolute() {
                    return None;
                }
                let path = if path.starts_with(root) {
                    path.to_path_buf()
                } else {
                    path.canonicalize().ok()?
                };
                Some((path, h))
            })
            .collect();
        // Process a directory as soon as its sidecar digest is known. Only the
        // pending directories, IDs and changed records outlive this batch.
        // Commit once after a complete scan so cancellation cannot mark files missing.
        let mut queue = vec![(root.to_owned(), String::new())];
        let added = now();
        let mut seen = HashSet::new();
        let mut updates = Vec::new();
        let mut total = 0usize;
        let mut completed = 0usize;
        while let Some((dir, parent)) = queue.pop() {
            let children_start = queue.len();
            self.checkpoint(0)?;
            let mut batch = Vec::new();
            let mut sidecars = Vec::new();
            for (ordinal, entry) in fs::read_dir(&dir)?.enumerate() {
                self.checkpoint(ordinal)?;
                let entry = entry?;
                let path = entry.path();
                let kind = entry.file_type()?;
                if kind.is_symlink() {
                    continue;
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if entry.metadata()?.file_attributes() & 0x400 != 0 {
                        continue;
                    }
                }
                if kind.is_dir()
                    && source.recursive
                    && path.canonicalize()? == path
                    && path.starts_with(root)
                {
                    queue.push((path, String::new()));
                } else if kind.is_file() && path.to_str().is_some() {
                    if previews::is_video_file(&path) {
                        batch.push((path, stamp(&entry.metadata()?)));
                    } else if path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                        matches!(
                            s.to_ascii_lowercase().as_str(),
                            "nfo" | "png" | "jpg" | "jpeg" | "webp"
                        )
                    }) {
                        sidecars.push(format!("{}:{}", path.display(), stamp(&entry.metadata()?)));
                    }
                }
            }
            sidecars.sort_unstable();
            let digest = if sidecars.is_empty() {
                String::new()
            } else {
                key('d', &[&sidecars.join("|")])
            };
            for (_, parent_digest) in &mut queue[children_start..] {
                parent_digest.clone_from(&digest);
            }
            let has_sidecars = !digest.is_empty() || !parent.is_empty();
            let directories = completed + 1 + queue.len();
            let batch_size = batch.len();
            for (index, (path, stamp)) in batch.into_iter().enumerate() {
                self.checkpoint(total)?;
                total += 1;
                if index.is_multiple_of(64) {
                    let estimate = (90 * completed + 90 * index / batch_size) / directories;
                    self.progress.fetch_max(estimate as u8, Ordering::Relaxed);
                }
                let signature = format!("art2-{parent}-{digest}-{stamp}-{}", source.category);
                let locator = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("Invalid media path")?;
                let id = key('m', &[&source.id, locator]);
                seen.insert(id.clone());
                let prev = history.get(&path);
                let existing = {
                    let data = self.store.read()?;
                    if data.config.excluded.contains(&id) {
                        continue;
                    }
                    let row = data.records.get(&id);
                    if row.is_some_and(|r| {
                        r.signature == signature
                            && !r.missing
                            && prev.is_none_or(|h| {
                                r.position == (h.position * 1000.) as u64
                                    && r.duration == (h.duration * 1000.) as u64
                            })
                    }) {
                        continue;
                    }
                    row.cloned()
                };
                ensure!(path.canonicalize()? == path, "Media path changed");
                let mut entry = existing.unwrap_or_else(|| Record {
                    id,
                    source: source.id.clone(),
                    locator: locator.into(),
                    added,
                    name: clean(
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("Video"),
                        512,
                    ),
                    ..Default::default()
                });
                if entry.signature != signature {
                    let mut meta = if has_sidecars {
                        read_sidecars_in(&path, root)
                    } else {
                        openplayer_metadata::Metadata::default()
                    };
                    if entry.meta.tmdb_id.is_some() {
                        meta.fill_missing(&entry.meta);
                    }
                    meta.fill_missing(&parse_filename(path.to_str().unwrap()));
                    if matches!(source.category.as_str(), "course" | "课程") {
                        meta.kind = Kind::Course;
                        if meta.series.is_empty() {
                            meta.series = source.label.clone();
                        }
                    }
                    entry.meta = meta;
                    entry.signature = signature;
                }
                if let Some(h) = prev {
                    entry.position = (h.position * 1000.) as u64;
                    entry.duration = (h.duration * 1000.) as u64;
                }
                entry.missing = false;
                updates.push(entry);
            }
            completed += 1;
            self.progress
                .fetch_max((90 * completed / directories) as u8, Ordering::Relaxed);
        }
        self.commit(source, seen, updates, None)?;
        Ok(total)
    }

    pub fn commit(
        &self,
        mut source: Source,
        seen: HashSet<String>,
        updates: Vec<Record>,
        shows: Option<Shows>,
    ) -> Result<()> {
        self.checkpoint(0)?;
        source.status.clear();
        source.refreshed = now();
        self.store.change_checked(
            // The last checkpoint before opening redb handles pause requests.
            // Within the transaction, abort on cancellation without sleeping
            // while holding an exclusive handle on the catalog.
            || {
                ensure!(!self.cancelled.load(Ordering::Acquire), "Cancelled");
                Ok(())
            },
            |data, changes| {
                self.checkpoint(0)?;
                ensure!(
                    source.account.is_empty() || data.config.sources.contains_key(&source.account),
                    "Source removed"
                );
                for prev in data
                    .records
                    .values()
                    .filter(|r| r.source == source.id && !r.missing && !seen.contains(&r.id))
                {
                    let mut entry = prev.clone();
                    entry.missing = true;
                    changes.put(entry);
                }
                for mut row in updates {
                    if changes.config.excluded.contains(&row.id) {
                        continue;
                    }
                    if let Some(prev) = data.records.get(&row.id) {
                        row.manual_series = prev.manual_series;
                        if row.manual_series {
                            row.meta.series.clone_from(&prev.meta.series);
                            row.meta.season = prev.meta.season;
                            row.meta.episode = prev.meta.episode;
                        }
                        row.manual_title.clone_from(&prev.manual_title);
                        row.manual_notes.clone_from(&prev.manual_notes);
                        row.ai_title.clone_from(&prev.ai_title);
                        row.ai_notes.clone_from(&prev.ai_notes);
                        row.custom_cover.clone_from(&prev.custom_cover);
                        row.custom_backdrop.clone_from(&prev.custom_backdrop);
                        row.tags.clone_from(&prev.tags);
                        if prev.played > row.played {
                            row.position = prev.position;
                            row.duration = prev.duration;
                            row.played = prev.played;
                        }
                        if source.local() || !source.sync {
                            row.favorite = prev.favorite;
                            row.watched = prev.watched;
                        }
                    }
                    changes.put(row);
                }
                changes.shows = shows.map(|s| (source.id.clone(), s));
                changes.config.sources.insert(source.id.clone(), source);
                Ok(())
            },
        )?;
        self.progress.store(100, Ordering::Release);
        Ok(())
    }
}
