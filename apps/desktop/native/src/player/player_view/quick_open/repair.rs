//! Relocate saved media paths without crawling a drive or removing unavailable entries.
mod dialog;

use std::{
    collections::HashMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{Context, PathPromptOptions, Task};

use super::{DirectoryEntries, PlayerView};
use crate::media_paths::{is_supported_media_path, local_disk_path};

#[derive(Clone)]
enum Destination {
    File(PathBuf),
    Folder(PathBuf),
}

type Changes = Vec<(PathBuf, PathBuf)>;

struct Preview {
    destination: Destination,
    changes: Changes,
}

pub(super) struct Repair {
    original: Rc<PathBuf>,
    preview: Option<Preview>,
    message: Option<&'static str>,
    checking: Option<Task<()>>,
}

fn valid_file(path: &Path) -> bool {
    path.is_absolute() && path.to_str().is_some() && is_supported_media_path(path) && path.is_file()
}

fn plan_relocations(original: &Path, missing: &[PathBuf], destination: &Destination) -> Changes {
    let folder = match destination {
        Destination::File(file) => {
            return if missing.iter().any(|p| p == original)
                && !original.is_file()
                && valid_file(file)
            {
                vec![(original.to_owned(), file.clone())]
            } else {
                Vec::new()
            };
        }
        Destination::Folder(folder) => folder,
    };
    // Probe only the exact child names in the user-selected folder. Never
    // guess which of multiple missing episodes with the same name was moved.
    let mut names = HashMap::new();
    for path in missing {
        if let Some(name) = path.file_name() {
            names
                .entry(name.to_ascii_lowercase())
                .and_modify(|item| {
                    if *item != Some(path) {
                        *item = None;
                    }
                })
                .or_insert(Some(path));
        }
    }
    let mut changes = Vec::new();
    for source in names.into_values().flatten() {
        if !local_disk_path(source)
            || !fs::metadata(source).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        {
            continue;
        }
        let target = folder.join(source.file_name().expect("indexed by filename"));
        if valid_file(&target) {
            changes.push((source.clone(), target));
        }
    }
    changes.sort_unstable();
    changes
}

impl PlayerView {
    pub(super) fn show_favorite_repair(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if !picker.show_media_favorites || picker.navigation.is_some() || picker.repair.is_some() {
            return;
        }
        picker.context = None;
        picker.toolbar_menu = None;
        picker.marquee = None;
        picker.repair = Some(Repair {
            original: Rc::new(path),
            preview: None,
            message: None,
            checking: None,
        });
        self.restore_quick_focus = true;
        cx.notify();
    }

    pub(super) fn close_favorite_repair(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.quick_open {
            picker.repair = None;
            cx.notify();
        }
    }

    fn pick_replacement(&mut self, folder: bool, cx: &mut Context<Self>) {
        let Some(repair) = self.quick_open.as_ref().and_then(|p| p.repair.as_ref()) else {
            return;
        };
        if self.picker_open || repair.checking.is_some() {
            return;
        }
        let original = repair.original.clone();
        self.picker_open = true;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            let _ = view.update(cx, |view, cx| {
                view.picker_open = false;
                cx.notify();
                let Some(repair) = view.quick_open.as_mut().and_then(|p| p.repair.as_mut()) else {
                    return;
                };
                if !Rc::ptr_eq(&original, &repair.original) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            let target = if folder {
                                Destination::Folder(path)
                            } else {
                                Destination::File(path)
                            };
                            view.check_replacement(target, false, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => repair.message = Some("media.quickOpen.pathUnavailable"),
                }
            });
        })
        .detach();
    }

    fn check_replacement(&mut self, target: Destination, confirm: bool, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let (Some(repair), DirectoryEntries::Ready(entries)) =
            (&mut picker.repair, &picker.entries)
        else {
            return;
        };
        if repair.checking.is_some() {
            return;
        }
        let original = repair.original.as_ref().clone();
        let missing: Vec<_> = entries
            .all()
            .iter()
            .filter(|e| e.unavailable)
            .map(|entry| entry.path.clone())
            .collect();
        let work = cx.background_executor().spawn(async move {
            let changes = plan_relocations(&original, &missing, &target);
            Preview {
                destination: target,
                changes,
            }
        });
        repair.message = None;
        // Owning the task in this dialog cancels pending results on navigation,
        // dismissal or a privacy transition. Recheck the paths at confirmation.
        repair.checking = Some(cx.spawn(async move |view, cx| {
            let mut preview = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(repair) = view.quick_open.as_mut().and_then(|p| p.repair.as_mut()) else {
                    return;
                };
                if let Some(task) = repair.checking.take() {
                    task.detach();
                }
                preview
                    .changes
                    .retain(|(_, to)| !view.controller.is_media_favorite(to));
                if confirm {
                    let same = repair
                        .preview
                        .take()
                        .is_some_and(|old| old.changes == preview.changes);
                    if same && view.controller.relocate_media_favorites(&preview.changes) {
                        view.schedule_samples(cx);
                        view.show_quick_media_favorites(cx);
                        return;
                    }
                    repair.message = Some("media.quickOpen.repairChanged");
                } else if preview.changes.is_empty() {
                    repair.message = Some(match preview.destination {
                        Destination::Folder(_) => "media.quickOpen.noMatches",
                        Destination::File(_) => "media.quickOpen.invalidReplacement",
                    });
                } else {
                    repair.preview = Some(preview);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(all(test, windows))]
impl PlayerView {
    pub(in crate::player::player_view) fn probe_show_favorites(&mut self, cx: &mut Context<Self>) {
        self.show_quick_media_favorites(cx);
    }

    pub(in crate::player::player_view) fn probe_match_favorites(
        &mut self,
        folder: &Path,
        cx: &mut Context<Self>,
    ) {
        self.check_replacement(Destination::Folder(folder.to_owned()), false, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::player_view::quick_open::{
        BrowserOptions, Entry, Filter, Listing, QuickOpenMode, Sort,
    };

    #[test]
    fn unavailable_favorites_stay_visible_but_never_enter_playback_selection() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("a.wav");
        let available = temp.path().join("b.mp4");
        fs::write(&available, []).unwrap();
        let entries = Listing::new(
            vec![Entry::favorite(missing.clone()), Entry::favorite(available)],
            Sort::default(),
            Filter::new(QuickOpenMode::Open, BrowserOptions::default()),
        );
        assert_eq!(entries.len(), 2);
        assert!(entries.get(0).unwrap().unavailable);
        assert_eq!(entries.media_indices().collect::<Vec<_>>(), [1]);
        assert_eq!(entries.media_step(None, true, 1), Some(1));
        fs::write(&missing, []).unwrap();
        assert!(!Entry::favorite(missing).unavailable);
    }

    #[test]
    fn explicit_relocation_allows_renaming_and_rechecks_both_ends() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("original.wav");
        let renamed = temp.path().join("已移动.flac");
        let notes = temp.path().join("notes.txt");
        fs::write(&notes, []).unwrap();
        let preview = |target: &Path| {
            plan_relocations(
                &source,
                std::slice::from_ref(&source),
                &Destination::File(target.into()),
            )
        };
        assert!(preview(&notes).is_empty());
        assert!(preview(&renamed).is_empty());
        fs::write(&renamed, []).unwrap();
        assert_eq!(preview(&renamed), [(source.clone(), renamed.clone())]);
        fs::write(&source, []).unwrap();
        assert!(preview(&renamed).is_empty());
    }

    #[test]
    fn directory_match_never_descends_or_guesses_between_names() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let target = root.join("new");
        fs::create_dir_all(target.join("nested")).unwrap();
        for file in [
            "video.mp4",
            "audio.wav",
            "nested/song.wav",
            "clip.mkv",
            "ok.mp4",
        ] {
            fs::write(target.join(file), []).unwrap();
        }
        fs::write(root.join("ok.mp4"), []).unwrap();
        let missing = [
            "video.mp4",
            "duplicate/clip.mkv",
            "another/clip.mkv",
            "ok.mp4",
            "song.wav",
            "audio.wav",
            "video.mp4",
            "gone.wav",
        ]
        .map(|file| root.join(file));
        let preview = plan_relocations(&missing[0], &missing, &Destination::Folder(target.clone()));
        assert_eq!(
            preview,
            [
                (root.join("audio.wav"), target.join("audio.wav")),
                (root.join("video.mp4"), target.join("video.mp4")),
            ]
        );
    }
}
