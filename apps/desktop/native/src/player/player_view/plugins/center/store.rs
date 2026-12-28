//! Native marketplace window. Catalog pages are small records. Only opening a
//! detail fetches a full signed manifest. Scrolling never waits for I/O.
mod detail;
mod view;
use super::*;
use catalog::market::{self, Card, Snapshot};
use gpui::{
    AnyWindowHandle, Bounds, Render, TitlebarOptions, WeakEntity, Window, WindowBounds,
    WindowOptions, size,
};
use std::collections::{BTreeSet, HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Store {
    window: Option<AnyWindowHandle>,
    pub(super) testing: bool,
    pub(super) snapshot: Option<Snapshot>,
    cards: Vec<Card>,
    card_indices: HashMap<String, usize>,
    pub(super) favorites: BTreeSet<String>,
    section: String,
    category: String,
    detail: Option<String>,
    pub(super) link: Option<String>,
    trial: bool,
    accepted: Option<String>,
    pending: bool,
    detail_revision: u64,
    gallery: usize,
    enlarged: bool,
    generation: u64,
    images: HashMap<String, Arc<gpui::Image>>,
    queue: VecDeque<String>,
    lru: VecDeque<String>,
    requested: BTreeSet<String>,
    failed_images: BTreeSet<String>,
    active: usize,
    scroll: gpui::UniformListScrollHandle,
    results: std::cell::RefCell<Option<Matches>>,
}
struct Matches {
    query: crate::player::search::Query,
    section: String,
    size: usize,
    all: bool,
    ids: Arc<Vec<GridItem>>,
}
enum GridItem {
    Catalog(usize),
    Installed(String),
}
fn identity(item: &Listing) -> String {
    format!(
        "{}/{}@{}",
        item.source(),
        item.manifest.id,
        item.manifest.version
    )
}
impl Store {
    pub(super) fn add_cards(&mut self, cards: Vec<Card>) {
        for card in cards {
            // Keep the first signed listing authoritative across pages.
            if let std::collections::hash_map::Entry::Vacant(slot) =
                self.card_indices.entry(card.id.clone())
            {
                slot.insert(self.cards.len());
                self.cards.push(card);
            }
        }
    }
    pub(super) fn card(&self, id: &str) -> Option<&Card> {
        self.cards.get(*self.card_indices.get(id)?)
    }
    fn sync_trial(&mut self, previewing: bool) -> bool {
        self.trial &= previewing;
        self.trial
    }
    pub(super) fn reset(&mut self) {
        self.generation += 1;
        self.snapshot = None;
        self.cards.clear();
        self.card_indices.clear();
        self.images.clear();
        self.lru.clear();
        self.queue.clear();
        self.active = 0;
        self.requested.clear();
        self.failed_images.clear();
        self.results.take();
        self.clear_detail();
    }
    fn clear_detail(&mut self) {
        // Leaving and reopening the same ID must invalidate in-flight previews too.
        self.detail_revision += 1;
        self.detail = None;
        self.accepted = None;
        self.gallery = 0;
        self.enlarged = false;
        self.pending = false;
    }
    fn adjacent(&self, count: usize, forward: bool) -> usize {
        (self.gallery + if forward { 1 } else { count - 1 }) % count
    }
    fn step_gallery(&mut self, forward: bool) {
        let Some(card) = self.detail.as_deref().and_then(|id| self.card(id)) else {
            return;
        };
        let count = card.previews.len();
        if count > 1 {
            self.gallery = self.adjacent(count, forward);
        }
    }
    pub(super) fn approved(&self, item: &Listing) -> bool {
        item.source().eq_ignore_ascii_case(OFFICIAL)
            || self.accepted.as_deref() == Some(&identity(item))
    }
}
struct MarketWindow {
    owner: WeakEntity<PlayerView>,
    focus: gpui::FocusHandle,
}
impl Render for MarketWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self
            .owner
            .update(cx, |v, cx| v.market_body(window, cx))
            .ok();
        if body.is_none() {
            window.remove_window()
        }
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let _ = this.owner.update(cx, |v, cx| {
                    let store = &v.plugins.center.store;
                    match event.keystroke.key.as_str() {
                        "escape" if store.enlarged => v.market_action("shrink", "", cx),
                        "escape" if store.detail.is_some() => v.market_action("back", "", cx),
                        "escape" => window.remove_window(),
                        "left" | "right" if store.enlarged => {
                            v.market_action(&event.keystroke.key, "", cx)
                        }
                        _ => {}
                    }
                });
            }))
            .children(body)
    }
}
impl PlayerView {
    pub(in crate::player::player_view) fn market_registry_changed(
        &mut self,
        registry: &PluginRegistry,
    ) {
        let store = &mut self.plugins.center.store;
        store.results.take();
        if store.section == "installed"
            && store
                .detail
                .as_ref()
                .is_some_and(|id| registry.plugin(id).is_none())
        {
            store.clear_detail();
        }
    }
    pub(in crate::player::player_view) fn market_language_changed(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let store = &mut self.plugins.center.store;
        if store.window.is_some() && market::configured(store.testing) {
            // Offline packages have no directory link to follow after a locale change.
            let local = if store.section == "installed" {
                store.detail.take()
            } else {
                store.link = store.detail.clone().or_else(|| store.link.take());
                None
            };
            self.refresh_catalog(cx);
            self.plugins.center.store.detail = local;
        }
    }
    pub(in crate::player) fn open_market_link(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_store(cx);
        if !id.is_empty() {
            self.market_action("section", "discover", cx);
            self.plugins.center.store.link = Some(id);
            self.follow_market_link(cx);
        }
    }
    pub(super) fn follow_market_link(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.plugins.center;
        if let Some(id) = state.store.link.clone()
            && (state.entries.iter().any(|i| i.manifest.id == id)
                || state.store.card(&id).is_some())
        {
            state.store.link = None;
            self.market_action("detail", &id, cx);
        } else if !state.fetching && state.store.link.take().is_some() {
            self.plugins.message = Some(self.ui.label("search.empty").to_string());
        }
    }
    pub(in crate::player::player_view) fn open_store(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.plugins.center.store.window {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            return;
        }
        if self.plugins.center.store.section.is_empty() {
            self.plugins.center.store.testing =
                market::configured(true) && option_env!("OPENPLAYER_TESTING_DIRECTORY").is_some();
            self.plugins.center.store.section = "discover".into()
        }
        if !self.plugins.center.fetching {
            self.refresh_catalog(cx)
        }
        let owner = cx.weak_entity();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1100.), px(740.)),
                cx,
            ))),
            window_min_size: Some(size(px(690.), px(460.))),
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            // GNOME matches this to dev.openplayer.app.desktop for the dock icon and name.
            #[cfg(target_os = "linux")]
            app_id: Some("dev.openplayer.app".into()),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            #[cfg(not(windows))]
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            titlebar: Some(TitlebarOptions {
                appears_transparent: true,
                title: Some(self.ui.label("center.market")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let task = cx.open_window(options, move |window, cx| {
            #[cfg(target_os = "macos")]
            window.set_native_titlebar_visibility(false);
            #[cfg(windows)]
            crate::player::window_corners::attach(window);
            let _ = owner.update(cx, |v, _| {
                v.plugins.center.store.window = Some(window.window_handle())
            });
            cx.new(|cx| {
                if let Some(parent) = owner.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                } else {
                    window.remove_window()
                }
                cx.on_release(|e: &mut MarketWindow, cx| {
                    let _ = e.owner.update(cx, |v, cx| {
                        v.end_trial(cx);
                        v.market_search =
                            crate::player::player_view::search_box::SearchBox::new(true, cx);
                        let state = &mut v.plugins.center;
                        state.store.window = None;
                        state.store.link = None;
                        state.store.clear_detail();
                        state.store.images.clear();
                        state.store.lru.clear();
                        state.store.requested.clear();
                        state.store.failed_images.clear();
                        state.store.queue.clear();
                        state.store.generation += 1;
                        state.store.active = 0;
                        cx.notify();
                    });
                })
                .detach();
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                MarketWindow { owner, focus }
            })
        });
        cx.spawn(async move |owner, cx| {
            if let Err(err) = task.await {
                let _ = owner.update(cx, |v, cx| {
                    v.plugins.message = Some(err.to_string());
                    cx.notify()
                });
            }
        })
        .detach();
    }
    pub(in crate::player::player_view) fn sync_market_trial(&mut self, previewing: bool) -> bool {
        self.plugins.center.store.sync_trial(previewing)
    }
    pub(in crate::player::player_view) fn end_trial(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.plugins.center.store.trial) {
            self.controller.preview_theme(None);
            self.apply(self.controller.snapshot(), cx, true);
        }
    }
    fn market_action(&mut self, op: &str, key: &str, cx: &mut Context<Self>) {
        if matches!(
            op,
            "back"
                | "section"
                | "channel"
                | "detail"
                | "discover"
                | "install"
                | "useTheme"
                | "upgrade"
                | "preview"
        ) {
            let trial = self.plugins.center.store.trial;
            self.end_trial(cx);
            if trial && op == "preview" {
                return;
            }
        }
        self.plugins.message = None;
        if matches!(op, "section" | "back" | "detail") {
            self.plugins.center.confirm = None;
        }
        if op != "upgrade" {
            self.plugins.center.review_update = None;
        }
        let state = &mut self.plugins.center;
        let store = &mut state.store;
        match op {
            "category" => {
                store.category = key.into();
                store.results.take();
                store.scroll = Default::default();
            }
            "section" => {
                store.category.clear();
                store.clear_detail();
                store.section = key.into();
                store.scroll = Default::default();
                store.results.take();
            }
            "channel" if !state.fetching => {
                store.testing = key == "testing" && market::configured(true);
                self.refresh_catalog(cx);
            }
            "back" => store.clear_detail(),
            "favorite" => {
                if !store.favorites.remove(key) {
                    store.favorites.insert(key.into());
                }
                store.results.take();
                self.controller.save_plugin_preference(
                    "market:favorites",
                    serde_json::to_string(&store.favorites).unwrap(),
                );
            }
            "detail" => {
                store.clear_detail();
                store.detail = Some(key.into());
                if store.section != "installed"
                    && !state.entries.iter().any(|i| i.manifest.id == key)
                    && let Some(card) = store.card(key).cloned()
                    && let Some(snapshot) = store.snapshot.clone()
                {
                    let revision = store.detail_revision;
                    store.pending = true;
                    let job = cx
                        .background_executor()
                        .spawn(async move { snapshot.listing(&card) });
                    let id = key.to_string();
                    cx.spawn(async move |owner, cx| {
                        let result = job.await;
                        let _ = owner.update(cx, |v, cx| {
                            let state = &mut v.plugins.center;
                            if state.store.detail_revision != revision {
                                return;
                            }
                            state.store.pending = false;
                            match result {
                                Ok(listing) => {
                                    if let Some(update) = v
                                        .plugins
                                        .registry
                                        .as_ref()
                                        .and_then(|r| r.catalog_update(&listing))
                                    {
                                        v.plugins
                                            .updates
                                            .insert(id, UpdateStatus::Available(Box::new(update)));
                                    }
                                    if !state
                                        .entries
                                        .iter()
                                        .any(|e| e.manifest.id == listing.manifest.id)
                                    {
                                        state.entries.push(listing)
                                    }
                                }
                                Err(e) => v.plugins.message = Some(format!("{e:#}")),
                            }
                            cx.notify();
                        });
                    })
                    .detach()
                }
            }
            "accept" => {
                store.accepted = state
                    .entries
                    .iter()
                    .find(|i| i.manifest.id == key)
                    .map(identity)
            }
            "left" | "right" => store.step_gallery(op == "right"),
            "retryImage" => {
                if store.failed_images.remove(key) {
                    store.requested.remove(key);
                    self.market_image(key, cx);
                }
            }
            "gallery" => store.gallery = key.parse().unwrap_or_default(),
            "enlarge" | "shrink" => store.enlarged = op == "enlarge",
            "preview"
                if self.designer.is_none()
                    && !self.control.has_theme_draft()
                    && !self.control.editing_theme()
                    && !store.pending =>
            {
                let Some(item) = state.entries.iter().find(|i| i.manifest.id == key).cloned()
                else {
                    return;
                };
                store.pending = true;
                let revision = store.detail_revision;
                let job = cx
                    .background_executor()
                    .spawn(async move { item.preview_theme() });
                cx.spawn(async move |owner, cx| {
                    let result = job.await;
                    let _ = owner.update(cx, |v, cx| {
                        let store = &mut v.plugins.center.store;
                        if store.detail_revision != revision {
                            return;
                        }
                        store.pending = false;
                        match result {
                            Ok(bundle)
                                if v.designer.is_none()
                                    && !v.control.has_theme_draft()
                                    && !v.control.editing_theme() =>
                            {
                                store.trial = true;
                                v.controller.preview_theme(Some(Arc::new(bundle)));
                                v.apply(v.controller.snapshot(), cx, true);
                            }
                            Ok(_) => {}
                            Err(e) => v.plugins.message = Some(format!("{e:#}")),
                        }
                        cx.notify();
                    });
                })
                .detach()
            }
            "developer" => cx.open_url(
                "https://github.com/AreChen/OpenPlayer/blob/main/docs/plugins/native-sdk.md",
            ),
            "report" => {
                if let Ok(repo) = catalog::source_name(key) {
                    cx.open_url(&format!("https://github.com/{repo}/issues/new"))
                }
            }
            "share" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!(
                    "openplayer://market/plugin/{key}"
                )));
                self.plugins.message = Some(self.ui.label("center.done").to_string());
            }
            _ => self.center_command(&json!([op, key]), cx),
        }
        cx.notify();
    }

    fn market_image(&mut self, key: &str, cx: &mut Context<Self>) {
        let store = &mut self.plugins.center.store;
        if store.images.contains_key(key) {
            if let Some(i) = store.lru.iter().position(|s| s == key)
                && let Some(k) = store.lru.remove(i)
            {
                store.lru.push_back(k)
            }
            return;
        }
        if store.requested.insert(key.to_owned()) {
            if store.queue.len() >= 48
                && let Some(old) = store.queue.pop_front()
            {
                store.requested.remove(&old);
            }
            store.queue.push_back(key.to_owned());
        }
        self.pump_images(cx)
    }
    fn pump_images(&mut self, cx: &mut Context<Self>) {
        let store = &mut self.plugins.center.store;
        while store.active < 3 {
            let (Some(snap), Some(key)) = (store.snapshot.clone(), store.queue.pop_front()) else {
                return;
            };
            let generation = store.generation;
            store.active += 1;
            let job = cx.background_executor().spawn(async move {
                let result = snap.image(&key);
                (key, result)
            });
            cx.spawn(async move |owner, cx| {
                let (key, result) = job.await;
                let _ = owner.update(cx, |v, cx| {
                    let store = &mut v.plugins.center.store;
                    if store.generation != generation {
                        return;
                    }
                    store.active -= 1;
                    if let Ok(bytes) = result {
                        if store.images.len() >= 48
                            && let Some(old) = store.lru.pop_front()
                        {
                            store.images.remove(&old);
                            store.requested.remove(&old);
                        }
                        store.lru.push_back(key.clone());
                        store.images.insert(
                            key,
                            Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)),
                        );
                        cx.notify();
                    } else {
                        store.failed_images.insert(key);
                        cx.notify();
                    }
                    v.pump_images(cx);
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_trial_does_not_claim_another_preview() {
        let mut store = Store::default();
        assert!(!store.sync_trial(true));
        store.trial = true;
        assert!(store.sync_trial(true));
        assert!(!store.sync_trial(false));
        assert!(!store.sync_trial(true));
    }

    #[test]
    fn gallery_wraps_and_reopening_invalidates_pending_detail() {
        let card: Card = serde_json::from_value(json!({
            "id":"test", "version":"1.0.0", "source":"test/demo", "kind":"plugin",
            "state":"active", "license":"MIT", "author":"Test", "platforms":[],
            "previews":["one","two","three"], "runtime":"wasm", "minimum":"3.8.0",
            "listed":"2026-12-25", "detail":"test"
        }))
        .unwrap();
        let mut store = Store {
            detail: Some(card.id.clone()),
            enlarged: true,
            pending: true,
            ..Default::default()
        };
        store.add_cards(vec![card.clone(), card]);
        assert_eq!(store.cards.len(), 1);
        let revision = store.detail_revision;
        store.step_gallery(false);
        assert_eq!(store.gallery, 2);
        store.step_gallery(true);
        assert_eq!(store.gallery, 0);
        store.step_gallery(true);
        assert_eq!(store.gallery, 1);
        store.clear_detail();
        assert_ne!(store.detail_revision, revision);
        assert_eq!(store.gallery, 0);
        assert!(!store.enlarged && !store.pending && store.detail.is_none());
        store.detail = Some("test".into());
        store.cards[0].previews.truncate(1);
        store.step_gallery(true);
        assert_eq!(store.gallery, 0);
        store.reset();
        assert!(store.card("test").is_none());
        assert!(store.card_indices.is_empty());
    }
}
