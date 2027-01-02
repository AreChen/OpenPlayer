pub(super) mod address;
mod cache;
pub(in crate::player) use cache::browser_cache_bytes;
mod folder;
mod listing;
mod locations;
mod motion;
mod preview_state;
pub(super) mod previews;
mod repair;
mod search;
mod sources;
mod view;

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use gpui::{
    Context, Entity, KeyDownEvent, Modifiers, ScrollStrategy, Task, UniformListScrollHandle, Window,
};
use gpui_ce_motion::MotionState;
use openplayer_core::PlaybackCommand;
use serde_json::json;

use super::PlayerView;
use crate::{
    media_paths::is_supported_media_path,
    player::{
        browser_options::{BrowserOptions, Sort},
        media_selection::MediaSelection,
        motion::Entrance,
    },
};

use address::AddressInput;
use listing::{Entry, EntryKind, Filter, Listing, file_kind};
use locations::{QuickLocation, home_directory, system_locations};
use motion::ListingMotion;
use preview_state::QuickPreviews;
pub(super) use previews::PrivateCovers;
use search::QuickSearch;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum QuickOpenMode {
    Open,
    AppendFiles,
    AppendFolder,
}

pub(super) struct QuickOpen {
    mode: QuickOpenMode,
    directory: PathBuf,
    entries: DirectoryEntries,
    filter: Filter,
    sort: Sort,
    list_view: bool,
    include_subfolders: bool,
    folder_scan: Option<folder::Scan>,
    show_media_favorites: bool,
    repair: Option<repair::Repair>,
    context: Option<view::QuickEntryContext>,
    toolbar_menu: Option<view::ToolbarMenu>,
    context_entrance: Entrance<view::QuickEntryContext>,
    toolbar_entrance: Entrance<view::ToolbarMenu>,
    selected: MediaSelection<usize>,
    columns: usize,
    marquee: Option<view::Marquee>,
    scroll: UniformListScrollHandle,
    history: Vec<PathBuf>,
    history_index: usize,
    address: Option<Entity<AddressInput>>,
    address_unavailable: bool,
    search: Option<QuickSearch>,
    remote: Option<sources::Browser>,
    search_motion: MotionState,
    listing_motion: ListingMotion,
    locations: Vec<(QuickLocation, PathBuf)>,
    drives: Vec<PathBuf>,
    previews: QuickPreviews,
    navigation: Option<Task<()>>,
    _locations_task: Task<()>,
}

impl QuickOpen {
    fn can_go_back(&self) -> bool {
        self.show_media_favorites || self.history_index > 0
    }

    fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    fn visible_entries(&self) -> &DirectoryEntries {
        Self::current_entries(&self.entries, self.search.as_ref())
    }

    fn current_entries<'a>(
        directory: &'a DirectoryEntries,
        search: Option<&'a QuickSearch>,
    ) -> &'a DirectoryEntries {
        search
            .and_then(|search| search.results.as_ref())
            .unwrap_or(directory)
    }

    fn selection_parts(&mut self) -> Option<(&Listing, &mut MediaSelection<usize>)> {
        let DirectoryEntries::Ready(entries) =
            Self::current_entries(&self.entries, self.search.as_ref())
        else {
            return None;
        };
        Some((entries, &mut self.selected))
    }

    fn selection_key(&mut self, key: &str, modifiers: Modifiers) -> bool {
        if self.mode == QuickOpenMode::AppendFolder || self.navigation.is_some() || modifiers.alt {
            return false;
        }
        let columns = self.columns;
        if key == "escape" && self.marquee.take().is_some() {
            self.selected.clear();
            return true;
        }
        let Some((entries, selected)) = self.selection_parts() else {
            return false;
        };
        let command = modifiers.control || modifiers.platform;
        match key {
            "a" if command && !modifiers.shift => selected.select_all(entries.media_indices()),
            "escape" if !selected.is_empty() => selected.clear(),
            "up" | "down" | "left" | "right" if !command || modifiers.shift => {
                let step = if matches!(key, "up" | "down") {
                    columns
                } else {
                    1
                };
                let forward = matches!(key, "right" | "down");
                if let Some(index) = entries.media_step(selected.focus(), forward, step) {
                    if modifiers.shift {
                        selected.extend_to(index, entries.media_indices(), command);
                    } else {
                        selected.select(index);
                    }
                    self.scroll
                        .scroll_to_item(index / columns, ScrollStrategy::Nearest);
                }
            }
            _ => return false,
        }
        true
    }

    fn showing_search_results(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| search.results.is_some())
    }

    fn reset_listing(&mut self, cx: &mut Context<PlayerView>) {
        self.folder_scan = None;
        self.repair = None;
        self.context = None;
        self.toolbar_menu = None;
        self.previews.clear_visible(cx);
        self.selected.clear();
        self.marquee = None;
        self.scroll = UniformListScrollHandle::new();
    }

    fn restart_listing_motion(&mut self) {
        self.listing_motion.restart();
    }

    fn apply_listing_options(&mut self) {
        if let DirectoryEntries::Ready(entries) = &mut self.entries {
            entries.apply(self.sort, self.filter);
        }
        if let Some(DirectoryEntries::Ready(entries)) = self
            .search
            .as_mut()
            .and_then(|search| search.results.as_mut())
        {
            entries.apply(self.sort, self.filter);
        }
    }
}

enum DirectoryEntries {
    Loading,
    Ready(Listing),
    Unreadable,
}

#[derive(Clone, Copy)]
enum EntryClick {
    Activate,
    Select,
    Toggle,
    Extend { additive: bool },
}

impl EntryClick {
    fn new(modifiers: Modifiers, checkbox: bool, double: bool) -> Self {
        let command = modifiers.control || modifiers.platform;
        if modifiers.shift {
            Self::Extend { additive: command }
        } else if command || checkbox {
            Self::Toggle
        } else if double {
            Self::Activate
        } else {
            Self::Select
        }
    }
}

#[derive(Clone, Copy)]
enum Navigation {
    Initial,
    Refresh,
    NewLocation,
    History(usize),
    Address,
}

pub(super) fn browser_shortcut(event: &KeyDownEvent) -> bool {
    let modifiers = event.keystroke.modifiers;
    let key = event.keystroke.key.as_str();
    // On Windows GPUI folds Shift + period into ">" on US keyboards.
    modifiers.control
        && !modifiers.alt
        && !modifiers.platform
        && (matches!(key, "f" | "l" | ">") || (modifiers.shift && key == "."))
}

impl PlayerView {
    pub(super) fn show_quick_open(&mut self, mode: QuickOpenMode, cx: &mut Context<Self>) {
        if self.quick_open.is_some() || self.picker_open {
            return;
        }
        let directory = self
            .controller
            .media_browser_directory()
            .or_else(home_directory)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let locations = home_directory()
            .map(|path| vec![(QuickLocation::Home, path)])
            .unwrap_or_default();
        let work = cx.background_executor().spawn(async { system_locations() });
        let locations_task = cx.spawn(async move |view, cx| {
            let (locations, drives) = work.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(picker) = &mut view.quick_open {
                    picker.locations = locations;
                    picker.drives = drives;
                    cx.notify();
                }
            });
        });
        let options = self.controller.media_browser_options();
        self.quick_open = Some(QuickOpen {
            mode,
            directory: directory.clone(),
            entries: DirectoryEntries::Loading,
            filter: Filter::new(mode, options),
            sort: options.sort,
            list_view: options.list_view,
            include_subfolders: options.include_subfolders,
            folder_scan: None,
            show_media_favorites: false,
            repair: None,
            context: None,
            toolbar_menu: None,
            context_entrance: Entrance::default(),
            toolbar_entrance: Entrance::default(),
            selected: MediaSelection::default(),
            columns: 1,
            marquee: None,
            scroll: UniformListScrollHandle::new(),
            history: vec![directory.clone()],
            history_index: 0,
            address: None,
            address_unavailable: false,
            search: None,
            remote: None,
            search_motion: MotionState::default(),
            listing_motion: ListingMotion::default(),
            locations,
            drives: Vec::new(),
            previews: QuickPreviews::default(),
            navigation: None,
            _locations_task: locations_task,
        });
        self.drag_origin = None;
        self.slider_drag = None;
        self.seek_preview = None;
        self.last_stage_click = None;
        self.navigate_quick_open(directory, Navigation::Initial, cx);
    }

    pub(super) fn quick_open_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if event.is_held && (modifiers.alt || !matches!(key, "up" | "down" | "left" | "right")) {
            return;
        }
        if self.quick_open.as_ref().is_some_and(|p| p.repair.is_some()) {
            if key == "escape" && !self.picker_open {
                self.close_favorite_repair(cx);
            }
            return;
        }
        if self.quick_open.as_ref().is_some_and(|p| p.remote.is_some()) {
            match key {
                "escape" | "backspace" => self.quick_source_back(cx),
                "left" if modifiers.alt => self.quick_source_back(cx),
                "f5" => self.load_quick_source(cx),
                _ => {}
            }
            return;
        }
        if let Some(picker) = &mut self.quick_open
            && (picker.context.is_some() || picker.toolbar_menu.is_some())
        {
            if key == "escape" {
                picker.context = None;
                picker.toolbar_menu = None;
                cx.notify();
            }
            return;
        }
        if browser_shortcut(event) {
            match key {
                "l" => self.focus_quick_address(window, cx),
                "f" => self.focus_quick_search(window, cx),
                _ => self.toggle_quick_hidden_folders(cx),
            }
            return;
        }
        if self
            .quick_open
            .as_ref()
            .and_then(|picker| picker.address.as_ref())
            .is_some_and(|address| address.read(cx).is_focused(window))
        {
            match key {
                "escape" => {
                    if let Some(picker) = &mut self.quick_open {
                        picker.address_unavailable = false;
                        picker.navigation = None;
                    }
                    self.exit_quick_address();
                    cx.notify();
                }
                "enter" => self.submit_quick_address(cx),
                _ => {}
            }
            return;
        }
        if let Some(search) = self
            .quick_open
            .as_ref()
            .and_then(|picker| picker.search.as_ref())
            && search.input.read(cx).is_focused(window)
        {
            match key {
                "escape" => self.close_quick_search(cx),
                "enter" => {
                    self.restore_quick_focus = true;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if let Some(picker) = &mut self.quick_open
            && picker.selection_key(key, modifiers)
        {
            cx.notify();
            return;
        }
        match key {
            "escape" if self.quick_open.as_ref().is_some_and(|p| p.search.is_some()) => {
                self.close_quick_search(cx)
            }
            "escape" => self.close_quick_open(cx),
            "enter" => self.open_quick_selection(cx),
            "left" if modifiers.alt => self.quick_open_back(cx),
            "right" if modifiers.alt => self.quick_open_forward(cx),
            "backspace" | "up" if key == "backspace" || modifiers.alt => {
                if let Some(parent) = self
                    .quick_open
                    .as_ref()
                    .and_then(|picker| picker.directory.parent())
                {
                    self.quick_open_directory(parent.to_path_buf(), cx);
                }
            }
            "f5" if self
                .quick_open
                .as_ref()
                .is_some_and(|p| p.show_media_favorites) =>
            {
                self.show_quick_media_favorites(cx);
            }
            "f5" => {
                if let Some(picker) = &self.quick_open {
                    self.quick_open_directory(picker.directory.clone(), cx);
                }
            }
            _ => {}
        }
    }

    fn quick_open_back(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &self.quick_open
            && picker.show_media_favorites
        {
            self.quick_open_directory(picker.directory.clone(), cx);
            return;
        }
        if let Some(picker) = &self.quick_open
            && picker.can_go_back()
        {
            let index = picker.history_index - 1;
            self.navigate_quick_open(
                picker.history[index].clone(),
                Navigation::History(index),
                cx,
            );
        }
    }

    fn quick_open_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &self.quick_open
            && picker.can_go_forward()
        {
            let index = picker.history_index + 1;
            self.navigate_quick_open(
                picker.history[index].clone(),
                Navigation::History(index),
                cx,
            );
        }
    }

    fn quick_locations(&self) -> &[(QuickLocation, PathBuf)] {
        self.quick_open
            .as_ref()
            .map_or(&[], |picker| &picker.locations)
    }

    fn quick_drives(&self) -> &[PathBuf] {
        self.quick_open
            .as_ref()
            .map_or(&[], |picker| &picker.drives)
    }

    fn quick_favorites(&self) -> &[PathBuf] {
        self.controller.favorite_directories()
    }

    fn toggle_quick_favorite(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        self.controller.toggle_favorite_directory(directory);
        self.schedule_samples(cx);
        cx.notify();
    }

    fn show_quick_media_favorites(&mut self, cx: &mut Context<Self>) {
        if self
            .quick_open
            .as_ref()
            .is_none_or(|picker| picker.mode == QuickOpenMode::AppendFolder)
        {
            return;
        }
        self.exit_quick_address();
        let paths = self.controller.favorite_media().to_vec();
        if let Some(picker) = &mut self.quick_open {
            self.restore_quick_focus |= picker.search.take().is_some();
            picker.address_unavailable = false;
            picker.reset_listing(cx);
            picker.entries = DirectoryEntries::Loading;
            if !picker.show_media_favorites {
                picker.restart_listing_motion();
            }
            picker.show_media_favorites = true;
            let sort = picker.sort;
            let filter = picker.filter;
            let work = cx.background_executor().spawn(async move {
                let entries = paths.into_iter().map(Entry::favorite).collect();
                Listing::new(entries, sort, filter)
            });
            picker.navigation = Some(cx.spawn(async move |view, cx| {
                let entries = work.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(picker) = &mut view.quick_open {
                        if let Some(task) = picker.navigation.take() {
                            task.detach();
                        }
                        picker.entries = DirectoryEntries::Ready(entries);
                        picker.apply_listing_options();
                        picker.restart_listing_motion();
                        cx.notify();
                    }
                });
            }));
            cx.notify();
        }
    }

    fn quick_media_is_favorite(&self, path: &Path) -> bool {
        self.controller.is_media_favorite(path)
    }

    fn toggle_quick_hidden_folders(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.show_media_favorites {
            return;
        }
        picker.filter.show_dot_folders = !picker.filter.show_dot_folders;
        self.refresh_quick_listing(true, cx);
    }

    fn save_quick_listing_options(&mut self, cx: &Context<Self>) {
        let Some(picker) = &self.quick_open else {
            return;
        };
        self.controller.set_media_browser_options(BrowserOptions {
            sort: picker.sort,
            category: picker.filter.category,
            only_media: picker.filter.only_media,
            list_view: picker.list_view,
            include_subfolders: picker.include_subfolders,
        });
        self.schedule_samples(cx);
    }

    fn refresh_quick_listing(&mut self, filter_changed: bool, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.navigation.is_none()
            && let DirectoryEntries::Ready(listing) = &picker.entries
            && listing.needs_rescan(picker.sort)
        {
            let path = picker.directory.clone();
            self.navigate_quick_open(path, Navigation::Refresh, cx);
            return;
        }
        picker.apply_listing_options();
        if filter_changed && picker.showing_search_results() {
            self.reload_quick_search(cx);
        } else {
            picker.reset_listing(cx);
            picker.restart_listing_motion();
        }
        cx.notify();
    }

    fn set_quick_media_favorites(
        &mut self,
        paths: Vec<PathBuf>,
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        self.controller.set_media_favorites(paths, favorite);
        if self
            .quick_open
            .as_ref()
            .is_some_and(|picker| picker.show_media_favorites)
        {
            self.show_quick_media_favorites(cx);
        }
        self.schedule_samples(cx);
        cx.notify();
    }

    fn reveal_quick_entry(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(path) = path.to_str() {
            self.send("revealBrowserFile", json!(path), cx);
        }
    }

    fn focus_quick_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let address = picker.address.get_or_insert_with(|| {
            AddressInput::inline(picker.directory.to_string_lossy().into_owned(), cx)
        });
        address.update(cx, |input, cx| input.focus(window, cx));
        self.restore_quick_focus = false;
        cx.notify();
    }

    pub(super) fn exit_quick_address(&mut self) {
        if let Some(picker) = &mut self.quick_open
            && picker.address.take().is_some()
        {
            self.restore_quick_focus = true;
        }
    }

    fn submit_quick_address(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.quick_open else {
            return;
        };
        let Some(address) = &picker.address else {
            return;
        };
        let text = address.read(cx).text().trim();
        let Some(path) = address_path(text, &picker.directory) else {
            if let Some(picker) = &mut self.quick_open {
                picker.address_unavailable = true;
                picker.navigation = None;
                cx.notify();
            }
            return;
        };
        self.navigate_quick_open(path, Navigation::Address, cx);
    }

    pub(super) fn quick_open_directory(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        self.exit_quick_address();
        self.navigate_quick_open(directory, Navigation::NewLocation, cx);
    }

    fn navigate_quick_open(
        &mut self,
        directory: PathBuf,
        navigation: Navigation,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        picker.folder_scan = None;
        picker.repair = None;
        if !matches!(navigation, Navigation::Refresh) && picker.search.take().is_some() {
            picker.reset_listing(cx);
            self.restore_quick_focus |= picker.address.is_none();
        }
        picker.address_unavailable = false;
        picker.context = None;
        picker.toolbar_menu = None;
        let mode = picker.mode;
        let filter = picker.filter;
        let sort = picker.sort;
        let path = directory.clone();
        let cache = self.controller.browser_cache_directory();
        let work = cx.background_executor().spawn(async move {
            let path = std::path::absolute(&path)?;
            if matches!(navigation, Navigation::Address)
                && mode != QuickOpenMode::AppendFolder
                && is_supported_media_path(&path)
                && fs::metadata(&path).is_ok_and(|metadata| metadata.is_file())
            {
                return Ok((path, None));
            }
            scan_directory(&path, sort, filter, cache.as_deref())
                .map(|entries| (path, Some(entries)))
        });
        picker.navigation = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(task) = view
                    .quick_open
                    .as_mut()
                    .and_then(|picker| picker.navigation.take())
                {
                    task.detach();
                }
                match result {
                    Ok((path, Some(entries))) => {
                        if view
                            .quick_open
                            .as_ref()
                            .is_some_and(|picker| entries.needs_rescan(picker.sort))
                        {
                            view.navigate_quick_open(path, navigation, cx);
                            return;
                        }
                        if !matches!(navigation, Navigation::Refresh) {
                            view.exit_quick_address();
                        }
                        view.controller.remember_media_directory(&path);
                        view.schedule_samples(cx);
                        if let Some(picker) = &mut view.quick_open {
                            picker.reset_listing(cx);
                            picker.entries = DirectoryEntries::Ready(entries);
                            picker.apply_listing_options();
                            picker.restart_listing_motion();
                            picker.show_media_favorites = false;
                            match navigation {
                                Navigation::Initial => picker.history[0] = path.clone(),
                                Navigation::History(index) => picker.history_index = index,
                                _ if picker.directory != path => {
                                    picker.history.truncate(picker.history_index + 1);
                                    picker.history.push(path.clone());
                                    picker.history_index = picker.history.len() - 1;
                                }
                                _ => {}
                            }
                            picker.directory = path;
                        }
                    }
                    Ok((path, None)) => {
                        view.accept_quick_paths(mode, vec![path], cx);
                    }
                    Err(_) => {
                        if matches!(navigation, Navigation::Initial)
                            && let Some(home) = home_directory().filter(|home| home != &directory)
                        {
                            view.navigate_quick_open(home, Navigation::Initial, cx);
                            return;
                        }
                        if let Some(picker) = &mut view.quick_open {
                            if matches!(picker.entries, DirectoryEntries::Loading) {
                                picker.entries = DirectoryEntries::Unreadable;
                            } else {
                                picker.address_unavailable = true;
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn click_quick_entry(
        &mut self,
        index: usize,
        search_path: Option<&Path>,
        click: EntryClick,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let filter = picker.filter;
        let Some((entries, selected)) = picker.selection_parts() else {
            return;
        };
        // A final sort can land between painting the card and delivering its click.
        let index = if let Some(path) = search_path {
            let Some(i) = entries.range(0, entries.len()).position(|e| e.path == path) else {
                return;
            };
            i
        } else {
            index
        };
        let Some(entry) = entries.get(index) else {
            return;
        };
        if entry.unavailable {
            if matches!(click, EntryClick::Activate | EntryClick::Select) {
                let path = entry.path.clone();
                self.show_favorite_repair(path, cx);
            }
        } else if entry.kind == EntryKind::Folder
            && (matches!(click, EntryClick::Activate) || filter.mode == QuickOpenMode::AppendFolder)
        {
            let path = entry.path.clone();
            self.quick_open_directory(path, cx);
        } else if filter.selectable(entry) {
            match click {
                EntryClick::Activate => {
                    let path = entry.path.clone();
                    self.accept_quick_paths(filter.mode, vec![path], cx);
                    return;
                }
                EntryClick::Select => selected.select(index),
                EntryClick::Toggle => selected.toggle(index),
                EntryClick::Extend { additive } => selected.extend_to(
                    index,
                    (0..entries.len())
                        .filter(|&i| entries.get(i).is_some_and(|e| filter.selectable(e))),
                    additive,
                ),
            }
            self.restore_quick_focus = true;
            cx.notify();
        }
    }

    fn open_quick_selection(&mut self, cx: &mut Context<Self>) {
        let append = self
            .quick_open
            .as_ref()
            .is_some_and(|p| p.mode != QuickOpenMode::Open);
        self.submit_quick_selection(append, cx)
    }

    fn submit_quick_selection(&mut self, append: bool, cx: &mut Context<Self>) {
        let Some(picker) = &self.quick_open else {
            return;
        };
        if picker.navigation.is_some() || picker.folder_scan.is_some() {
            return;
        }
        let DirectoryEntries::Ready(entries) = picker.visible_entries() else {
            return;
        };
        if picker.mode == QuickOpenMode::AppendFolder {
            self.start_folder_scan(vec![(picker.directory.clone(), true)], true, cx);
            return;
        }
        let items: Vec<_> = picker
            .selected
            .indices()
            .filter_map(|i| entries.get(i))
            .filter(|e| picker.filter.selectable(e))
            .map(|e| (e.path.clone(), e.kind == EntryKind::Folder))
            .collect();
        if items.iter().any(|(_, dir)| *dir) {
            self.start_folder_scan(items, append, cx);
        } else {
            self.open_quick_files(
                items
                    .into_iter()
                    .map(|(p, _)| p.to_string_lossy().into_owned())
                    .collect(),
                append,
                cx,
            );
        }
    }

    fn open_quick_files(&mut self, paths: Vec<String>, append: bool, cx: &mut Context<Self>) {
        if !paths.is_empty() {
            self.close_quick_open(cx);
            self.open_files(super::FileRequest::from_selection(paths), append, cx);
        }
    }

    pub(super) fn accept_quick_drop(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let Some(picker) = &self.quick_open else {
            return false;
        };
        if picker.repair.is_none() {
            self.accept_quick_paths(picker.mode, paths.to_vec(), cx);
        }
        true
    }

    fn accept_quick_paths(
        &mut self,
        mode: QuickOpenMode,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.close_quick_open(cx);
        let paths = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let command = if mode == QuickOpenMode::Open {
            PlaybackCommand::Open(paths)
        } else {
            PlaybackCommand::Append(paths)
        };
        self.playback(command, cx);
    }

    pub(super) fn reset_quick_previews(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.quick_open {
            // A privacy transition must also invalidate pending batch actions.
            picker.context = None;
            picker.context_entrance = Entrance::default();
            picker.repair = None;
            picker.marquee = None;
            picker.selected.clear();
            picker.previews.release(cx);
        }
    }

    pub(super) fn close_quick_open(&mut self, cx: &mut Context<Self>) {
        self.exit_quick_address();
        if let Some(mut picker) = self.quick_open.take() {
            self.restore_quick_focus |= picker.search.take().is_some();
            picker.previews.release(cx);
            if !self.ui.playlist {
                self.media_details = Default::default();
            }
        }
        self.last_stage_click = None;
        self.drag_origin = None;
        self.last_pointer = None;
        self.slider_drag = None;
        self.seek_preview = None;
        self.activity(cx);
        cx.notify();
    }
}

fn address_path(text: &str, directory: &Path) -> Option<PathBuf> {
    let text = text.trim_matches('"');
    if text.is_empty() {
        return None;
    }
    if text == "~" {
        return home_directory();
    }
    if let Some(relative) = text.strip_prefix(r"~\").or_else(|| text.strip_prefix("~/")) {
        return home_directory().map(|home| home.join(relative));
    }
    Some(directory.join(text))
}

fn scan_directory(
    directory: &Path,
    sort: Sort,
    filter: Filter,
    root: Option<&Path>,
) -> io::Result<Listing> {
    let cache = root.and_then(|root| cache::DirectoryCache::open(root, directory, sort));
    if let Some(listing) = cache
        .as_ref()
        .and_then(|cache| cache.read(directory, sort, filter))
    {
        return Ok(listing);
    }
    let mut cacheable = true;
    let entries = fs::read_dir(directory)?
        .filter_map(|entry| {
            let entry = entry.inspect_err(|_| cacheable = false).ok()?;
            let file_type = entry.file_type().inspect_err(|_| cacheable = false).ok()?;
            cacheable &= !file_type.is_symlink();
            let path = entry.path();
            let is_directory = file_type.is_dir() || (file_type.is_symlink() && path.is_dir());
            let kind = if is_directory {
                EntryKind::Folder
            } else {
                file_kind(&path)
            };
            Some(Entry::new(path, kind, entry.metadata().ok()))
        })
        .collect();
    let listing = Listing::new(entries, sort, filter);
    if cacheable && let Some(cache) = cache {
        cache.save(directory, &listing, sort);
    }
    Ok(listing)
}

fn is_dot_named(name: &OsStr) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

#[cfg(all(test, windows))]
impl QuickOpen {
    pub(super) fn prepare_selection_probe(&mut self, list: bool) {
        self.filter = Filter::new(self.mode, BrowserOptions::default());
        self.sort = Sort::default();
        self.list_view = list;
    }

    pub(super) fn probe_selection_state(&self) -> Option<(gpui::ScrollHandle, Vec<usize>)> {
        let scroll = self.scroll.0.borrow().base_handle.clone();
        (self.navigation.is_none() && scroll.bounds_for_item(0).is_some())
            .then(|| (scroll, self.selected.indices().collect()))
    }

    pub(super) fn probe_import_options(&self, expected: &Path) -> Option<bool> {
        (self.mode == QuickOpenMode::AppendFolder
            && self.directory == expected
            && self.navigation.is_none()
            && self.context.is_none()
            && self.folder_scan.is_none()
            && self.selected.is_empty())
        .then_some(self.include_subfolders)
    }
}

#[cfg(all(test, windows))]
pub(super) async fn probe_open_video(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    let media = PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_MEDIA").unwrap());
    window.update(cx, |v, _, cx| {
        v.show_quick_open(QuickOpenMode::Open, cx);
        v.quick_open_directory(media.parent().unwrap().to_owned(), cx);
    })?;
    for _ in 0..100 {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(50))
            .await;
        if window.update(cx, |v, _, cx| {
            v.click_quick_entry(0, Some(&media), EntryClick::Activate, cx);
            v.quick_open.is_none()
        })? {
            return Ok(());
        }
    }
    anyhow::bail!("video not found in the built-in browser")
}

#[cfg(all(test, windows))]
pub(super) async fn probe_hover(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use gpui::{MouseExitEvent, MouseMoveEvent, PlatformInput, point, px};
    use std::time::{Duration, Instant};
    let media = PathBuf::from(std::env::var_os("OPENPLAYER_BENCH_MEDIA").unwrap());
    let executor = cx.background_executor().clone();
    let wait = |ms| executor.timer(Duration::from_millis(ms));
    let main = window.update(cx, |_, w, _| w.window_handle())?;
    for i in 0..4 {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(64.), px(112.)),
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
        })?;
        window.update(cx, |v, _, cx| {
            assert!(!v.pointer_exited);
            v.show_quick_open(QuickOpenMode::Open, cx);
            v.quick_open_directory(media.parent().unwrap().to_owned(), cx);
        })?;
        let start = Instant::now();
        while !window.update(cx, |v, _, _| {
            v.chrome_visible
                && v.quick_open
                    .as_ref()
                    .is_some_and(|p| matches!(p.entries, DirectoryEntries::Ready(_)))
        })? {
            anyhow::ensure!(
                start.elapsed() < Duration::from_secs(5),
                "browser did not open"
            );
            wait(16).await;
        }
        if i == 0 && !window.update(cx, |v, _, cx| v.reduced_motion || cx.reduce_motion())? {
            let start = Instant::now();
            window.update(cx, |v, _, cx| v.quick_preview_hover(&media, true, 0., cx))?;
            while !window.update(cx, |v, _, _| v.quick_hover_progress(&media).is_some())? {
                anyhow::ensure!(start.elapsed() < Duration::from_secs(5), "no hover frame");
                wait(10).await;
            }
            eprintln!(
                "browser first preview including hover delay {:?}",
                start.elapsed()
            );
        }
        window.update(cx, |v, _, cx| v.close_quick_open(cx))?;
        if i % 2 == 1 {
            wait(90).await;
        }
        main.update(cx, |_, w, cx| {
            w.dispatch_event(PlatformInput::MouseExited(MouseExitEvent::default()), cx);
        })?;
        wait(350).await;
        anyhow::ensure!(
            window.update(cx, |v, _, _| v.pointer_exited && !v.chrome_visible)?,
            "controls stayed visible after browser cycle {i}"
        );
    }
    Ok(())
}

#[cfg(all(test, windows))]
pub(super) async fn probe_search(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("字幕演示"))?;
    fs::create_dir(dir.path().join("Example"))?;
    window.update(cx, |v, _, cx| {
        v.show_quick_open(QuickOpenMode::Open, cx);
        v.quick_open_directory(dir.path().to_owned(), cx);
    })?;
    let now = Instant::now();
    let delay = |cx: &gpui::AsyncApp| cx.background_executor().timer(Duration::from_millis(100));
    while window.update(cx, |v, _, _| {
        v.quick_open.as_ref().unwrap().navigation.is_some()
    })? {
        anyhow::ensure!(now.elapsed() < Duration::from_secs(5), "Loading directory");
        delay(cx).await;
    }
    let input = window.update(cx, |v, w, cx| {
        v.focus_quick_search(w, cx);
        v.quick_open
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .input
            .clone()
    })?;
    for (key, name) in [("zmys", "字幕演示"), ("example", "Example")] {
        address::type_query(window, cx, input.clone(), key).await?;
        let now = Instant::now();
        while !window.update(cx, |v,_,_| {
            let entries=v.quick_open.as_ref().unwrap().visible_entries();
            matches!(entries,DirectoryEntries::Ready(items) if items.len()==1 && items.get(0).is_some_and(|e| e.path.ends_with(name)))
        })? {
            anyhow::ensure!(now.elapsed()<Duration::from_secs(4),"No match for {key}");
            delay(cx).await;
        }
    }
    let field = window.update(cx, |v, w, cx| {
        v.focus_quick_address(w, cx);
        v.quick_open.as_ref().unwrap().address.clone().unwrap()
    })?;
    address::type_query(window, cx, field, "folder").await?;
    window.update(cx, |v, _, cx| v.close_quick_open(cx))?;
    eprintln!("CADENCE keyboard browser=zmys,example address=folder");
    if let Some(path) = std::env::var_os("OPENPLAYER_SEARCH_BENCH") {
        probe_streaming_search(window, cx, PathBuf::from(path)).await?;
    }
    Ok(())
}

#[cfg(all(test, windows))]
async fn probe_streaming_search(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
    path: PathBuf,
) -> anyhow::Result<()> {
    use gpui::EntityInputHandler;
    use std::time::{Duration, Instant};
    window.update(cx, |v, _, cx| {
        v.show_quick_open(QuickOpenMode::Open, cx);
        let picker = v.quick_open.as_mut().unwrap();
        picker.filter.only_media = true;
        picker.sort = Sort {
            by: crate::player::browser_options::SortBy::Size,
            descending: true,
        };
        v.quick_open_directory(path, cx);
    })?;
    let now = Instant::now();
    while window.update(cx, |v, _, _| {
        v.quick_open.as_ref().unwrap().navigation.is_some()
    })? {
        anyhow::ensure!(
            now.elapsed() < Duration::from_secs(10),
            "Directory not ready"
        );
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    let start = Instant::now();
    window.update(cx, |v, w, cx| {
        v.focus_quick_search(w, cx);
        let field = &v
            .quick_open
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .input;
        field.update(cx, |i, cx| i.replace_text_in_range(None, "cpp", w, cx));
    })?;
    let mut first = None;
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(5))
            .await;
        let done = window.update(cx, |v, _, cx| -> anyhow::Result<bool> {
            let picker = v.quick_open.as_ref().unwrap();
            let DirectoryEntries::Ready(entries) = picker.visible_entries() else {
                return Ok(false);
            };
            let progress = picker.search.as_ref().unwrap().progress();
            let count = entries.len();
            if let Some(path) = &first {
                if progress.is_none() {
                    anyhow::ensure!(
                        picker
                            .selected
                            .indices()
                            .any(|i| entries.get(i).is_some_and(|e| &e.path == path)),
                        "Selection changed"
                    );
                    eprintln!(
                        "CADENCE search complete={:?} count={count} selection=true",
                        start.elapsed()
                    );
                    return Ok(true);
                }
            } else if let Some(entry) = entries.get(0)
                && picker.scroll.0.borrow().base_handle.bounds().size.height > gpui::px(0.)
            {
                let path = entry.path.clone();
                eprintln!(
                    "CADENCE search grid={:?} count={count} ongoing={}",
                    start.elapsed(),
                    progress.is_some()
                );
                v.click_quick_entry(0, Some(&path), EntryClick::Select, cx);
                first = Some(path);
            }
            Ok(false)
        })??;
        if done {
            break;
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(30),
            "No selectable match"
        );
    }
    window.update(cx, |v, _, cx| v.close_quick_open(cx))?;
    Ok(())
}
