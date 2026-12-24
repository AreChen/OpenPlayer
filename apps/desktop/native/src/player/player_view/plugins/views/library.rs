//! The host resolves opaque media IDs. Guests see names and progress only.
mod bridge;
pub(super) use bridge::Active;
#[cfg(test)]
mod checks;
mod engine;
pub(in crate::player::player_view) mod playback;
mod query;
pub(in crate::player::player_view) mod remote;
mod scan;
pub(super) mod selection;
mod store;
mod tasks;
mod tools;
pub(in crate::player::player_view::plugins) use playback::Playing;
mod backup;
mod images;
mod matching;
mod stream;
use super::*;
use crate::{playback_store::PlaybackHistoryEntry, player::player_view::quick_open::previews};
use openplayer_plugin_sdk::{
    CatalogAction, CatalogItem, CatalogPage, CatalogQuery, CatalogRequest, Section,
};
use openplayer_plugin_sdk::{
    MediaList, MediaListItem, Permission, PluginManifest, ToolRequest, ToolResult,
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use scan::Scan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use store::{Record, Source, Store};
pub(in crate::player::player_view::plugins) use stream::AudioRelay;
pub(in crate::player::player_view::plugins) use stream::Relay;

const DATA: TableDefinition<&str, &[u8]> = TableDefinition::new("library");

pub(in crate::player::player_view::plugins) fn applies(m: &PluginManifest) -> bool {
    m.api_version == 3
        && m.permissions.contains(&Permission::MediaList)
        && m.permissions.contains(&Permission::Storage)
}

fn database(root: &Path, id: &str) -> PathBuf {
    let filename = format!("{}.redb", hex::encode(Sha256::digest(id.as_bytes())));
    root.with_file_name("plugin-data").join(filename)
}

pub(in crate::player::player_view::plugins) fn cancel_jobs(root: &Path, id: &str) {
    let store = Store::get(root, id);
    for job in store
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter_map(|w| w.upgrade())
    {
        job.cancelled.store(true, Ordering::Release);
    }
}

pub(in crate::player::player_view::plugins) fn purge(root: &Path, id: &str) -> Result<()> {
    cancel_jobs(root, id);
    let store = Store::get(root, id);
    if store.path.try_exists()? {
        let index = store.read()?;
        for source in index
            .config
            .sources
            .values()
            .filter(|s| s.connection() && s.authenticated && !s.endpoint.is_empty())
        {
            store.save_credential(&source.id, &source.endpoint, None)?;
        }
        if index.config.options.contains_key("tmdb") {
            store.save_credential("tmdb", "https://api.themoviedb.org", None)?;
        }
        drop(index);
        fs::remove_file(&store.path)?;
        for extension in ["artwork", "thumbnails"] {
            let directory = store.path.with_extension(extension);
            if directory.is_dir() && !directory.is_symlink() {
                fs::remove_dir_all(directory)?;
            }
        }
    }
    let path = database(root, id);
    if path.try_exists()? {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Library {
    pub(super) data: Option<String>,
    paths: BTreeMap<String, PathBuf>,
    #[serde(skip)]
    pub(super) selected: Option<(String, PathBuf)>,
}

impl Library {
    pub(super) fn load(root: &Path, id: &str) -> Result<Self> {
        let path = database(root, id);
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let db = Database::open(path)?;
        let txn = db.begin_read()?;
        let table = txn.open_table(DATA)?;
        // The new workspace owns its own data. Older plugin snapshots are not imported.
        let Some(entry) = table.get("workspace")? else {
            return Ok(Self::default());
        };
        Ok(serde_json::from_slice(entry.value())?)
    }

    pub(super) fn save(&mut self, root: &Path, id: &str, data: String) -> Result<()> {
        ensure!(data.len() <= 512 * 1024, "Library data is too large");
        let path = database(root, id);
        fs::create_dir_all(path.parent().unwrap())?;
        let db = Database::create(path)?;
        let txn = db.begin_write()?;
        let previous = self.data.replace(data);
        let result = (|| -> Result<()> {
            let encoded = serde_json::to_vec(self)?;
            txn.open_table(DATA)?
                .insert("workspace", encoded.as_slice())?;
            txn.commit()?;
            Ok(())
        })();
        if result.is_err() {
            self.data = previous;
        }
        result
    }

    pub(super) fn resolve(&self, id: &str) -> Result<PathBuf> {
        let path = self.paths.get(id).context("Unknown library item")?;
        ensure!(
            media_id(path) == id
                && path.canonicalize()? == *path
                && path.is_file()
                && previews::is_video_file(path),
            "Library item changed"
        );
        Ok(path.clone())
    }

    pub(super) fn remember(&mut self, folder: &Path, list: &MediaList) -> Result<()> {
        for item in &list.items {
            let path = folder.join(&item.name);
            ensure!(
                path.parent() == Some(folder) && media_id(&path) == item.id,
                "Invalid media ID"
            );
            self.paths.insert(item.id.clone(), path);
        }
        Ok(())
    }
}

fn media_id(path: &Path) -> String {
    format!(
        "m{}",
        hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))
    )
}

// Keep display order so the first visible card is served first. Each backend
// resolves these opaque handles against its own grants and image budget.
fn card_images(components: &[Component], limit: usize) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    components
        .iter()
        .flat_map(|component| match component {
            Component::Page { page } => page.items.as_slice(),
            Component::Shelf { items, .. } => items.as_slice(),
            Component::Spotlight { item, .. } => std::slice::from_ref(item),
            _ => &[],
        })
        .filter_map(|item| item.image.as_ref())
        .filter(|id| seen.insert(*id))
        .take(limit)
        .cloned()
        .collect()
}

impl Session {
    pub(super) fn request_posters(
        &mut self,
        cache: previews::PrivateCovers,
        cx: &mut Context<PlayerView>,
    ) {
        let Some(library) = self.library.as_ref() else {
            return;
        };
        let ids = card_images(
            &self.components,
            openplayer_plugin_sdk::MAX_PAGE_ITEMS.into(),
        );
        self.covers.retain(|id, image| {
            if ids.contains(id) {
                return true;
            }
            let image = image.clone();
            cx.defer(move |cx| cx.drop_image(image, None));
            false
        });
        let batch = Arc::new(());
        self.cover_batch = batch.clone();
        let pending = ids
            .into_iter()
            .filter(|id| !self.covers.contains_key(id))
            .filter_map(|id| library.paths.get(&id).map(|path| (id, path.clone())))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return;
        }
        cx.spawn(async move |view, cx| {
            let worker = previews::PreviewWorker::new(cache);
            for (id, path) in pending {
                if Arc::strong_count(&batch) < 2 {
                    break;
                }
                let valid = cx
                    .background_executor()
                    .spawn(async move {
                        (media_id(&path) == id && path.canonicalize().is_ok_and(|p| p == path))
                            .then_some((id, path))
                    })
                    .await;
                let Some((id, path)) = valid else { continue };
                let Some(reply) = worker.request(path, false, None) else {
                    continue;
                };
                let Some(image) = reply
                    .await
                    .ok()
                    .and_then(|frames| frames.into_iter().next())
                else {
                    continue;
                };
                let _ = view.update(cx, |this, cx| {
                    if !this.controller.private_session()
                        && let Some(v) = this
                            .plugins
                            .view
                            .as_mut()
                            .filter(|v| Arc::ptr_eq(&v.cover_batch, &batch))
                    {
                        v.covers.insert(id, image);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

pub(super) fn authorize(folder: &str, roots: &[PathBuf]) -> Result<PathBuf> {
    let path = Path::new(folder);
    ensure!(
        path.is_absolute()
            && roots.iter().any(|r| path.starts_with(r))
            && !path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
        "Invalid library folder"
    );
    let path = path.canonicalize()?;
    ensure!(
        roots.iter().any(|r| path.starts_with(r)) && path.is_dir(),
        "Folder is outside the selected scope"
    );
    Ok(path)
}

pub(super) fn scan(
    folder: &Path,
    offset: u32,
    limit: u16,
    history: &[PlaybackHistoryEntry],
    cancelled: &AtomicBool,
) -> Result<MediaList> {
    ensure!(
        folder.canonicalize()? == folder && (1..=256).contains(&limit),
        "Invalid library page"
    );
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        ensure!(!cancelled.load(Ordering::Relaxed), "Cancelled");
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && previews::is_video_file(&path) && path.to_str().is_some()
        {
            files.push(path);
        }
    }
    files.sort_unstable();
    let total = u32::try_from(files.len())?;
    let mut items = Vec::new();
    for path in files.into_iter().skip(offset as usize).take(limit as usize) {
        ensure!(!cancelled.load(Ordering::Relaxed), "Cancelled");
        ensure!(path.canonicalize()? == path, "Library item changed");
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("Invalid media name")?
            .to_owned();
        let record = history.iter().find(|h| {
            let previous = Path::new(&h.path);
            previous == path
                || (previous.file_name() == path.file_name()
                    && previous.canonicalize().is_ok_and(|p| p == path))
        });
        items.push(MediaListItem {
            id: media_id(&path),
            name,
            position_ms: record.map_or(0, |r| (r.position * 1000.) as u64),
            duration_ms: record.map_or(0, |r| (r.duration * 1000.) as u64),
        });
    }
    Ok(MediaList { items, total })
}

struct Prepared {
    result: Value,
    play: Option<playback::PreparedMedia>,
}

struct LibraryJob {
    id: String,
    approval: String,
    registry: Arc<crate::plugins::PluginRegistry>,
    root: PathBuf,
    policy: crate::player::player_view::control::Policy,
    history: Arc<Vec<PlaybackHistoryEntry>>,
    cancel: Arc<AtomicBool>,
    generation: u64,
    lang: &'static str,
}

impl LibraryJob {
    fn check(&self, view: &PlayerView) -> Result<()> {
        let policy = &view.control.policy;
        ensure!(
            !self.cancel.load(Ordering::Acquire)
                && !view.plugins.busy
                && !view.controller.control_blocked()
                && self.generation == view.controller.media_generation()
                && view
                    .plugins
                    .registry
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(r, &self.registry))
                && view.is_plugin_enabled(&self.registry, &self.id)
                && self.registry.approval_key(&self.id) == Some(self.approval.as_str())
                && policy.roots == self.policy.roots,
            "Library access changed or cancelled"
        );
        Ok(())
    }

    fn prepare(&self, req: ToolRequest) -> Result<Prepared> {
        let id = &self.id;
        let manifest = self.registry.plugin(id).context("Unknown plugin")?;
        ensure!(
            applies(manifest) && manifest.ai.as_ref().is_some_and(|ai| ai.supported),
            "Not an AI-enabled library"
        );
        let tool = manifest
            .validate_request(&req)
            .map_err(anyhow::Error::msg)?;
        ensure!(!self.cancel.load(Ordering::Acquire), "Cancelled");
        let name = req.tool.clone();
        let response = self.registry.dispatch_tool_view(
            id,
            &self.approval,
            ViewRequest {
                action: tool.action.clone(),
                chinese: self.lang == "zh-CN",
                locale: Some(self.lang.into()),
                event: ViewEvent::Tool { request: req },
                ..Default::default()
            },
        )?;
        let request = match (response.result, response.command) {
            (Some(ToolResult::Accepted), Some(ViewCommand::Catalog { request })) => request,
            (Some(ToolResult::Failed { message }), _) => anyhow::bail!("{message}"),
            _ => anyhow::bail!("Unsupported library response"),
        };
        let store = Store::get(&self.root, id);
        let network = tool.permissions.contains(&Permission::Network);
        let job = Arc::new(Work {
            cancelled: self.cancel.clone(),
            ..Default::default()
        });
        let _guard = tasks::register(&store, &request.action, &job)?;
        let scan = Scan {
            store: &store,
            cancelled: &job.cancelled,
            progress: &job.progress,
            history: &self.history,
        };
        let ctx = engine::Request {
            scan,
            private: false,
            lang: self.lang,
            picked: None,
            secret: None,
            roots: Some(&self.policy.roots),
            network,
        };
        let (play, page) = if let CatalogAction::Play { id, restart } = &request.action {
            ctx.check_scope()?;
            (
                Some(playback::prepare(
                    &store,
                    id,
                    *restart,
                    network,
                    &request.query.source,
                    false,
                )?),
                CatalogPage::default(),
            )
        } else {
            (None, ctx.run(&request)?)
        };
        let result = tools::output(&name, &request, &page)?;
        tool.validate_output(&result).map_err(anyhow::Error::msg)?;
        Ok(Prepared { play, result })
    }

    fn finish(
        self,
        prepared: Prepared,
        view: &mut PlayerView,
        cx: &mut Context<PlayerView>,
    ) -> Result<Value> {
        self.check(view)?;
        if let Some(media) = prepared.play {
            view.play_catalog_media(media, self.id, cx)?;
        } else if view.plugins.view.as_ref().is_some_and(|s| {
            s.plugin == self.id && !s.working && s.job.is_none() && s.inputs.is_empty()
        }) {
            view.guest_event(ViewEvent::Open, cx);
        }
        Ok(prepared.result)
    }
}

impl PlayerView {
    pub(in crate::player::player_view) fn library_tool(
        &mut self,
        id: &str,
        req: ToolRequest,
        cancel: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Result<gpui::Task<openplayer_control::Reply>, String> {
        let job = LibraryJob {
            id: id.to_owned(),
            approval: self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.approval_key(id))
                .ok_or("Library unavailable")?
                .to_owned(),
            registry: self.plugins.registry.clone().ok_or("Missing registry")?,
            root: self.controller.plugin_directory(),
            policy: self.control.policy.clone(),
            generation: self.controller.media_generation(),
            history: self.controller.plugin_history(),
            lang: locale::resolve_language(&self.ui.language),
            cancel,
        };
        job.check(self).map_err(|e| e.to_string())?;
        let work = cx.background_executor().spawn(async move {
            let prepared = job.prepare(req);
            (job, prepared)
        });
        Ok(cx.spawn(async move |this, cx| {
            let (job, prepared) = work.await;
            let prepared = prepared.map_err(|e| e.to_string())?;
            this.update(cx, |view, cx| job.finish(prepared, view, cx))
                .map_err(|_| "Window closed")?
                .map_err(|e| e.to_string())
        }))
    }
}

#[cfg(all(test, windows))]
pub(in crate::player::player_view) fn scan_fixture(
    cx: &gpui::AsyncApp,
) -> Result<Option<gpui::Task<Result<()>>>> {
    if std::env::var_os("OPENPLAYER_SCAN_FIXTURE").is_none() {
        return Ok(None);
    }
    let profile = PathBuf::from(std::env::var_os("APPDATA").context("Missing fixture root")?);
    let dir = profile.join("fixtures");
    ensure!(dir.is_dir(), "Missing scan fixtures");
    let task = cx.background_executor().spawn(async move {
        let started = std::time::Instant::now();
        let store = Store::get(&profile.join("plugins"), "test.catalog");
        let job = Work::default();
        let scan = Scan {
            store: &store,
            cancelled: &job.cancelled,
            progress: &job.progress,
            history: &[],
        };
        let count = scan.local(scan::local_source(&dir, "Fixture", "", true)?)?;
        eprintln!("CADENCE scanned {count} files in {:?}", started.elapsed());
        ensure!(count > 0, "Empty fixture");
        Ok(())
    });
    Ok(Some(task))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_images_include_every_layout_once_in_display_order() {
        let card = |name: &str, image: &str| {
            serde_json::from_value(json!({"id": name, "title": name, "image": image})).unwrap()
        };
        let components = [
            Component::Spotlight {
                item: card("hero", "a"),
                summary: String::new(),
                action: String::new(),
            },
            Component::Shelf {
                id: "recent".into(),
                title: "Recent".into(),
                landscape: true,
                items: vec![card("first", "a"), card("second", "b")],
            },
            Component::Page {
                page: openplayer_plugin_sdk::NativePage {
                    page: "titles".into(),
                    title: "All".into(),
                    layout: openplayer_plugin_sdk::PageLayout::List {},
                    offset: 0,
                    total: 1,
                    items: vec![card("third", "c")],
                },
            },
        ];
        assert_eq!(card_images(&components, 2), ["a", "b"]);
        assert_eq!(card_images(&components, 64), ["a", "b", "c"]);
    }

    #[test]
    #[ignore = "set OPENPLAYER_TEST_LIBRARY to the independent media library .opplugin"]
    fn independent_library_scan_query_edit_and_play_request() -> Result<()> {
        use crate::plugins::PluginRegistry;
        use openplayer_plugin_runtime::catalog::LocalPackage;
        let package = std::env::var_os("OPENPLAYER_TEST_LIBRARY").context("Missing package")?;
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("plugins");
        let media = dir.path().join("media");
        fs::create_dir(&media)?;
        fs::write(media.join("Lighthouse S01E01.mp4"), [])?;
        fs::write(media.join("Lighthouse S01E02.mp4"), [])?;
        let folder = media.canonicalize()?;
        let package = LocalPackage::read(Path::new(&package))?;
        let id = package.manifest().id.clone();
        PluginRegistry::default().install_local(&root, package)?;
        let registry = Arc::new(PluginRegistry::load(&root));
        let mut job = LibraryJob {
            approval: registry
                .approval_key(&id)
                .context("Missing approval")?
                .to_string(),
            id,
            root,
            registry,
            policy: crate::player::player_view::control::Policy {
                roots: vec![folder.clone()],
                ..Default::default()
            },
            history: Arc::default(),
            cancel: Arc::default(),
            generation: 0,
            lang: "en-US",
        };
        let request = |tool: &str, input| ToolRequest {
            tool: tool.into(),
            input,
        };
        let preview = job.prepare(request(
            "scan",
            json!({"folder":folder,"offset":0,"limit":1}),
        ))?;
        assert_eq!(preview.result["scanned"], 2);
        let search = request("search", json!({"query":"Lighthouse","offset":0}));
        let found = job.prepare(search.clone())?;
        assert_eq!(found.result["total"], 2);
        let id = found.result["items"][0]["id"].clone();
        let detail = job.prepare(request("details", json!({"id":id})))?;
        assert!(
            detail.result["mediaId"]
                .as_str()
                .is_some_and(|s| s.len() == 65)
        );
        job.prepare(request(
            "annotate",
            json!({"id":id,"title":"Episode 1","summary":"First entry"}),
        ))?;
        let play = job.prepare(request("play", json!({"id":id})))?;
        assert!(play.play.is_some());
        let sources = job.prepare(request("sources", json!({})))?;
        assert_eq!(sources.result["total"], 1);
        let store = Store::get(&job.root, &job.id);
        store.update(id.as_str().unwrap(), |row| {
            row.manual_title = Some("Keep".into());
            Ok(())
        })?;
        assert!(
            job.prepare(request(
                "annotate",
                json!({"id":id,"title":"Replace","summary":"New"})
            ))
            .is_err()
        );
        job.policy.roots.clear();
        assert!(job.prepare(search).is_err());
        Ok(())
    }

    #[test]
    fn workspace_starts_empty_even_when_a_legacy_snapshot_exists() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("plugins");
        let path = database(&root, "example.a");
        fs::create_dir_all(path.parent().unwrap())?;
        {
            let db = Database::create(&path)?;
            let txn = db.begin_write()?;
            txn.open_table(DATA)?
                .insert("snapshot", b"obsolete".as_slice())?;
            txn.commit()?;
        }
        let mut state = Library::load(&root, "example.a")?;
        assert!(state.data.is_none() && state.paths.is_empty());
        state.save(&root, "example.a", "new".into())?;
        assert_eq!(
            Library::load(&root, "example.a")?.data.as_deref(),
            Some("new")
        );
        Ok(())
    }

    #[test]
    fn library_data_is_isolated_persistent_and_independently_removable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("plugins");
        let mut state = Library::default();
        state.save(&root, "example.a", "a".repeat(512 * 1024))?;
        assert!(
            state
                .save(&root, "example.a", "b".repeat(512 * 1024 + 1))
                .is_err()
        );
        assert!(Library::load(&root, "example.b")?.data.is_none());
        state.save(&root, "example.b", "new".into())?;
        assert_eq!(
            Library::load(&root, "example.a")?.data.unwrap().len(),
            512 * 1024
        );
        purge(&root, "example.a")?;
        assert!(Library::load(&root, "example.a")?.data.is_none());
        assert_eq!(
            Library::load(&root, "example.b")?.data.as_deref(),
            Some("new")
        );
        Ok(())
    }

    #[test]
    fn scan_cancels_and_only_issues_playback_handles_for_selected_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join("authorized");
        fs::create_dir(&folder)?;
        for name in ["02.mkv", "01.mp4", "notes.txt"] {
            fs::write(folder.join(name), [])?;
        }
        let roots = [folder.canonicalize()?];
        assert!(authorize(dir.path().to_str().unwrap(), &roots).is_err());
        assert!(authorize(folder.join("../authorized").to_str().unwrap(), &roots).is_err());
        let path = authorize(roots[0].to_str().unwrap(), &roots)?;
        assert!(scan(&path, 0, 1, &[], &AtomicBool::new(true)).is_err());
        let page = scan(&path, 0, 1, &[], &AtomicBool::new(false))?;
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].name, "01.mp4");
        let id = &page.items[0].id;
        assert_eq!(id.len(), 65);
        let mut state = Library::default();
        state.remember(&path, &page)?;
        assert_eq!(state.resolve(id)?, path.join("01.mp4"));
        assert!(state.resolve("02.mkv").is_err());
        fs::remove_file(path.join("01.mp4"))?;
        assert!(state.resolve(id).is_err());
        Ok(())
    }
}
