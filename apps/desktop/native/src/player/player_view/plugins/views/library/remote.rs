//! Host-owned remote sessions and navigation. A guest receives display metadata
//! and opaque folder keys scoped to the chosen account.
mod index;
mod registry;
pub(in crate::player::player_view) use registry::{browse, browser_source, has_browser_sources};
#[cfg(test)]
mod tests;
mod vault;

use super::{
    CatalogAction, CatalogItem, CatalogPage, CatalogQuery, CatalogRequest, Record, Scan, Section,
    Source, Store,
    store::{clean, key, now},
};
use anyhow::{Context as _, Result, ensure};
use openplayer_sources::{
    Connection, Error, Protocol, Provider, discover_jellyfin, endpoint, login,
};
use std::{collections::HashSet, sync::Arc};

fn account_key(source: &Source) -> String {
    key(
        's',
        &[
            &source.declaration,
            &source.protocol,
            &source.endpoint,
            &source.username,
        ],
    )
}

fn authenticate(store: &Store, account: &Source, secret: String) -> Result<Arc<dyn Provider>> {
    let protocol = registry::declared(store, &account.declaration)?;
    ensure!(
        protocol.as_str() == account.protocol,
        "Source declaration changed"
    );
    if protocol == Protocol::Plugin {
        return registry::planned(store, account, &secret);
    }
    Ok(Arc::from(login(&Connection {
        protocol,
        endpoint: account.endpoint.clone(),
        username: account.username.clone(),
        secret,
    })?))
}

impl Store {
    fn account(&self, source: &Source) -> Result<Source> {
        ensure!(!source.local(), "Expected a remote account");
        let id = if source.connection() {
            &source.id
        } else {
            &source.account
        };
        let account = self.visible(None)?.source(id)?.clone();
        ensure!(
            account.connection()
                && account.id == account_key(&account)
                && account.protocol == source.protocol
                && account.declaration == source.declaration
                && account.status != "Reconnect",
            "Reconnect the source"
        );
        Ok(account)
    }

    pub fn provider(&self, source: &Source) -> Result<Arc<dyn Provider>> {
        let account = self.account(source)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| anyhow::anyhow!("Session unavailable"))?;
        if let Some(session) = sessions.get(&account.id).filter(|s| s.is_active()) {
            return Ok(session.clone());
        }
        let secret = if account.authenticated {
            self.credential(&account.id, &account.endpoint)?
                .context("Reconnect the source")?
        } else {
            String::new()
        };
        let provider = registry::bind(self, &account, authenticate(self, &account, secret)?)?;
        sessions.insert(account.id, provider.clone());
        Ok(provider)
    }

    fn forget_session(&self, id: &str) {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    fn folder(&self, account: &str, token: &str) -> Result<String> {
        if token.is_empty() {
            return Ok(String::new());
        }
        self.remote_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token)
            .filter(|(owner, path)| owner == account && token == key('r', &[owner, path, "folder"]))
            .map(|(_, path)| path.to_owned())
            .context("Reopen the remote folder")
    }

    fn connect(
        &self,
        mut account: Source,
        secret: Option<&str>,
        query: &CatalogQuery,
        lang: &'static str,
    ) -> Result<CatalogPage> {
        let existing = self.read()?.config.sources.get(&account.id).cloned();
        let old = if existing.as_ref().is_some_and(|s| {
            s.authenticated
                && s.endpoint == account.endpoint
                && s.username == account.username
                && s.declaration == account.declaration
                && s.protocol == account.protocol
        }) {
            self.credential(&account.id, &account.endpoint)?
        } else {
            None
        };
        let current = secret.filter(|s| !s.is_empty()).or(old.as_deref());
        ensure!(
            current.is_some() || !existing.as_ref().is_some_and(|s| s.authenticated),
            "Reconnect with your credentials"
        );
        account.authenticated = current.is_some();
        let provider = authenticate(self, &account, current.unwrap_or_default().to_owned())?;
        // Verify access to the selected API before replacing a working login.
        let root = provider.list("", 0, limit(query))?;
        let provider = registry::bind(self, &account, provider)?;
        ensure!(
            root.items.iter().all(|i| i.id.len() <= 8192),
            "Remote identifier too long"
        );
        if old.as_deref() != current {
            self.save_credential(&account.id, &account.endpoint, current)?;
        }
        let change = self.change(|_, patch| {
            ensure!(
                patch.config.sources.get(&account.id) == existing.as_ref(),
                "Connection changed"
            );
            patch
                .config
                .sources
                .insert(account.id.clone(), account.clone());
            for child in patch.config.sources.values_mut().filter(|s| {
                s.account == account.id
                    && s.protocol == account.protocol
                    && s.declaration == account.declaration
                    && s.id == key('s', &[&account.id, &s.root])
            }) {
                child.endpoint.clone_from(&account.endpoint);
                child.username.clone_from(&account.username);
                child.authenticated = account.authenticated;
                child.status.clear();
            }
            Ok(())
        });
        if let Err(err) = change {
            if old.as_deref() != current {
                self.save_credential(&account.id, &account.endpoint, old.as_deref())?;
            }
            return Err(err);
        }
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(account.id.clone(), provider);
        self.remote_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, (owner, _)| owner != &account.id);
        let mut page = self.navigation(&account, root, lang)?;
        page.message = crate::player::locale::label(lang, "library.connected").into();
        Ok(page)
    }

    fn remote_page(
        &self,
        account: &Source,
        query: &CatalogQuery,
        lang: &'static str,
    ) -> Result<CatalogPage> {
        let parent = self.folder(&account.id, &query.group)?;
        let fetch = || {
            let provider = self.provider(account)?;
            if parent.is_empty() && !query.text.trim().is_empty() {
                return Ok::<_, anyhow::Error>(provider.search(
                    query.text.trim(),
                    query.offset as usize,
                    limit(query),
                )?);
            }
            Ok(provider.list(&parent, query.offset as usize, limit(query))?)
        };
        let listing = match fetch() {
            Err(e) if e.downcast_ref::<Error>() == Some(&Error::Unauthorized) => {
                self.forget_session(&account.id);
                fetch()?
            }
            result => result?,
        };
        self.navigation(account, listing, lang)
    }

    fn navigation(
        &self,
        account: &Source,
        listing: openplayer_sources::Page,
        lang: &'static str,
    ) -> Result<CatalogPage> {
        let mut page = self.read()?.page(
            &CatalogQuery {
                section: Section::Remote,
                ..Default::default()
            },
            lang,
        )?;
        page.options
            .insert("remoteSource".into(), account.id.clone());
        page.total = listing.total.try_into().unwrap_or(u32::MAX);
        let mut folders = self.remote_paths.lock().unwrap_or_else(|e| e.into_inner());
        if folders.len() + listing.items.len() > 4096 {
            folders.clear();
        }
        for item in listing.items {
            ensure!(item.id.len() <= 8192, "Remote identifier too long");
            let id = key(
                'r',
                &[
                    &account.id,
                    &item.id,
                    if item.is_folder { "folder" } else { "file" },
                ],
            );
            let unavailable = !item.is_folder && !index::playable(account, &item);
            if !unavailable {
                folders.insert(id.clone(), (account.id.clone(), item.id));
            }
            page.items.push(CatalogItem {
                group: id.clone(),
                id,
                folder: item.is_folder,
                unavailable,
                title: clean(&item.name, 384),
                subtitle: clean(&item.kind, 64),
                source: account.id.clone(),
                ..Default::default()
            });
        }
        Ok(page)
    }

    pub fn resolve_remote(
        &self,
        account: &str,
        opaque_id: &str,
        private: bool,
    ) -> Result<(Source, Record)> {
        let locator = self
            .remote_paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(opaque_id)
            .filter(|(owner, path)| {
                owner == account && opaque_id == key('r', &[owner, path, "file"])
            })
            .map(|(_, path)| path.clone())
            .context("Reopen the remote file")?;
        let source = {
            let data = self.read()?;
            let source = data.source(account)?;
            ensure!(source.connection(), "Select a server");
            // Prefer an imported entry so direct browsing and watching from the
            // library do not create independent progress for the same file.
            for library in data
                .config
                .sources
                .values()
                .filter(|s| s.account == account)
                .chain([source])
            {
                let id = key('m', &[&library.id, &locator]);
                if let Some(record) = data.records.get(&id).filter(|r| !r.missing) {
                    return Ok((library.clone(), record.clone()));
                }
            }
            source.clone()
        };
        let item = self.provider(&source)?.metadata(&locator)?;
        ensure!(
            !item.is_folder && index::playable(&source, &item) && item.id == locator,
            "Unavailable media"
        );
        let mut row = Record {
            id: key('m', &[account, &locator]),
            source: account.to_owned(),
            locator,
            added: now(),
            meta: index::details(&source, &item),
            name: clean(&item.name, 512),
            duration: item.duration_ms.unwrap_or_default(),
            has_poster: item.has_poster,
            series_id: item.series_id,
            season_id: item.season_id,
            ..Default::default()
        };
        if source.sync {
            row.favorite = item.favorite;
            row.position = item.position_ms;
            row.watched = item.watched;
        }
        if !private {
            self.change(|old, changes| {
                ensure!(old.source(account)? == &source, "Connection changed");
                if !changes.config.excluded.contains(&row.id) {
                    changes.put(row.clone());
                }
                Ok(())
            })?;
        }
        Ok((source, row))
    }

    fn remove_source(&self, id: &str) -> Result<()> {
        let source = self.read()?.source(id)?.clone();
        if source.connection() {
            if source.authenticated
                && !source.endpoint.is_empty()
                && account_key(&source) == source.id
            {
                self.save_credential(id, &source.endpoint, None)?;
            }
            registry::revoke(self, id);
            self.forget_session(id);
            self.remote_paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|_, (owner, _)| owner != id);
        }
        self.change(|old, patch| {
            let mut removed = HashSet::from([id.to_owned()]);
            if source.connection() {
                removed.extend(
                    old.config
                        .sources
                        .values()
                        .filter(|s| s.account == id)
                        .map(|s| s.id.clone()),
                );
            }
            patch.config.sources.retain(|id, _| !removed.contains(id));
            for row in old.records.values().filter(|r| removed.contains(&r.source)) {
                patch.remove(&row.id);
            }
            Ok(())
        })
    }
}

fn limit(query: &CatalogQuery) -> usize {
    if query.limit == 0 {
        36
    } else {
        query.limit.min(128) as usize
    }
}

pub(super) fn handle(
    scan: &Scan<'_>,
    request: &CatalogRequest,
    secret: Option<&str>,
    lang: &'static str,
) -> Result<CatalogPage> {
    let store = scan.store;
    let mut query = request.query.clone();
    let message = match &request.action {
        CatalogAction::Connect {
            protocol: kind,
            endpoint: address,
            username,
            label,
        } => {
            let kind = kind.to_ascii_lowercase();
            let protocol = registry::declared(store, &kind)?;
            let url = endpoint(address)?;
            let mut account = Source {
                declaration: kind,
                protocol: protocol.as_str().into(),
                endpoint: url.to_string(),
                username: username.trim().to_owned(),
                label: clean(
                    if label.trim().is_empty() {
                        url.host_str().unwrap_or("Server")
                    } else {
                        label
                    },
                    128,
                ),
                sync: protocol == Protocol::Jellyfin,
                recursive: true,
                ..Default::default()
            };
            account.id = account_key(&account);
            if let Some(old) = store.read()?.config.sources.get(&account.id) {
                account.sync = old.sync;
                account.transcode = old.transcode;
                if label.trim().is_empty() {
                    account.label.clone_from(&old.label);
                }
            }
            return store.connect(account, secret, &query, lang);
        }
        CatalogAction::Test { source } => {
            let source = store.read()?.source(source)?.clone();
            if source.local() {
                ensure!(
                    std::path::Path::new(&source.root).is_dir(),
                    "Folder offline"
                );
            } else {
                let account = store.account(&source)?;
                store.forget_session(&account.id);
                store.provider(&account)?.test()?;
            }
            crate::player::locale::label(lang, "library.available").to_owned()
        }
        CatalogAction::Discover => {
            ensure!(
                registry::supports(store, Protocol::Jellyfin),
                "Jellyfin discovery unavailable"
            );
            let candidates = discover_jellyfin()?;
            let mut page = store.read()?.page(
                &CatalogQuery {
                    section: Section::Sources,
                    ..Default::default()
                },
                lang,
            )?;
            page.items = candidates
                .into_iter()
                .map(|s| CatalogItem {
                    id: key('r', &[&s.endpoint]),
                    title: clean(&s.name, 128),
                    subtitle: s.endpoint,
                    original: "jellyfin".into(),
                    ..Default::default()
                })
                .collect();
            page.total = page.items.len() as u32;
            if page.total == 0 {
                page.message = crate::player::locale::label(lang, "library.noneFound").into();
            }
            return Ok(page);
        }
        CatalogAction::Read if query.section == Section::Remote => {
            if query.source.is_empty() || query.source.starts_with('h') {
                return registry::shared(store, &query, lang);
            }
            let source = store.read()?.source(&query.source)?.clone();
            let account = store.account(&source)?;
            return store.remote_page(&account, &query, lang);
        }
        CatalogAction::Configure { target, key, value }
            if matches!(key.as_str(), "share" | "unshare") =>
        {
            registry::grant(store, target, value, key == "share")?;
            crate::player::locale::label(lang, "library.access").to_owned()
        }
        CatalogAction::ImportRemote {
            source,
            parent,
            label,
            category,
        } => {
            let selected = store.read()?.source(source)?.clone();
            ensure!(selected.connection(), "Select a server");
            let account = store.account(&selected)?;
            let root = store.folder(&account.id, parent)?;
            let id = key('s', &[&account.id, &root]);
            let library = Source {
                id: id.clone(),
                account: account.id.clone(),
                root,
                category: clean(category, 64),
                label: clean(
                    if label.trim().is_empty() {
                        &account.label
                    } else {
                        label
                    },
                    128,
                ),
                recursive: true,
                ..account
            };
            let count = scan.remote(library)?;
            query.source = id;
            query.section = Section::Browse;
            query.offset = 0;
            query.group.clear();
            format!(
                "{} {count}",
                crate::player::locale::label(lang, "library.indexed")
            )
        }
        CatalogAction::RemoveSource { id } => {
            store.remove_source(id)?;
            query.section = Section::Sources;
            query.source.clear();
            crate::player::locale::label(lang, "library.removed").to_owned()
        }
        _ => anyhow::bail!("Invalid remote action"),
    };
    scan.checkpoint(0)?;
    let mut page = store.read()?.page(&query, lang)?;
    if !query.source.is_empty() {
        page.options.insert("activeSource".into(), query.source);
    }
    page.message = message;
    Ok(page)
}
