//! The registry is populated from validated, enabled manifests. Approvals and
//! grants live only in this process. Never take a caller identity from Wasm.
use super::{CatalogItem, CatalogPage, CatalogQuery, Source, Store, account_key, key};
use anyhow::{Context as _, Result, ensure};
use openplayer_plugin_sdk::{Permission, PluginManifest, SourceDeclaration};
use openplayer_sources::{Protocol, Provider, Registration};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

struct Plugin {
    root: PathBuf,
    id: String,
    approval: String,
    store: Arc<Store>,
    declarations: Vec<SourceDeclaration>,
    browser: bool,
    /// (account, recipient package+approval hash)
    grants: HashSet<(String, String)>,
    sessions: HashMap<String, Registration>,
}

impl Plugin {
    fn new(root: &Path, manifest: &PluginManifest, approval: &str) -> Self {
        Self {
            root: root.to_owned(),
            id: manifest.id.clone(),
            approval: approval.into(),
            store: Store::get(root, &manifest.id),
            declarations: manifest.media_sources.clone(),
            browser: manifest.permissions.contains(&Permission::BrowserSelection),
            grants: HashSet::new(),
            sessions: HashMap::new(),
        }
    }

    fn principal(&self) -> String {
        key('p', &[&self.id, &self.approval])
    }
    fn protocol(&self, id: &str) -> Option<Protocol> {
        self.declarations
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.protocol)
    }
}

type Registry = HashMap<PathBuf, Plugin>;
fn plugins() -> MutexGuard<'static, Registry> {
    static ENABLED: OnceLock<Mutex<Registry>> = OnceLock::new();
    ENABLED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn sync(root: &Path, enabled: Vec<Plugin>) {
    let mut registry = plugins();
    registry.retain(|_, old| {
        old.root != root
            || enabled
                .iter()
                .any(|p| p.id == old.id && p.approval == old.approval)
    });
    for plugin in enabled {
        registry.entry(plugin.store.path.clone()).or_insert(plugin);
    }
    let active = registry
        .values()
        .filter(|p| p.root == root)
        .map(Plugin::principal)
        .collect::<HashSet<_>>();
    for owner in registry.values_mut().filter(|p| p.root == root) {
        owner
            .grants
            .retain(|(_, consumer)| active.contains(consumer));
    }
}

impl super::super::PlayerView {
    pub(in crate::player::player_view) fn sync_source_plugins(&self) {
        let root = self.controller.plugin_directory();
        let mut enabled = Vec::new();
        if let Some(registry) = &self.plugins.registry {
            for manifest in registry.plugins() {
                if manifest.supports_source_browser()
                    && self.is_plugin_enabled(registry, &manifest.id)
                    && let Some(approval) = registry.approval_key(&manifest.id)
                {
                    enabled.push(Plugin::new(&root, manifest, approval));
                }
            }
        }
        sync(&root, enabled);
    }
}

pub(super) fn declared(store: &Store, id: &str) -> Result<Protocol> {
    plugins()
        .get(&store.path)
        .and_then(|p| p.protocol(id))
        .context("Source provider unavailable")
}

pub(super) fn supports(store: &Store, protocol: Protocol) -> bool {
    plugins()
        .get(&store.path)
        .is_some_and(|p| p.declarations.iter().any(|d| d.protocol == protocol))
}

pub(super) fn bind(
    store: &Store,
    account: &Source,
    provider: Arc<dyn Provider>,
) -> Result<Arc<dyn Provider>> {
    let mut plugins = plugins();
    let owner = plugins
        .get_mut(&store.path)
        .context("Source provider disabled")?;
    ensure!(
        owner
            .protocol(&account.declaration)
            .is_some_and(|p| p.as_str() == account.protocol),
        "Source declaration changed"
    );
    Ok(owner
        .sessions
        .entry(account.id.clone())
        .or_default()
        .bind(provider))
}

pub(super) fn revoke(store: &Store, account: &str) {
    if let Some(owner) = plugins().get_mut(&store.path) {
        owner.sessions.remove(account);
        owner.grants.retain(|(id, _)| id != account);
    }
}

pub(super) fn grant(store: &Store, account: &str, recipient: &str, allow: bool) -> Result<()> {
    let source = store.read()?.source(account)?.clone();
    ensure!(
        source.connection() && source.id == account_key(&source),
        "Invalid account"
    );
    let mut registry = plugins();
    let origin = registry
        .get(&store.path)
        .context("Source provider unavailable")?;
    let consumer = registry
        .values()
        .find(|p| p.root == origin.root && p.id == recipient && p.id != origin.id)
        .context("Recipient plugin unavailable")?
        .principal();
    let origin = registry
        .get_mut(&store.path)
        .context("Source provider unavailable")?;
    let grant = (account.to_owned(), consumer);
    if allow {
        origin.grants.insert(grant);
    } else {
        origin.grants.remove(&grant);
    }
    Ok(())
}

pub(in crate::player::player_view) fn has_browser_sources(root: &Path) -> bool {
    plugins()
        .values()
        .any(|p| p.root == root && p.browser && !p.declarations.is_empty())
}

#[derive(Clone, Copy)]
enum Reader<'a> {
    Browser(&'a Path),
    Plugin(&'a Store),
}

struct Route {
    owner: String,
    store: Arc<Store>,
    source: Source,
    id: String,
}

/// Snapshot only lightweight registrations under the registry lock. Reading
/// an index may involve disk I/O and must never block registration or unload.
fn routes(reader: Reader<'_>) -> Result<Vec<Route>> {
    let candidates = {
        let registry = plugins();
        let (root, consumer) = match reader {
            Reader::Browser(root) => (root, None),
            Reader::Plugin(store) => {
                let plugin = registry
                    .get(&store.path)
                    .context("Consumer plugin disabled")?;
                (plugin.root.as_path(), Some(plugin.principal()))
            }
        };
        registry
            .values()
            .filter_map(|owner| {
                if owner.root != root || owner.declarations.is_empty() {
                    return None;
                }
                let accounts = if let Some(id) = consumer.as_ref() {
                    let ids = owner
                        .grants
                        .iter()
                        .filter(|(_, caller)| caller == id)
                        .map(|(id, _)| id.clone())
                        .collect::<HashSet<_>>();
                    if ids.is_empty() {
                        return None;
                    }
                    Some(ids)
                } else if owner.browser {
                    None
                } else {
                    return None;
                };
                Some((
                    owner.id.clone(),
                    owner.store.clone(),
                    accounts,
                    owner.principal(),
                    consumer.clone().unwrap_or_default(),
                    owner.declarations.clone(),
                ))
            })
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    for (owner, store, granted, principal, consumer, declarations) in candidates {
        let data = store.read()?;
        for s in data
            .config
            .sources
            .values()
            .filter(|source| source.connection())
        {
            if s.status == "Reconnect"
                || s.id != account_key(s)
                || granted.as_ref().is_some_and(|ids| !ids.contains(&s.id))
                || !declarations
                    .iter()
                    .any(|d| d.id == s.declaration && d.protocol.as_str() == s.protocol)
            {
                continue;
            }
            out.push(Route {
                owner: owner.clone(),
                store: store.clone(),
                source: s.clone(),
                id: key('h', &[&principal, &consumer, &s.id]),
            });
        }
    }
    out.sort_by(|a, b| {
        a.source
            .label
            .cmp(&b.source.label)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

fn route(reader: Reader<'_>, id: &str) -> Result<Route> {
    routes(reader)?
        .into_iter()
        .find(|r| r.id == id)
        .context("Connection access revoked")
}

fn list(reader: Reader<'_>, query: &CatalogQuery, zh: bool) -> Result<CatalogPage> {
    if query.source.is_empty() {
        let available = routes(reader)?;
        return Ok(CatalogPage {
            total: available.len() as u32,
            items: available
                .into_iter()
                .skip(query.offset as usize)
                .take(super::limit(query))
                .map(|r| CatalogItem {
                    id: r.id,
                    title: r.source.label,
                    subtitle: r.source.protocol,
                    folder: true,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
    }
    let selected = route(reader, &query.source)?;
    let page = selected.store.remote_page(&selected.source, query, zh)?;
    // Check again on completion. Never send the owner's sources, settings,
    // approval details, credentials or raw server identifiers to another guest.
    route(reader, &query.source)?;
    Ok(CatalogPage {
        total: page.total,
        items: page
            .items
            .into_iter()
            .map(|mut item| {
                item.source.clone_from(&query.source);
                item
            })
            .collect(),
        ..Default::default()
    })
}

pub(super) fn shared(store: &Store, query: &CatalogQuery, zh: bool) -> Result<CatalogPage> {
    list(Reader::Plugin(store), query, zh)
}

pub(in crate::player::player_view) fn browse(
    root: &Path,
    query: &CatalogQuery,
    zh: bool,
) -> Result<CatalogPage> {
    list(Reader::Browser(root), query, zh)
}

pub(in crate::player::player_view) fn browser_source(
    root: &Path,
    id: &str,
) -> Result<(String, String)> {
    let selected = route(Reader::Browser(root), id)?;
    Ok((selected.owner, selected.source.id))
}

#[cfg(test)]
mod tests {
    use super::super::tests::add_account;
    use super::*;
    use openplayer_plugin_sdk::LocalizedText;

    #[test]
    fn registrations_scope_grants_to_an_approved_package_and_connection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("plugins");
        let package = |name: &str, approval: &str| {
            let mut manifest = PluginManifest {
                id: name.into(),
                ..Default::default()
            };
            if name == "demo.owner" {
                manifest.permissions.push(Permission::BrowserSelection);
                manifest.media_sources.push(SourceDeclaration {
                    id: "third-party".into(),
                    name: LocalizedText::new("Team", "团队"),
                    protocol: Protocol::Jellyfin,
                });
            }
            Plugin::new(&root, &manifest, approval)
        };
        let register = |approval: &str| {
            sync(
                &root,
                vec![
                    package("demo.owner", "one"),
                    package("demo.reader", approval),
                ],
            )
        };
        register("one");
        let owner = Store::get(&root, "demo.owner");
        let reader = Store::get(&root, "demo.reader");
        assert_eq!(declared(&owner, "third-party")?, Protocol::Jellyfin);
        assert!(declared(&reader, "third-party").is_err());
        let (a, fixture) = add_account(&owner, "demo-1")?;
        add_account(&owner, "demo-2")?;
        let handle = bind(&owner, &a, fixture)?;
        owner
            .sessions
            .lock()
            .unwrap()
            .insert(a.id.clone(), handle.clone());
        let query = CatalogQuery::default();
        let browser = browse(&root, &query, false)?;
        assert_eq!(browser.total, 2);
        assert_eq!(shared(&reader, &query, false)?.total, 0);
        grant(&owner, &a.id, "demo.reader", true)?;
        let entries = shared(&reader, &query, false)?;
        assert_eq!(entries.total, 1);
        let selected = CatalogQuery {
            source: entries.items[0].id.clone(),
            ..Default::default()
        };
        let page = shared(&reader, &selected, false)?;
        assert!(page.sources.is_empty() && page.options.is_empty());
        assert!(page.items[0].folder);
        assert!(browser_source(&root, &selected.source).is_err());
        grant(&owner, &a.id, "demo.reader", false)?;
        assert!(shared(&reader, &selected, false).is_err());
        grant(&owner, &a.id, "demo.reader", true)?;
        register("two");
        assert!(shared(&reader, &selected, false).is_err());
        assert!(handle.is_active());
        sync(&root, Vec::new());
        assert!(!handle.is_active());
        assert!(declared(&owner, "third-party").is_err());
        assert!(!has_browser_sources(&root));
        Ok(())
    }
}
