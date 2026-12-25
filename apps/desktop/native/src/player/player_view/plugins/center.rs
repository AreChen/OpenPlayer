mod packages;
use super::{PlayerView, playback_controls, settings::permission_label, updates::UpdateStatus};
use crate::player::updates::DownloadProgress;
use crate::{
    player::{
        theme::icon,
        widgets::{command, item_id, text_button},
    },
    plugins::PluginRegistry,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{Animation, AnimationExt, Context, Div, FontWeight, div, prelude::*, px, relative};
use openplayer_plugin_runtime::catalog::{self, Listing};
use openplayer_plugin_sdk::{PluginManifest, Runtime};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

struct Installation {
    id: String,
    name: String,
    tracker: Arc<catalog::InstallProgress>,
    total: u64,
    progress: DownloadProgress,
}

impl PlayerView {
    pub(super) fn begin_install(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Arc<catalog::InstallProgress> {
        let tracker = Arc::new(catalog::InstallProgress::default());
        let language = crate::player::locale::resolve_language(&self.ui.language);
        let center = &mut self.plugins.center;
        let name = center
            .entries
            .iter()
            .map(|e| &e.manifest)
            .find(|m| m.id == id)
            .or_else(|| self.plugins.registry.as_ref()?.plugin(id))
            .map(|m| m.name.for_locale(language))
            .unwrap_or(id)
            .to_owned();
        center.installation = Some(Installation {
            id: id.to_owned(),
            name,
            tracker: tracker.clone(),
            total: 0,
            progress: DownloadProgress::new(0),
        });
        let active = tracker.clone();
        cx.spawn(async move |owner, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                if !owner
                    .update(cx, |v, cx| {
                        let Some(state) = v
                            .plugins
                            .center
                            .installation
                            .as_mut()
                            .filter(|s| Arc::ptr_eq(&s.tracker, &active))
                        else {
                            return false;
                        };
                        let (bytes, total) = active.bytes();
                        if total == state.total && state.progress.received() == bytes {
                            return true;
                        }
                        if total != state.total {
                            state.total = total;
                            state.progress = DownloadProgress::new(total);
                        }
                        state.progress.sample(bytes, Instant::now());
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
        tracker
    }

    pub(super) fn end_install(&mut self) {
        self.plugins.center.installation = None;
    }

    fn install_status(&self, state: &Installation) -> Div {
        let p = self.palette;
        let label = self
            .ui
            .label(if state.total == 0 || state.progress.fraction() >= 1. {
                "center.installing"
            } else {
                "center.downloading"
            });
        let title = if state.name.is_empty() {
            label.to_string()
        } else {
            format!("{label} · {}", state.name)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_1()
            .w_full()
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(p.accent)
                    .child(title),
            )
            .when(state.total > 0, |el| {
                el.child(crate::player::widgets::download_progress(
                    &state.progress,
                    p,
                ))
            })
    }
}

pub(super) const OFFICIAL: &str = "AreChen/openplayer-plugins";
pub(super) const SOURCES: &str = "center:repositories";

const CATEGORIES: [&str; 8] = [
    "all",
    "ai",
    "subtitles",
    "video",
    "capture",
    "stream",
    "tools",
    "themes",
];

fn categories(plugin: &PluginManifest) -> Vec<&'static str> {
    if plugin.runtime == Some(Runtime::Theme) {
        return vec!["themes"];
    }
    use openplayer_plugin_sdk::Permission::*;
    let has = |permission| plugin.permissions.contains(&permission);
    let mut tags = Vec::new();
    if super::settings::supports_ai(plugin) {
        tags.push("ai");
    }
    if has(SubtitleRead) || has(SubtitleWrite) || has(SubtitleStyle) {
        tags.push("subtitles");
    }
    if has(NeuralRendering) || has(FrameGeneration) {
        tags.push("video");
    }
    if has(Capture) || has(Export) && !has(SubtitleWrite) {
        tags.push("capture");
    }
    if has(OpenStream) {
        tags.push("stream");
    }
    if tags.is_empty() {
        tags.push("tools");
    }
    tags
}

fn matches_listing(item: &Listing, tags: &[&str], query: &crate::player::search::Query) -> bool {
    if query.is_empty() {
        return true;
    }
    let m = &item.manifest;
    let mut terms = vec![m.id.as_str(), m.author.as_deref().unwrap_or(""), &m.version];
    terms.extend(m.name.translations());
    if let Some(description) = &m.description {
        terms.extend(description.translations());
    }
    for action in &m.actions {
        terms.extend(action.label.translations());
    }
    for tool in &m.tools {
        terms.push(&tool.id);
        terms.extend(tool.description.translations());
    }
    terms.extend(m.provides.iter().map(|offer| offer.capability.as_str()));
    for tag in tags {
        let key = format!("search.{tag}");
        terms.extend(
            crate::player::locale::LANGUAGES
                .iter()
                .map(|lang| crate::player::locale::label(lang, &key)),
        );
    }
    let source = item.source();
    terms.push(&source);
    query.matches(&terms.join(" "))
}

#[test]
fn catalog_search_includes_translated_names_actions_and_tags() {
    use crate::player::search::Query;
    let mut listing = Listing::example(
        include_bytes!("../../../../../../../tools/plugin-cli/examples/inspector/manifest.json"),
        &[],
    )
    .unwrap();
    listing.manifest.name.ja = "検査".into();
    listing.manifest.actions[0].label.fr = "Examiner".into();
    let tag = crate::player::locale::label("de-DE", "search.tools");
    assert!(!tag.is_empty());
    let query = Query::new(&format!("検査 examiner {tag}"));
    assert!(matches_listing(&listing, &["tools"], &query));
    assert!(!matches_listing(&listing, &[], &query));
}

enum CatalogEvent {
    Started(String),
    Finished(Result<Vec<Listing>>),
}

#[derive(Default)]
pub(super) struct Center {
    pub(super) page: u8,
    installation: Option<Installation>,
    category: usize,
    show_sources: bool,
    show_all_platforms: bool,
    pub(super) sources: Vec<String>,
    entries: Vec<Listing>,
    confirm: Option<String>,
    local: packages::Queue,
    initialized: bool,
    fetching: bool,
    loading_source: String,
    received: usize,
    failures: Vec<String>,
    version: u64,
}
impl Center {
    #[cfg(all(test, windows))]
    pub(super) fn stage_loading(&mut self) {
        self.fetching = true;
        self.loading_source = OFFICIAL.to_string();
    }
    #[cfg(all(test, windows))]
    pub(super) fn stage_inspector(&mut self) {
        self.fetching = false;
        self.entries=vec![Listing::example(
            include_bytes!("../../../../../../../tools/plugin-cli/examples/inspector/manifest.json"),
            include_bytes!("../../../../../../../crates/openplayer-plugin-runtime/tests/fixtures/inspector.wasm"),
        ).expect("Inspector test fixture")];
    }
    pub(super) fn init(&mut self, sources: Option<String>) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.sources = sources
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| catalog::source_name(&s).ok())
            .take(8)
            .collect();
    }
}
impl super::PluginPanel {
    pub(super) fn restore_catalog_updates(&mut self, registry: &PluginRegistry) {
        for item in &self.center.entries {
            if let Some(update) = registry.catalog_update(item) {
                self.updates
                    .entry(item.manifest.id.clone())
                    .or_insert_with(|| UpdateStatus::Available(Box::new(update)));
            }
        }
    }
}

impl PlayerView {
    fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.plugins.center;
        state.fetching = true;
        state.received = 0;
        state.failures.clear();
        state.loading_source = OFFICIAL.to_string();
        state.version += 1;
        let version = state.version;
        let mut sources = vec![OFFICIAL.to_owned()];
        sources.extend(state.sources.iter().cloned());
        cx.notify();
        self.plugins.message = None;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        cx.background_executor()
            .spawn(async move {
                for source in sources {
                    if tx.send(CatalogEvent::Started(source.clone())).is_err() {
                        break;
                    }
                    let result = catalog::discover_all(&source);
                    if tx.send(CatalogEvent::Finished(result)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        cx.spawn(async move |owner, cx| {
            let mut found = std::collections::HashSet::new();
            while let Some(event) = rx.recv().await {
                if !owner
                    .update(cx, |v, cx| {
                        let center = &mut v.plugins.center;
                        if center.version != version {
                            return false;
                        }
                        match event {
                            CatalogEvent::Started(source) => {
                                found.clear();
                                center.loading_source = source;
                            }
                            CatalogEvent::Finished(Ok(items)) => {
                                let source = &center.loading_source;
                                center
                                    .entries
                                    .retain(|item| !item.source().eq_ignore_ascii_case(source));
                                for item in items {
                                    let id = &item.manifest.id;
                                    if !found.insert(id.clone()) {
                                        continue;
                                    }
                                    if let Some(update) = v
                                        .plugins
                                        .registry
                                        .as_ref()
                                        .and_then(|r| r.catalog_update(&item))
                                        && !matches!(
                                            v.plugins.updates.get(id),
                                            Some(UpdateStatus::Checking | UpdateStatus::Installing)
                                        )
                                    {
                                        v.plugins.updates.insert(
                                            id.clone(),
                                            UpdateStatus::Available(Box::new(update)),
                                        );
                                    }
                                    center.received += 1;
                                    center.entries.push(item);
                                }
                            }
                            CatalogEvent::Finished(Err(e)) => center
                                .failures
                                .push(format!("{} · {e:#}", center.loading_source)),
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false)
                {
                    return;
                }
            }
            let _ = owner.update(cx, |v, cx| {
                if v.plugins.center.version == version {
                    v.plugins.center.fetching = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(in crate::player::player_view) fn center_command(
        &mut self,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let op = value[0].as_str().unwrap_or("");
        let id = value[1].as_str().unwrap_or("").to_string();
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        self.plugins.message = None;
        let state = &mut self.plugins.center;
        if !matches!(op, "remove" | "purge") {
            state.confirm = None;
        }
        match op {
            "useTheme" => {
                self.send("theme", json!(id), cx);
                return;
            }
            "sources" => state.show_sources = !state.show_sources,
            "platforms" => state.show_all_platforms = !state.show_all_platforms,
            "category" => {
                state.category = CATEGORIES
                    .iter()
                    .position(|tag| *tag == id)
                    .unwrap_or_default();
            }
            "tab" => {
                state.page = id.parse::<u8>().unwrap_or(0).min(2);
                self.plugins.expanded_plugin = None;
                if state.page == 1 && !state.fetching && state.entries.is_empty() {
                    self.refresh_catalog(cx);
                } else if state.page == 2 && !state.fetching {
                    for plugin in registry.plugins().filter(|p| p.repository.is_some()) {
                        if !self.plugins.updates.contains_key(&plugin.id) {
                            self.request_plugin_update(&plugin.id, false, cx);
                        }
                    }
                }
            }
            "discover" if !state.fetching => self.refresh_catalog(cx),
            "add" | "forget" if !state.fetching => {
                if op == "add" {
                    let paste = cx
                        .read_from_clipboard()
                        .and_then(|v| v.text())
                        .unwrap_or_default();
                    if let Ok(source) = catalog::source_name(&paste)
                        && state.sources.len() < 8
                        && !source.eq_ignore_ascii_case(OFFICIAL)
                        && !state
                            .sources
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(&source))
                    {
                        state.sources.insert(0, source);
                    } else {
                        self.plugins.message = Some(self.ui.label("center.invalid").to_string());
                        cx.notify();
                        return;
                    }
                } else {
                    state.sources.retain(|s| s != &id);
                    state
                        .entries
                        .retain(|item| !item.source().eq_ignore_ascii_case(&id));
                    state
                        .failures
                        .retain(|e| !e.starts_with(&format!("{id} · ")));
                }
                self.controller.save_plugin_preference(
                    SOURCES,
                    serde_json::to_string(&state.sources).unwrap(),
                );
                if op == "add" {
                    self.refresh_catalog(cx);
                }
            }
            "upgrade" if !self.plugins.busy => {
                self.request_plugin_update(&id, true, cx);
            }
            "check" if !self.plugins.busy => {
                for p in registry.plugins().filter(|p| p.repository.is_some()) {
                    self.request_plugin_update(&p.id, false, cx);
                }
            }
            "remove" if state.confirm.as_ref() != Some(&id) => {
                state.confirm = Some(id);
            }
            "remove" | "purge" | "install" | "rollback" | "all" if !self.plugins.busy => {
                if op == "purge"
                    && (state.confirm.as_ref() != Some(&id) || !can_purge(&registry, &id))
                {
                    return;
                }
                state.confirm = None;
                let item = if op == "install" {
                    let Some(item) = id
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| state.entries.get(i))
                        .filter(|item| item.compatible())
                        .cloned()
                    else {
                        return;
                    };
                    Some(item)
                } else {
                    None
                };
                let updates: Vec<_> = self
                    .plugins
                    .updates
                    .iter()
                    .filter_map(|(id, status)| {
                        if let UpdateStatus::Available(u) = status {
                            Some((id.clone(), (**u).clone()))
                        } else {
                            None
                        }
                    })
                    .collect();
                if self.controller.recording_plugin().is_some() {
                    self.plugins.message = Some(self.ui.label("center.recording").to_string());
                    cx.notify();
                    return;
                }
                if matches!(op, "remove" | "purge") && self.plugins.studio.id == id {
                    self.plugins.studio.revoke();
                    self.plugins.model_transfer = None;
                }
                let target = item.as_ref().map(|i| &i.manifest);
                let fresh = target.is_some_and(|m| registry.plugin(&m.id).is_none());
                let target_id = target.map(|m| m.id.clone()).unwrap_or_default();
                let progress = if matches!(op, "install" | "all") {
                    self.begin_install(&target_id, cx)
                } else {
                    Arc::default()
                };
                let root = self.controller.plugin_directory();
                let operation = op.to_owned();
                self.plugins.busy = true;
                let work = cx.background_executor().spawn(async move {
                    let result = (|| -> Result<String> {
                        match operation.as_str() {
                            "remove" | "purge" => {
                                registry.uninstall(&root, &id)?;
                                if operation == "purge" {
                                    if registry
                                        .plugin(&id)
                                        .is_some_and(super::views::library::applies)
                                    {
                                        super::views::library::purge(&root, &id)?;
                                    } else {
                                        super::models::purge(&root.with_file_name("speech"))?;
                                    }
                                }
                            }
                            "rollback" => registry.rollback(&root, &id)?,
                            "install" => {
                                let item = item.context("Missing item")?;
                                registry.install_with_progress(&root, &item, &progress)?;
                                return Ok(item.manifest.id);
                            }
                            "all" => {
                                let mut errors = vec![];
                                for (key, update) in updates {
                                    if let Err(e) = registry.install_update_with_progress(
                                        &key, &update, &root, &progress,
                                    ) {
                                        errors.push(format!("{key} · {e}"))
                                    }
                                }
                                ensure!(errors.is_empty(), "{}", errors.join("\n"));
                            }
                            _ => unreachable!(),
                        }
                        Ok(id)
                    })();
                    (result, PluginRegistry::load(&root))
                });
                cx.spawn(async move |owner, cx| {
                    let (result, loaded) = work.await;
                    let _ = owner.update(cx, |v, cx| {
                        v.plugins.busy = false;
                        v.end_install();
                        v.plugins.updates.clear();
                        let result = result.and_then(|id| {
                            if fresh {
                                let key = loaded
                                    .approval_key(&id)
                                    .context("Installed plugin failed to load")?;
                                v.controller.set_plugin_enabled(key, true);
                            }
                            Ok(id)
                        });
                        v.replace_plugin_registry(loaded, cx);
                        match result {
                            Ok(id) => {
                                v.plugins.center.page = 0;
                                v.plugins.expanded_plugin = (!id.is_empty()
                                    && v.plugins
                                        .registry
                                        .as_ref()
                                        .is_some_and(|r| r.plugin(&id).is_some()))
                                .then_some(id);
                                v.plugins.message = Some(v.ui.label("center.done").to_string());
                            }
                            Err(e) => v.plugins.message = Some(format!("{e:#}")),
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => {}
        }
        cx.notify();
    }
    pub(super) fn center_controls(&self, cx: &Context<Self>) -> Div {
        let state = &self.plugins.center;
        let p = self.palette;
        let mut count = 0;
        let mut checking = false;
        for status in self.plugins.updates.values() {
            count += usize::from(matches!(status, UpdateStatus::Available(_)));
            checking |= matches!(status, UpdateStatus::Checking);
        }
        let tr = |key: &str| self.ui.label(&format!("center.{key}")).to_string();
        let b = |op: &str, v: &str, label: String, on: bool, allow: bool| {
            command(
                text_button(item_id(&format!("center-{op}"), v), label, p, on)
                    .text_size(px(13.))
                    .px_2(),
                "center",
                json!([op, v]),
                allow && !self.plugins.busy,
                cx,
            )
        };
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let bar = row()
            .child(b("tab", "0", tr("installed"), state.page == 0, true))
            .child(b("tab", "1", tr("discover"), state.page == 1, true))
            .child(b(
                "tab",
                "2",
                format!("{} · {count}", tr("updates")),
                state.page == 2,
                true,
            ));
        let mut body = div().flex().flex_col().gap_2().pb_2().child(bar);
        if let Some(install) = &state.installation
            && (state.page != 1 || !state.entries.iter().any(|e| e.manifest.id == install.id))
        {
            body = body.child(self.install_status(install));
        }
        if state.page == 0 {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(tr("drop")),
            );
        }
        if state.page == 0
            && !self.plugins.busy
            && self
                .plugins
                .registry
                .as_ref()
                .is_some_and(|r| r.plugins().next().is_none())
        {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(12.))
                    .bg(p.strong)
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .child(tr("empty")),
                    )
                    .child(
                        row().child(b("tab", "1", tr("browse"), true, true).id("browse-official")),
                    ),
            );
        }
        if state.page == 2 {
            body = body.child(
                row()
                    .child(b(
                        "check",
                        "",
                        tr(if checking { "checking" } else { "check" }),
                        false,
                        !checking,
                    ))
                    .child(b("all", "", tr("all"), true, count > 0 && !checking)),
            );
            if count == 0 && !checking {
                body = body.child(div().text_size(px(12.)).text_color(p.muted).child(tr(
                    if self.plugins.updates.is_empty() {
                        "checkHint"
                    } else {
                        "noUpdates"
                    },
                )));
            }
        }
        if state.page != 1 {
            return body;
        }
        let mut shown = 0;
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.search_box(true, cx))
                    .child(b("sources", "", tr("sources"), state.show_sources, true))
                    .child(b(
                        "discover",
                        "",
                        tr(if state.fetching {
                            "checking"
                        } else if !state.failures.is_empty() {
                            "retry"
                        } else {
                            "refresh"
                        }),
                        false,
                        !state.fetching,
                    )),
            )
            .child(
                row()
                    .child(b(
                        "platforms",
                        "",
                        tr("showAllPlatforms"),
                        state.show_all_platforms,
                        true,
                    ))
                    .children(CATEGORIES.iter().enumerate().map(|(n, tag)| {
                        b(
                            "category",
                            tag,
                            self.ui.label(&format!("search.{tag}")).to_string(),
                            n == state.category,
                            true,
                        )
                    })),
            )
            .when(state.show_sources, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(p.strong)
                        .p_2()
                        .rounded(px(9.))
                        .child(
                            row()
                                .child(b("add", "", tr("subscribe"), false, !state.fetching))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.accent)
                                        .child(OFFICIAL),
                                )
                                .children(state.sources.iter().map(|name| {
                                    b("forget", name, format!("{name}  ×"), false, !state.fetching)
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(tr("hint")),
                        ),
                )
            });
        if state.fetching {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(12.))
                    .bg(p.strong)
                    .child(
                        row()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.accent)
                                    .child(tr("loading")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.muted)
                                    .child(state.loading_source.clone()),
                            )
                            .when(state.received > 0, |d| {
                                d.child(div().text_size(px(12.)).text_color(p.muted).child(
                                    tr("received").replace("{count}", &state.received.to_string()),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .overflow_hidden()
                            .w_full()
                            .h(px(3.))
                            .rounded_full()
                            .bg(p.line)
                            .child(
                                div()
                                    .absolute()
                                    .h_full()
                                    .w(relative(0.30))
                                    .rounded_full()
                                    .bg(p.accent)
                                    .with_animation(
                                        "plugin-market-loading",
                                        Animation::new(std::time::Duration::from_millis(1350))
                                            .repeat()
                                            .with_max_fps(30.),
                                        |bar, delta| bar.left(relative(delta * 1.30 - 0.30)),
                                    ),
                            ),
                    ),
            );
        }
        for error in &state.failures {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.danger)
                    .child(format!("{} · {error}", tr("failed"))),
            );
        }
        if !state.fetching
            && state.failures.is_empty()
            && state.entries.is_empty()
            && self.plugins.message.is_none()
        {
            body = body.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child(tr("noPackages")),
            );
        }
        if !state.entries.is_empty() && state.category == 0 && self.market_search.query.is_empty() {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(tr("versions")),
            );
        }
        let language = crate::player::locale::resolve_language(&self.ui.language);
        for (index, item) in state.entries.iter().enumerate() {
            let compatible = item.compatible();
            if !compatible && !state.show_all_platforms {
                continue;
            }
            let plugin = &item.manifest;
            let tags = categories(plugin);
            if (state.category != 0 && !tags.contains(&CATEGORIES[state.category]))
                || !matches_listing(item, &tags, &self.market_search.query)
            {
                continue;
            }
            shown += 1;
            let installed = self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.plugin(&plugin.id));
            let upgrade = matches!(self.plugins.updates.get(&plugin.id),Some(UpdateStatus::Available(u)) if u.version == plugin.version)
                && installed.is_some_and(|m| m.repository == plugin.repository);
            let action = if !compatible {
                b(
                    "install",
                    &index.to_string(),
                    tr("unsupportedPlatform"),
                    false,
                    false,
                )
            } else if upgrade {
                b(
                    "upgrade",
                    &plugin.id,
                    self.ui
                        .label("plugins.updateVersion")
                        .replace("{version}", &plugin.version),
                    true,
                    true,
                )
            } else {
                b(
                    "install",
                    &index.to_string(),
                    tr(if installed.is_some() {
                        "installed"
                    } else {
                        "install"
                    }),
                    installed.is_none(),
                    installed.is_none(),
                )
            };
            let permissions = plugin
                .permissions
                .iter()
                .map(|&perm| self.ui.label(permission_label(perm)).to_string())
                .collect::<Vec<_>>()
                .join(" · ");
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.line)
                    .p_3()
                    .child(
                        row()
                            .child(icon(
                                playback_controls::playback_icon(plugin),
                                p.accent,
                                18.,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(plugin.name.for_locale(language).to_string()),
                            )
                            .child(action),
                    )
                    .when_some(
                        state.installation.as_ref().filter(|i| i.id == plugin.id),
                        |el, i| el.child(self.install_status(i)),
                    )
                    .child(div().text_color(p.muted).text_size(px(12.)).child(format!(
                        "{} · v{} · {} · {}",
                        plugin.author.as_deref().unwrap_or("—"),
                        match installed {
                            Some(m) if upgrade => format!("{} → v{}", m.version, plugin.version),
                            Some(m) if m.version != plugin.version =>
                                format!("{} · {} v{}", plugin.version, tr("installed"), m.version),
                            _ => plugin.version.clone(),
                        },
                        item.source(),
                        compatibility(plugin)
                    )))
                    .when(!compatible, |el| {
                        let note = if plugin.runtime == Some(Runtime::Native)
                            || (plugin.runtime == Some(Runtime::Service)
                                && plugin.platforms.is_empty())
                        {
                            tr("requiresWindows")
                        } else {
                            tr("supportedPlatforms")
                                .replace("{platforms}", &plugin.platforms.join(", "))
                        };
                        el.child(div().text_color(p.accent).text_size(px(12.)).child(note))
                    })
                    .child(row().children(self.ai_tool_badge(plugin)).children(
                        tags.iter().filter(|tag| **tag != "ai").map(|tag| {
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(p.strong)
                                .text_color(p.accent)
                                .text_size(px(11.))
                                .child(self.ui.label(&format!("search.{tag}")))
                        }),
                    ))
                    .when_some(plugin.description.as_ref(), |d, desc| {
                        d.child(
                            div()
                                .text_size(px(13.))
                                .child(desc.for_locale(language).to_string()),
                        )
                    })
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(px(12.))
                            .child(permissions),
                    ),
            );
        }
        if shown == 0 && !state.fetching && !state.entries.is_empty() {
            body = body.child(
                div()
                    .p_3()
                    .text_color(p.muted)
                    .child(self.ui.label("search.empty")),
            );
        }
        body
    }
    pub(super) fn package_controls(&self, plugin: &PluginManifest, cx: &Context<Self>) -> Div {
        let reg = self.plugins.registry.as_ref().unwrap();
        let p = self.palette;
        let id = &plugin.id;
        let b = |op: &str, key: &str| {
            command(
                text_button(item_id(op, id), self.ui.label(key), p, false).text_size(px(12.)),
                "center",
                json!([op, id]),
                !self.plugins.busy,
                cx,
            )
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(compatibility(plugin)),
            )
            .when(self.ui.themes.iter().any(|t| t.id == *id), |row| {
                row.child(b("useTheme", "design.apply"))
            })
            .when(reg.updated(id), |row| {
                row.child(b("rollback", "center.rollback"))
            })
            .when(!reg.is_bundled(id), |row| {
                if self.plugins.center.confirm.as_ref() == Some(id) && can_purge(reg, id) {
                    if super::views::library::applies(plugin) {
                        return row
                            .child(b("remove", "plugins.removeKeepData"))
                            .child(b("purge", "plugins.removeData"));
                    }
                    return row
                        .child(b("remove", "center.keep"))
                        .child(b("purge", "center.purge"));
                }
                row.child(b(
                    "remove",
                    if self.plugins.center.confirm.as_ref() == Some(id) {
                        "center.confirm"
                    } else {
                        "center.remove"
                    },
                ))
            })
    }
}
fn can_purge(reg: &PluginRegistry, id: &str) -> bool {
    reg.plugin(id).is_some_and(super::views::library::applies)
        || reg
            .plugins()
            .filter(|m| super::studio::speech_service(m))
            .map(|m| m.id.as_str())
            .eq([id])
}
fn compatibility(m: &PluginManifest) -> String {
    let version = openplayer_plugin_runtime::PluginRegistry::minimum_host_version(m)
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "—".into());
    let engine = match m.runtime {
        Some(Runtime::Wasm) => "Wasm",
        Some(Runtime::Theme) => "Theme",
        Some(Runtime::Native) => "Native · Win64",
        Some(Runtime::Service) => "Service",
        None if m.api_version == 3 => "API 3",
        None => "API 2",
    };
    format!("{engine}   ·   OpenPlayer ≥ {version}")
}
