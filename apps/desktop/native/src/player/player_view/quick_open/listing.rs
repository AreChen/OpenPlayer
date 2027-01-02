use std::{cmp::Reverse, collections::HashMap, fs::Metadata, path::PathBuf, time::SystemTime};

use gpui::SharedString;

use super::{
    MediaSelection, QuickOpenMode, is_dot_named, is_supported_media_path, previews::is_video_file,
};
use crate::{
    media_paths::{
        natural_name_key,
        sort::{episode_key, pinyin_key, smart_name_key},
    },
    player::browser_options::{BrowserOptions, Category, Sort, SortBy},
};

#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
pub(super) enum EntryKind {
    Folder,
    Video,
    Audio,
    Other,
}

impl EntryKind {
    pub(super) fn is_media(self) -> bool {
        matches!(self, Self::Video | Self::Audio)
    }

    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Video => "frames",
            Self::Audio => "headphones",
            Self::Other => "file",
        }
    }
}

#[derive(Clone)]
pub(super) struct Entry {
    pub(super) path: PathBuf,
    pub(super) name: SharedString,
    pub(super) kind: EntryKind,
    modified: Option<SystemTime>,
    pub(super) size: Option<u64>,
    // Only explicit favorite lookups can set this. A cached directory row
    // without metadata is still a normal entry.
    pub(super) unavailable: bool,
}

impl Entry {
    pub(super) fn new(path: PathBuf, kind: EntryKind, metadata: Option<Metadata>) -> Self {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
            .into();
        Self {
            path,
            name,
            kind,
            unavailable: false,
            modified: metadata.as_ref().and_then(|data| data.modified().ok()),
            size: metadata
                .filter(|data| data.is_file())
                .map(|data| data.len()),
        }
    }

    pub(super) fn favorite(path: PathBuf) -> Self {
        let kind = file_kind(&path);
        let metadata = std::fs::metadata(&path).ok().filter(|meta| meta.is_file());
        let unavailable = metadata.is_none();
        let mut entry = Self::new(path, kind, metadata);
        entry.unavailable = unavailable;
        entry
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Filter {
    pub(super) only_media: bool,
    pub(super) category: Category,
    pub(super) show_dot_folders: bool,
    pub(super) mode: QuickOpenMode,
}

impl Filter {
    pub(super) fn new(mode: QuickOpenMode, options: BrowserOptions) -> Self {
        Self {
            only_media: options.only_media,
            category: options.category,
            show_dot_folders: false,
            mode,
        }
    }

    pub(super) fn includes(self, kind: EntryKind) -> bool {
        if self.mode == QuickOpenMode::AppendFolder {
            // Folder import ignores the file picker's category and media-only
            // switches. Show navigable folders plus the files it can import.
            return kind == EntryKind::Folder || kind.is_media();
        }
        if kind == EntryKind::Folder {
            return !self.only_media;
        }
        match self.category {
            Category::All => !self.only_media || kind.is_media(),
            Category::Video => kind == EntryKind::Video,
            Category::Audio => kind == EntryKind::Audio,
            Category::Folders => false,
        }
    }

    pub(super) fn selectable(self, entry: &Entry) -> bool {
        self.mode != QuickOpenMode::AppendFolder
            && !entry.unavailable
            && (entry.kind.is_media() || entry.kind == EntryKind::Folder)
    }
}

pub(super) fn file_kind(path: &std::path::Path) -> EntryKind {
    if !is_supported_media_path(path) {
        EntryKind::Other
    } else if is_video_file(path) {
        EntryKind::Video
    } else {
        EntryKind::Audio
    }
}

pub(super) struct Listing {
    entries: Vec<Entry>,
    pub(super) from_cache: bool,
    visible: Vec<usize>,
    sort: Sort,
    filter: Filter,
}

impl Listing {
    pub(super) fn new(mut entries: Vec<Entry>, sort: Sort, filter: Filter) -> Self {
        sort_entries(&mut entries, sort);
        let mut listing = Self {
            entries,
            from_cache: false,
            visible: Vec::new(),
            sort,
            filter,
        };
        listing.apply_filter(filter);
        listing
    }

    pub(super) fn cached(entries: Vec<Entry>, saved: Sort, sort: Sort, filter: Filter) -> Self {
        let mut listing = Self {
            entries,
            from_cache: true,
            visible: Vec::new(),
            sort,
            filter,
        };
        if saved != sort {
            sort_entries(&mut listing.entries, sort);
        }
        listing.apply_filter(filter);
        listing
    }

    // Search batches already passed the active filter. Keep their discovery
    // order until the worker returns the fully sorted result.
    pub(super) fn append_hits(&mut self, hits: Vec<Entry>) {
        let start = self.entries.len();
        self.entries.extend(hits);
        self.visible.extend(start..self.entries.len());
    }

    pub(super) fn media_indices(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.len()).filter(|&i| {
            self.get(i)
                .is_some_and(|entry| entry.kind.is_media() && self.filter.selectable(entry))
        })
    }

    #[cfg(test)]
    pub(super) fn selected_paths<'a>(
        &'a self,
        selection: &'a MediaSelection<usize>,
    ) -> impl Iterator<Item = &'a PathBuf> {
        selection.indices().filter_map(|i| {
            let entry = self.get(i)?;
            self.filter.selectable(entry).then_some(&entry.path)
        })
    }

    pub(super) fn media_step(
        &self,
        focus: Option<usize>,
        forward: bool,
        step: usize,
    ) -> Option<usize> {
        let media = |&i: &usize| {
            self.get(i)
                .is_some_and(|e| e.kind.is_media() && self.filter.selectable(e))
        };
        let Some(from) = focus.filter(media) else {
            return if forward {
                self.media_indices().next()
            } else {
                self.media_indices().next_back()
            };
        };
        // Up/down keep the current column if possible. A partial last row,
        // folders or unsupported files can put the target outside the media.
        if forward {
            let target = (from + step).min(self.len() - 1);
            (target..self.len())
                .find(media)
                .or_else(|| (from..target).rev().find(media))
        } else {
            let target = from.saturating_sub(step);
            (0..=target)
                .rev()
                .find(media)
                .or_else(|| (target + 1..=from).find(media))
        }
    }

    pub(super) fn remap_selection(&self, sorted: &Self, selected: &mut MediaSelection<usize>) {
        if selected.is_empty() && selected.focus().is_none() {
            return;
        }
        let by_path: HashMap<_, _> = sorted
            .range(0, sorted.len())
            .enumerate()
            .filter(|(_, entry)| sorted.filter.selectable(entry))
            .map(|(i, entry)| (&entry.path, i))
            .collect();
        selected.remap(|i| by_path.get(&self.get(i)?.path).copied());
    }

    pub(super) fn all(&self) -> &[Entry] {
        &self.entries
    }

    pub(super) fn needs_rescan(&self, sort: Sort) -> bool {
        self.from_cache && super::cache::needs_metadata(sort)
    }

    pub(super) fn apply(&mut self, sort: Sort, filter: Filter) {
        if self.sort == sort && self.filter == filter {
            return;
        }
        if self.sort != sort {
            sort_entries(&mut self.entries, sort);
            self.sort = sort;
        }
        self.filter = filter;
        self.apply_filter(filter);
    }

    fn apply_filter(&mut self, filter: Filter) {
        self.visible.clear();
        self.visible.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    filter.includes(entry.kind)
                        && (filter.show_dot_folders
                            || entry.kind != EntryKind::Folder
                            || !entry.path.file_name().is_some_and(is_dot_named))
                })
                .map(|(index, _)| index),
        );
    }

    pub(super) fn len(&self) -> usize {
        self.visible.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    pub(super) fn get(&self, index: usize) -> Option<&Entry> {
        self.visible.get(index).map(|&index| &self.entries[index])
    }

    pub(super) fn range(&self, start: usize, end: usize) -> impl Iterator<Item = &Entry> {
        self.visible[start.min(self.len())..end.min(self.len())]
            .iter()
            .map(|&index| &self.entries[index])
    }
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum SortValue {
    Name,
    Episode(Option<(u32, u32)>),
    Type(EntryKind, String),
    Modified(Option<SystemTime>),
    Size(Option<u64>),
}

pub(super) fn sort_entries(entries: &mut [Entry], sort: Sort) {
    let key = |entry: &Entry| {
        let value = match sort.by {
            SortBy::Name | SortBy::Smart | SortBy::Pinyin => SortValue::Name,
            SortBy::Episode => SortValue::Episode(episode_key(&entry.name)),
            SortBy::Type => SortValue::Type(
                entry.kind,
                entry
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default(),
            ),
            SortBy::Modified => SortValue::Modified(entry.modified),
            SortBy::Size => SortValue::Size(entry.size),
        };
        (
            entry.kind != EntryKind::Folder,
            matches!(
                value,
                SortValue::Modified(None) | SortValue::Size(None) | SortValue::Episode(None)
            ),
            (
                value,
                match sort.by {
                    SortBy::Smart | SortBy::Episode => smart_name_key(&entry.name),
                    SortBy::Pinyin => pinyin_key(&entry.name),
                    _ => natural_name_key(&entry.name),
                },
            ),
        )
    };
    if sort.descending {
        entries.sort_by_cached_key(|entry| {
            let (is_file, no_metadata, order) = key(entry);
            (is_file, no_metadata, Reverse(order))
        });
    } else {
        entries.sort_by_cached_key(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_selection_excludes_directories_hidden_files_and_non_media() {
        let sort = Sort::default();
        let filter = Filter::new(QuickOpenMode::Open, BrowserOptions::default());
        let mut listing = Listing::new(
            vec![
                Entry::new("a.mp4".into(), EntryKind::Video, None),
                Entry::new("b.txt".into(), EntryKind::Other, None),
                Entry::new("c.wav".into(), EntryKind::Audio, None),
                Entry::new("d.mp4".into(), EntryKind::Video, None),
                Entry::new("folder".into(), EntryKind::Folder, None),
            ],
            sort,
            filter,
        );
        assert_eq!(listing.media_indices().collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(listing.media_step(None, true, 3), Some(1));
        assert_eq!(listing.media_step(Some(1), true, 1), Some(3));
        assert_eq!(listing.media_step(Some(4), false, 3), Some(1));
        assert_eq!(listing.media_step(Some(3), true, 3), Some(4));
        let mut selected = MediaSelection::default();
        selected.select(0);
        assert_eq!(
            listing.selected_paths(&selected).next(),
            Some(&PathBuf::from("folder"))
        );
        selected.select(4);
        selected.extend_to(1, listing.media_indices(), false);
        assert_eq!(
            listing.selected_paths(&selected).collect::<Vec<_>>(),
            ["a.mp4", "c.wav", "d.mp4"].map(std::path::Path::new)
        );
        listing.apply(
            sort,
            Filter {
                category: Category::Video,
                ..filter
            },
        );
        selected.select_all(listing.media_indices());
        assert_eq!(
            listing.selected_paths(&selected).collect::<Vec<_>>(),
            ["a.mp4", "d.mp4"].map(std::path::Path::new)
        );
        listing.apply(
            sort,
            Filter {
                mode: QuickOpenMode::AppendFolder,
                category: Category::Folders,
                only_media: true,
                ..filter
            },
        );
        assert_eq!(
            listing
                .range(0, listing.len())
                .map(|e| e.name.as_ref())
                .collect::<Vec<_>>(),
            ["folder", "a.mp4", "c.wav", "d.mp4"]
        );
        assert!(listing.media_step(None, true, 1).is_none());
        assert!(listing.selected_paths(&selected).next().is_none());
        selected.select_all(listing.media_indices());
        assert!(selected.is_empty());
    }

    #[test]
    fn sorts_numbered_names_naturally_and_keeps_folders_first_in_both_directions() {
        let filter = Filter::new(QuickOpenMode::Open, BrowserOptions::default());
        let sort = Sort::default();
        let mut listing = Listing::new(
            vec![
                Entry::new("Clip-10.mp4".into(), EntryKind::Video, None),
                Entry::new("Clip-2.mp4".into(), EntryKind::Video, None),
                Entry::new("Zebra".into(), EntryKind::Folder, None),
            ],
            sort,
            filter,
        );
        let names = |listing: &Listing| {
            listing
                .range(0, listing.len())
                .map(|entry| entry.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&listing), ["Zebra", "Clip-2.mp4", "Clip-10.mp4"]);
        listing.apply(
            Sort {
                descending: true,
                ..sort
            },
            filter,
        );
        assert_eq!(names(&listing), ["Zebra", "Clip-10.mp4", "Clip-2.mp4"]);
    }

    #[test]
    fn only_media_hides_folders_and_non_media_until_turned_off() {
        let filter = Filter::new(
            QuickOpenMode::Open,
            BrowserOptions {
                only_media: true,
                ..BrowserOptions::default()
            },
        );
        let sort = Sort::default();
        let mut listing = Listing::new(
            vec![
                Entry::new("Clips".into(), EntryKind::Folder, None),
                Entry::new("Film.mp4".into(), EntryKind::Video, None),
                Entry::new("Music.wav".into(), EntryKind::Audio, None),
                Entry::new("Notes.txt".into(), EntryKind::Other, None),
            ],
            sort,
            filter,
        );
        assert_eq!(listing.len(), 2);
        assert!(
            listing
                .range(0, listing.len())
                .all(|entry| entry.kind.is_media())
        );
        listing.apply(
            sort,
            Filter {
                only_media: false,
                ..filter
            },
        );
        assert_eq!(listing.len(), 4);
        assert!(
            listing
                .get(0)
                .is_some_and(|entry| entry.kind == EntryKind::Folder)
        );
    }
}
