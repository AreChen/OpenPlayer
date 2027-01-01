//! API 3 document indexes. Only the approved view selects its own namespace.
use super::{Context, PlayerView, ViewEvent, Work, capability::Scope};
use crate::player::search;
use anyhow::{Context as _, Result, ensure};
use openplayer_plugin_runtime::PluginRegistry;
use openplayer_plugin_sdk::{IndexDocument, IndexHit, IndexRequest, IndexResult, IndexSort};
use openplayer_storage::index as db;
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    collections::HashMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak, atomic::Ordering},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(15);

fn database(root: &Path, plugin: &str) -> PathBuf {
    let digest = hex::encode(Sha256::digest(plugin.as_bytes()));
    root.with_file_name("plugin-data")
        .join(format!("{digest}.index.redb"))
}

// A closing session may have a pending worker. Never let two workers contend
// for the same redb file. Only explicit uninstall cleanup waits for a worker.
fn gate(path: &Path) -> Arc<Mutex<()>> {
    static ACTIVE: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
        LazyLock::new(Default::default);
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    active.retain(|_, gate| gate.strong_count() > 0);
    if let Some(gate) = active.get(path).and_then(Weak::upgrade) {
        return gate;
    }
    let gate = Arc::default();
    active.insert(path.to_owned(), Arc::downgrade(&gate));
    gate
}

fn check_path(path: &Path) -> Result<()> {
    let parent = path.parent().context("Missing index folder")?;
    for entry in [parent, path] {
        match fs::symlink_metadata(entry) {
            Ok(info) => {
                ensure!(
                    if entry == parent {
                        info.is_dir()
                    } else {
                        info.is_file()
                    },
                    "Invalid index location"
                );
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    ensure!(info.file_attributes() & 0x400 == 0, "Indirect index path");
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub(in crate::player::player_view::plugins) fn purge(root: &Path, plugin: &str) -> Result<()> {
    let path = database(root, plugin);
    let gate = gate(&path);
    let _access = gate.lock().unwrap_or_else(|e| e.into_inner());
    check_path(&path)?;
    if path.try_exists()? {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn execute(
    root: &Path,
    plugin: &str,
    request: IndexRequest,
    current: impl Fn() -> bool,
) -> Result<IndexResult> {
    request.validate().map_err(anyhow::Error::msg)?;
    ensure!(current(), "Cancelled");
    let path = database(root, plugin);
    let gate = gate(&path);
    let _access = gate.try_lock().ok().context("Index busy")?;
    check_path(&path)?;
    let store = db::Index::new(path, plugin);
    // Storage checks the guard at least every batch and before committing.
    // Deprioritize long scans under load without making a first page wait.
    let batches = Cell::new(0usize);
    let guard = || {
        let n = batches.get();
        batches.set(n + 1);
        if n > 0 && n.is_multiple_of(8) {
            let delay = openplayer_tasks::BACKGROUND
                .load()
                .scan_delay(n * db::MAX_BATCH);
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
        }
        current()
    };
    let response = match request {
        IndexRequest::Patch {
            collection,
            source,
            upserts,
            removals,
        } => {
            let rows = upserts
                .into_iter()
                .map(|row| db::Document {
                    id: row.id,
                    title: row.title,
                    text: row.text,
                    tags: row.tags,
                    order: row.order,
                })
                .collect::<Vec<_>>();
            IndexResult::Updated {
                revision: store.update(&collection, &source, &rows, &removals, guard)?,
            }
        }
        IndexRequest::ClearSource { collection, source } => IndexResult::Updated {
            revision: store.clear_source(&collection, &source, guard)?,
        },
        IndexRequest::Get {
            collection,
            source,
            id,
        } => IndexResult::Record {
            record: store
                .get(&collection, &source, &id)?
                .map(|row| IndexDocument {
                    id: row.id,
                    title: row.title,
                    text: row.text,
                    tags: row.tags,
                    order: row.order,
                }),
        },
        IndexRequest::Query { collection, query } => {
            let search = search::Query::new(&query.text);
            let query = db::Query {
                source: query.source,
                text: query.text,
                tag: query.tag,
                sort: match query.sort {
                    IndexSort::Newest => db::Sort::Newest,
                    IndexSort::Title => db::Sort::Title,
                },
                cursor: query.cursor,
                limit: query.limit.into(),
            };
            let page = store.query(&collection, &query, search.matcher(), guard)?;
            IndexResult::Page {
                revision: page.revision,
                items: page
                    .items
                    .into_iter()
                    .map(|hit| IndexHit {
                        id: hit.id,
                        source: hit.source,
                        title: hit.title,
                        order: hit.order,
                    })
                    .collect(),
                cursor: page.cursor,
                stale: page.stale,
            }
        }
    };
    ensure!(current(), "Cancelled");
    Ok(response)
}

impl super::Session {
    pub(in crate::player::player_view::plugins) fn cancel_index_job(&self) {
        if let Some(job) = &self.job
            && job.index_session.is_some()
        {
            job.cancelled.store(true, Ordering::Release);
        }
    }
}

fn authorized(registry: &PluginRegistry, plugin: &str, approval: &str, enabled: bool) -> bool {
    enabled
        && registry.approval_key(plugin) == Some(approval)
        && registry
            .plugin(plugin)
            .is_some_and(PluginRegistry::supports_index)
}

impl PlayerView {
    pub(super) fn index_granted(&self) -> bool {
        let (Some(view), Some(registry)) = (&self.plugins.view, &self.plugins.registry) else {
            return false;
        };
        authorized(
            registry,
            &view.plugin,
            &view.approval,
            self.is_plugin_enabled(registry, &view.plugin),
        )
    }

    pub(super) fn request_index(
        &mut self,
        request: IndexRequest,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            scope.valid(self) && self.index_granted(),
            "View permission changed"
        );
        let registry = self
            .plugins
            .registry
            .clone()
            .context("Registry unavailable")?;
        let view = self.plugins.view.as_mut().context("View closed")?;
        let plugin = view.plugin.clone();
        let root = self.controller.plugin_directory();
        let work = Arc::new(Work {
            index_session: Some((
                self.controller.media_generation(),
                self.controller.control_blocked(),
            )),
            ..Default::default()
        });
        view.job = Some(work.clone());
        let cancelled = work.cancelled.clone();
        let revoked = self.control.approval_epoch();
        let deadline = Instant::now() + TIMEOUT;
        let task = cx.background_executor().spawn(async move {
            let valid = || {
                !revoked.load(Ordering::Acquire)
                    && !cancelled.load(Ordering::Acquire)
                    && Instant::now() < deadline
            };
            let result = execute(&root, &plugin, request, valid)
                .and_then(|result| Ok(serde_json::to_string(&result)?));
            // Never pass storage paths, native errors or another view's data to Wasm.
            match result {
                _ if !valid() => ViewEvent::Cancelled,
                Ok(text) => ViewEvent::Completed { text },
                Err(_) => ViewEvent::Failed,
            }
        });
        cx.spawn(async move |this, cx| {
            let event = task.await;
            let _ = this.update(cx, |this, cx| {
                let current = scope.valid(this)
                    && this.index_granted()
                    && this
                        .plugins
                        .registry
                        .as_ref()
                        .is_some_and(|r| Arc::ptr_eq(r, &registry))
                    && !work.cancelled.load(Ordering::Acquire);
                let Some(view) = this
                    .plugins
                    .view
                    .as_mut()
                    .filter(|v| v.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &work)))
                else {
                    return;
                };
                view.job = None;
                let event = if current { event } else { ViewEvent::Cancelled };
                let delivery = matches!(event, ViewEvent::Completed { .. }).then_some(scope);
                this.scoped_guest_event(event, delivery, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
