//! Host-owned picker for the export editor. Search the existing index without
//! opening a file, signing a URL, starting playback or touching watch history.
use super::*;
use crate::player::{player_view::plugins::exports::Media, search::Query};

pub const PAGE: usize = 8;

#[derive(Clone)]
pub struct Catalog {
    store: Arc<Store>,
    plugin: String,
    approval: String,
    network: bool,
}

#[derive(Clone)]
pub struct Hit {
    pub label: String,
    owner: Catalog,
    id: String,
    signature: String,
}

impl Catalog {
    pub fn enabled(view: &PlayerView) -> Vec<Self> {
        let Some(registry) = view.plugins.registry.as_ref() else {
            return vec![];
        };
        let root = view.controller.plugin_directory();
        let mut list: Vec<_> = registry
            .plugins()
            .filter(|m| applies(m) && view.is_plugin_enabled(registry, &m.id))
            .filter_map(|m| {
                Some(Self {
                    store: Store::get(&root, &m.id),
                    plugin: m.id.clone(),
                    approval: registry.approval_key(&m.id)?.to_owned(),
                    network: m.permissions.contains(&Permission::Network),
                })
            })
            .collect();
        list.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        list
    }

    fn valid(&self, view: &PlayerView) -> bool {
        view.plugins.registry.as_ref().is_some_and(|r| {
            r.approval_key(&self.plugin) == Some(&self.approval)
                && view.is_plugin_enabled(r, &self.plugin)
        })
    }
}

pub fn search(catalogs: &[Catalog], text: &str, mut offset: usize) -> Result<Vec<Hit>> {
    let query = Query::new(text);
    let mut hits = Vec::with_capacity(PAGE + 1);
    for catalog in catalogs {
        let data = catalog.store.read()?;
        for id in data.newest.iter() {
            let row = &data.records[id];
            if row.missing || (!query.is_empty() && !query.matches_index(&row.search)) {
                continue;
            }
            let Some(source) = data.config.sources.get(&row.source) else {
                continue;
            };
            if !source.local() && !catalog.network {
                continue;
            }
            if offset > 0 {
                offset -= 1;
                continue;
            }
            let display = row.display(source, false, false);
            hits.push(Hit {
                label: format!("{} · {}", display.title, source.label),
                owner: catalog.clone(),
                id: row.id.clone(),
                signature: row.signature.clone(),
            });
            if hits.len() > PAGE {
                return Ok(hits);
            }
        }
    }
    Ok(hits)
}

impl Hit {
    pub fn valid(&self, view: &PlayerView) -> bool {
        self.owner.valid(view)
    }
    pub fn resolve(&self) -> Result<Media> {
        let store = &self.owner.store;
        let (source, record) = {
            let data = store.read()?;
            let row = data.entry(&self.id)?;
            ensure!(
                !row.missing && row.signature == self.signature,
                "Library item changed"
            );
            (data.source(&row.source)?.clone(), row.clone())
        };
        if source.local() {
            return Ok(Media::File(source.path(&record)?));
        }
        ensure!(self.owner.network, "Network access disabled");
        let provider = store.provider(&source)?;
        let stream = provider.resolve(&record.locator, false).or_else(|e| {
            if source.transcode {
                provider.resolve(&record.locator, true)
            } else {
                Err(e)
            }
        })?;
        Ok(Media::Library(Arc::new(Relay::start(stream)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_picker_pages_and_rechecks_the_selected_record() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let source = scan::local_source(&root, "A", "series", true)?;
        let store = Store::get(&root.join("plugins"), "picker.test");
        store.change(|_, delta| {
            delta
                .config
                .sources
                .insert(source.id.clone(), source.clone());
            for n in 0..(PAGE + 2) {
                let name = format!("蜡笔小新 {n}.mkv");
                fs::write(root.join(&name), b"fixture")?;
                delta.put(Record {
                    name: name.clone(),
                    locator: name.clone(),
                    id: store::key('m', &[&source.id, &name]),
                    source: source.id.clone(),
                    added: n as u64,
                    ..Default::default()
                });
            }
            Ok(())
        })?;
        let catalogs = [Catalog {
            store: store.clone(),
            plugin: "picker.test".into(),
            approval: "test".into(),
            network: false,
        }];
        let first = search(&catalogs, "lbxx", 0)?;
        assert_eq!(first.len(), PAGE + 1);
        let next = search(&catalogs, "lbxx", PAGE)?;
        assert_eq!(next.len(), 2);
        assert_eq!(first[PAGE].id, next[0].id);
        let hit = &first[0];
        assert!(matches!(hit.resolve()?, Media::File(_)));
        let before = store.read()?.entry(&hit.id)?.played;
        assert_eq!(before, 0);
        store.update(&hit.id, |row| {
            row.signature = "new".into();
            Ok(())
        })?;
        assert!(hit.resolve().is_err());
        Ok(())
    }
}
