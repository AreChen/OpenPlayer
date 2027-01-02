use std::{path::PathBuf, rc::Rc};

use gpui::{Context, Div, MouseButton, Pixels, Point, Rgba, Window, div, prelude::*, px};
use gpui_ce_motion::Frame;
use openplayer_plugin_sdk::{MediaMenuOrigin, MediaMenuSelection};

use super::super::{DirectoryEntries, EntryKind, PlayerView};
#[cfg(all(test, windows))]
use crate::player::player_view::cadence_probe::package_drop::marker;
use crate::player::{theme::icon, widgets::row};

#[derive(Clone, PartialEq)]
pub(in crate::player::player_view::quick_open) struct QuickEntryContext {
    paths: Rc<[PathBuf]>,
    folders: Rc<[bool]>,
    plugin_selection: Option<Rc<MediaMenuSelection>>,
    all_favorite: bool,
    unavailable: bool,
    kind: EntryKind,
    position: Point<Pixels>,
}

#[derive(Clone, Copy)]
enum Action {
    Play,
    Append,
    EnterFolder,
    ToggleFolderFavorite,
    SetMediaFavorite(bool),
    Reveal,
    MediaProperties,
    Repair,
}

impl PlayerView {
    pub(in crate::player::player_view) fn current_browser_menu(
        &self,
        snapshot: &Rc<MediaMenuSelection>,
    ) -> bool {
        self.quick_open
            .as_ref()
            .and_then(|picker| picker.context.as_ref())
            .and_then(|menu| menu.plugin_selection.as_ref())
            .is_some_and(|active| Rc::ptr_eq(active, snapshot))
    }

    #[cfg(all(test, windows))]
    pub(in crate::player::player_view) fn probe_browser_favorite_action(
        &self,
    ) -> Option<(usize, bool)> {
        let context = self.quick_open.as_ref()?.context.as_ref()?;
        Some((context.paths.len(), !context.all_favorite))
    }

    pub(super) fn show_quick_entry_context(
        &mut self,
        path: PathBuf,
        kind: EntryKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let offer_plugins = kind.is_media() && self.has_media_menu();
        if let Some(picker) = &mut self.quick_open {
            let unavailable = picker.show_media_favorites
                && kind.is_media()
                && matches!(picker.visible_entries(), DirectoryEntries::Ready(entries)
                    if entries.all().iter().any(|e| e.path == path && e.unavailable));
            // Snapshot in displayed order once. Search completion can reorder
            // the list while the menu is open.
            let mut folders = vec![];
            let filter = picker.filter;
            let paths: Rc<[PathBuf]> = if !unavailable
                && (kind.is_media()
                    || kind == EntryKind::Folder
                        && filter.mode != super::super::QuickOpenMode::AppendFolder)
                && let Some((listing, selected)) = picker.selection_parts()
                && let Some(index) =
                    (0..listing.len()).find(|&i| listing.get(i).is_some_and(|e| e.path == path))
            {
                if !selected.contains(index) {
                    selected.select(index);
                }
                selected
                    .indices()
                    .filter_map(|i| listing.get(i))
                    .filter(|e| filter.selectable(e))
                    .map(|e| {
                        folders.push(e.kind == EntryKind::Folder);
                        e.path.clone()
                    })
                    .collect()
            } else {
                folders.push(kind == EntryKind::Folder);
                Rc::from([path])
            };
            if paths.is_empty() {
                return;
            }
            let has_folders = folders.contains(&true);
            let all_favorite = !has_folders
                && kind.is_media()
                && paths
                    .iter()
                    .all(|path| self.controller.is_media_favorite(path));
            picker.toolbar_menu = None;
            picker.context = Some(QuickEntryContext {
                folders: folders.into(),
                plugin_selection: if offer_plugins && !has_folders && !unavailable {
                    Self::capture_media_menu(
                        MediaMenuOrigin::Browser,
                        paths.len(),
                        paths.iter().map(PathBuf::as_path),
                    )
                } else {
                    None
                },
                paths,
                all_favorite,
                unavailable,
                kind,
                position,
            });
            self.restore_quick_focus = true;
            cx.notify();
        }
    }

    fn close_quick_entry_context(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.quick_open {
            picker.context = None;
            cx.notify();
        }
    }

    fn run_quick_entry_action(
        &mut self,
        action: Action,
        paths: &Rc<[PathBuf]>,
        cx: &mut Context<Self>,
    ) {
        // Navigation and privacy changes invalidate even an already painted menu.
        let Some(menu) = self
            .quick_open
            .as_ref()
            .and_then(|picker| picker.context.as_ref())
            .filter(|menu| Rc::ptr_eq(paths, &menu.paths))
        else {
            return;
        };
        let folders = menu.folders.clone();
        self.close_quick_entry_context(cx);
        let path = &paths[0];
        match action {
            Action::Play | Action::Append if folders.contains(&true) => {
                let items = paths.iter().cloned().zip(folders.iter().copied()).collect();
                self.start_folder_scan(items, matches!(action, Action::Append), cx);
            }
            Action::Play | Action::Append => self.open_quick_files(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect(),
                matches!(action, Action::Append),
                cx,
            ),
            Action::EnterFolder => self.quick_open_directory(path.clone(), cx),
            Action::ToggleFolderFavorite => self.toggle_quick_favorite(path.clone(), cx),
            Action::SetMediaFavorite(favorite) => {
                self.set_quick_media_favorites(paths.to_vec(), favorite, cx)
            }
            Action::Reveal => self.reveal_quick_entry(path, cx),
            Action::MediaProperties => self.open_quick_media_properties(path.clone(), cx),
            Action::Repair => self.show_favorite_repair(path.clone(), cx),
        }
    }

    pub(super) fn quick_entry_menu(
        &self,
        menu: &QuickEntryContext,
        motion: Frame,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let path = &menu.paths[0];
        let multiple = menu.paths.len() > 1;
        let reveal = (Action::Reveal, "folder", "media.quickOpen.revealDirectory");
        let other_files = [reveal];
        let play = (Action::Play, "play", "media.quickOpen.playMedia");
        let append = (Action::Append, "folderAdd", "contextMenu.appendFiles");
        let favorite = (
            Action::SetMediaFavorite(!menu.all_favorite),
            "bookmark",
            if menu.all_favorite {
                "media.quickOpen.unfavoriteMedia"
            } else {
                "media.quickOpen.favoriteMedia"
            },
        );
        let repair = [
            (Action::Repair, "folder", "media.quickOpen.repair"),
            favorite,
        ];
        let batch = [play, append, favorite];
        let files = [
            play,
            append,
            favorite,
            reveal,
            (
                Action::MediaProperties,
                "info",
                "media.quickOpen.properties",
            ),
        ];
        let mixed = [play, append];
        let directories = [
            play,
            append,
            (Action::EnterFolder, "folder", "media.quickOpen.openFolder"),
            (
                Action::ToggleFolderFavorite,
                "bookmark",
                if self
                    .quick_favorites()
                    .iter()
                    .any(|favorite| super::navigation::same_path(favorite, path))
                {
                    "media.quickOpen.unpin"
                } else {
                    "media.quickOpen.pin"
                },
            ),
            reveal,
        ];
        let actions: &[(Action, &str, &str)] = match menu.kind {
            _ if menu.unavailable => &repair,
            _ if multiple && menu.folders.contains(&true) => &mixed,
            EntryKind::Folder
                if self
                    .quick_open
                    .as_ref()
                    .is_some_and(|p| p.mode == super::super::QuickOpenMode::AppendFolder) =>
            {
                &directories[2..]
            }
            EntryKind::Folder => &directories,
            EntryKind::Other => &other_files,
            _ if multiple => &batch,
            EntryKind::Video | EntryKind::Audio => &files,
        };
        let size = window.viewport_size();
        let mut extra = match menu.kind {
            _ if menu.unavailable => vec![],
            EntryKind::Other => vec![],
            _ if multiple => vec![],
            EntryKind::Folder => self.plugin_menu_rows(Some((path, true)), cx),
            _ => self.plugin_menu_rows(Some((path, false)), cx),
        };
        if let Some(selection) = &menu.plugin_selection {
            extra.extend(self.media_menu_rows(selection, extra.is_empty(), cx));
        }
        let width = px(if menu.kind.is_media() || menu.kind == EntryKind::Folder {
            312.
        } else if extra.is_empty() {
            196.
        } else {
            244.
        })
        .min((size.width - px(16.)).max(px(64.)));
        let height = px(12. + (actions.len() + extra.len()) as f32 * 33.)
            .min((size.height - px(16.)).max(px(32.)));
        let left = menu.position.x.min(size.width - width - px(8.)).max(px(8.));
        let top = menu
            .position
            .y
            .min(size.height - height - px(8.))
            .max(px(8.));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.close_quick_entry_context(cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, _, _, cx| {
                    view.close_quick_entry_context(cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top + px(motion.target().y_px() * 0.5))
                    .opacity(0.9 + motion.target().alpha() * 0.1)
                    .w(width)
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .p_1()
                    .bg(Rgba {
                        a: 1.,
                        ..palette.strong
                    })
                    .border_1()
                    .border_color(palette.line)
                    .rounded(px(12.))
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .id("browser-entry-menu")
                    .max_h(height)
                    .overflow_y_scroll()
                    .children(
                        actions
                            .iter()
                            .enumerate()
                            .map(|(index, &(action, glyph, label))| {
                                let paths = menu.paths.clone();
                                let item = row(("quick-entry-action", index), palette, false)
                                    .flex_none()
                                    .gap_2()
                                    .text_size(px(13.))
                                    .cursor_pointer()
                                    .child(icon(glyph, palette.accent, 14.))
                                    .child(self.ui.label(label));
                                #[cfg(all(test, windows))]
                                let item = match action {
                                    Action::SetMediaFavorite(_) => item.child(marker(label)),
                                    _ => item,
                                };
                                item.on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.run_quick_entry_action(action, &paths, cx);
                                }))
                            }),
                    )
                    .children(extra),
            )
    }
}
