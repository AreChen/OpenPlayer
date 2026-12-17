//! The host resolves opaque media IDs. Guests see names and progress only.
use super::*;
use crate::{playback_store::PlaybackHistoryEntry, player::player_view::quick_open::previews};
use openplayer_plugin_sdk::{
    MediaList, MediaListItem, Permission, PluginManifest, ToolRequest, ToolResult,
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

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

pub(in crate::player::player_view::plugins) fn purge(root: &Path, id: &str) -> Result<()> {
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
        let entry = table.get("snapshot")?.context("Missing library data")?;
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
                .insert("snapshot", encoded.as_slice())?;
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

impl Session {
    pub(super) fn request_posters(
        &mut self,
        cache: previews::PrivateCovers,
        cx: &mut Context<PlayerView>,
    ) {
        let Some(library) = self.library.as_ref() else {
            return;
        };
        let ids = self
            .components
            .iter()
            .find_map(|c| match c {
                Component::Page { page } => Some(
                    page.items
                        .iter()
                        .filter_map(|v| v.image.as_ref())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        self.covers.retain(|id, image| {
            if ids.contains(&id) {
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
            .filter(|id| !self.covers.contains_key(*id))
            .filter_map(|id| library.paths.get(id).map(|path| (id.clone(), path.clone())))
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
    state: Library,
    result: Value,
    save: Option<String>,
    play: Option<String>,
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
    chinese: bool,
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
                && policy.plugins.get(&self.id) == Some(&self.approval)
                && policy.roots == self.policy.roots
                && policy.scopes == self.policy.scopes,
            "Library access changed or cancelled"
        );
        ensure!(
            !view
                .plugins
                .view
                .as_ref()
                .is_some_and(|v| v.plugin == self.id && (v.working || v.job.is_some())),
            "Library busy"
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
        let mut state = Library::load(&self.root, id)?;
        // The guest receives a complete snapshot. Do not pass it to an external
        // caller if any previously imported folder has since lost authorization.
        ensure!(
            !self.policy.roots.is_empty()
                && state.paths.values().all(|path| self
                    .policy
                    .roots
                    .iter()
                    .any(|r| path.starts_with(r))),
            "Library includes an unapproved folder"
        );
        ensure!(!self.cancel.load(Ordering::Acquire), "Cancelled");
        let response = self.registry.dispatch_tool_view(
            id,
            &self.approval,
            ViewRequest {
                action: tool.action.clone(),
                chinese: self.chinese,
                event: ViewEvent::Tool { request: req },
                preference: state.data.clone(),
                ..Default::default()
            },
        )?;
        let mut save = response.save;
        let mut play = None;
        let result = match (response.result, response.command) {
            (Some(ToolResult::Succeeded { output }), None) => output,
            (Some(ToolResult::Failed { message }), _) => anyhow::bail!("{message}"),
            (Some(ToolResult::Cancelled), _) => anyhow::bail!("Cancelled"),
            (
                Some(ToolResult::Accepted),
                Some(ViewCommand::ListMedia {
                    folder,
                    offset,
                    limit,
                }),
            ) => {
                let folder = authorize(&folder, &self.policy.roots)?;
                let history = if self.policy.scopes.contains("history")
                    && tool.permissions.contains(&Permission::PlaybackRead)
                {
                    self.history.as_slice()
                } else {
                    &[]
                };
                let list = scan(&folder, offset, limit, history, &self.cancel)?;
                let count = list.items.len() as u32;
                state.remember(&folder, &list)?;
                ensure!(!self.cancel.load(Ordering::Acquire), "Cancelled");
                let done = self.registry.dispatch_view(
                    id,
                    ViewRequest {
                        action: tool.action.clone(),
                        chinese: self.chinese,
                        event: ViewEvent::Completed {
                            text: serde_json::to_string(&list)?,
                        },
                        preference: state.data.clone(),
                        state: response.state,
                        ..Default::default()
                    },
                )?;
                ensure!(
                    done.command.is_none()
                        && done.save.is_some()
                        && tool.permissions.contains(&Permission::Storage),
                    "Library did not accept page"
                );
                save = done.save;
                json!({"scanned":count,"total":list.total,"nextOffset":offset.saturating_add(count)})
            }
            (Some(ToolResult::Accepted), Some(ViewCommand::PlayMedia { id: media })) => {
                play = Some(media);
                json!({"playing":true})
            }
            _ => anyhow::bail!("Unsupported library response"),
        };
        tool.validate_output(&result).map_err(anyhow::Error::msg)?;
        Ok(Prepared {
            state,
            result,
            play,
            save,
        })
    }

    fn finish(
        self,
        prepared: Prepared,
        view: &mut PlayerView,
        cx: &mut Context<PlayerView>,
    ) -> Result<Value> {
        self.check(view)?;
        let Prepared {
            mut state,
            result,
            play,
            save,
        } = prepared;
        ensure!(
            Library::load(&self.root, &self.id)?.data == state.data,
            "Library changed while processing"
        );
        if let Some(media) = play {
            let path = state.resolve(&media)?;
            view.controller
                .open_ordered(vec![path.to_string_lossy().into_owned()], false)?;
            view.after_command(cx);
        }
        if let Some(data) = save {
            state.save(&self.root, &self.id, data)?;
            if let Some(session) = view.plugins.view.as_mut().filter(|v| v.plugin == self.id) {
                state.selected = session.library.as_ref().and_then(|l| l.selected.clone());
                session.library = Some(state);
                view.guest_event(ViewEvent::Open, cx);
            }
        }
        Ok(result)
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
                .control
                .policy
                .plugins
                .get(id)
                .cloned()
                .ok_or("Library access revoked")?,
            registry: self.plugins.registry.clone().ok_or("Missing registry")?,
            root: self.controller.plugin_directory(),
            policy: self.control.policy.clone(),
            generation: self.controller.media_generation(),
            history: self.controller.plugin_history(),
            chinese: locale::resolve_language(&self.ui.language) == "zh-CN",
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

#[cfg(test)]
mod tests {
    use super::*;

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
            chinese: false,
        };
        let request = |tool: &str, input| ToolRequest {
            tool: tool.into(),
            input,
        };
        let mut preview = job.prepare(request(
            "scan",
            json!({"folder":folder,"offset":0,"limit":1}),
        ))?;
        assert_eq!(
            preview.result,
            json!({"scanned":1,"total":2,"nextOffset":1})
        );
        preview.state.save(
            &job.root,
            &job.id,
            preview.save.context("Missing checkpoint")?,
        )?;
        let search = request("search", json!({"query":"","offset":0}));
        let found = job.prepare(search.clone())?;
        assert_eq!(found.result["total"], 1);
        let id = found.result["items"][0]["id"].clone();
        let mut edited = job.prepare(request(
            "annotate",
            json!({"id":id,"title":"Episode 1","summary":"First entry"}),
        ))?;
        edited
            .state
            .save(&job.root, &job.id, edited.save.context("Missing edit")?)?;
        let play = job.prepare(request("play", json!({"id":id})))?;
        assert_eq!(
            play.state.resolve(&play.play.unwrap())?,
            folder.join("Lighthouse S01E01.mp4")
        );
        let page = job.registry.dispatch_view(
            &job.id,
            ViewRequest {
                action: "open".into(),
                preference: play.state.data,
                ..Default::default()
            },
        )?;
        assert!(
            page.components
                .iter()
                .any(|c| matches!(c,Component::Page{page} if page.total==1))
        );
        job.policy.roots.clear();
        assert!(job.prepare(search).is_err());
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
