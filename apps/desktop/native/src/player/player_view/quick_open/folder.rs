//! An explicit folder import never follows child links or publishes partial results.
use super::{Entry, PlayerView, Sort, file_kind, is_dot_named, listing::sort_entries};
use crate::{media_paths::is_supported_media_path, player::browser_options::SortBy};
use gpui::Context;
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
struct State {
    cancelled: AtomicBool,
    count: AtomicUsize,
}

pub(super) struct Scan(Arc<State>);
impl Scan {
    pub(super) fn count(&self) -> usize {
        self.0.count.load(Ordering::Relaxed)
    }
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Release)
    }
}

fn collect(
    root: PathBuf,
    recursive: bool,
    hidden: bool,
    sort: Sort,
    state: &State,
) -> io::Result<Vec<String>> {
    let mut dirs = vec![root.clone()];
    let mut entries = vec![];
    while let Some(dir) = dirs.pop() {
        if state.cancelled.load(Ordering::Acquire) {
            return Ok(vec![]);
        }
        let children = match fs::read_dir(&dir) {
            Ok(children) => children,
            Err(e) if dir == root => return Err(e),
            Err(_) => continue,
        };
        for item in children.flatten() {
            if state.cancelled.load(Ordering::Acquire) {
                return Ok(vec![]);
            }
            let Ok(kind) = item.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                if !item
                    .metadata()
                    .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
                {
                    continue;
                }
            }
            if kind.is_dir() {
                if recursive && (hidden || !is_dot_named(&item.file_name())) {
                    dirs.push(item.path())
                }
            } else if kind.is_file() && is_supported_media_path(&item.path()) {
                let metadata = matches!(sort.by, SortBy::Modified | SortBy::Size)
                    .then(|| item.metadata().ok())
                    .flatten();
                entries.push(Entry::new(item.path(), file_kind(&item.path()), metadata));
                state.count.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    sort_entries(&mut entries, sort);
    Ok(entries
        .into_iter()
        .filter_map(|e| e.path.into_os_string().into_string().ok())
        .collect())
}

fn expand(
    items: Vec<(PathBuf, bool)>,
    recursive: bool,
    hidden: bool,
    sort: Sort,
    state: &State,
) -> io::Result<Vec<String>> {
    let mut files = Vec::new();

    for (path, dir) in items {
        if state.cancelled.load(Ordering::Acquire) {
            return Ok(vec![]);
        }
        if dir {
            let meta = path.symlink_metadata()?;
            if !meta.is_dir() {
                continue;
            }
            #[cfg(windows)]
            if std::os::windows::fs::MetadataExt::file_attributes(&meta)
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                continue;
            }
            files.extend(collect(path, recursive, hidden, sort, state)?);
        } else if is_supported_media_path(&path) && path.is_file() {
            files.push(path.to_string_lossy().into_owned());
        }
    }
    // A Windows selection can mix "/" from a file picker with "\\" from read_dir.
    let mut seen = std::collections::HashSet::new();
    files.retain(|path| seen.insert(PathBuf::from(path.as_str())));
    Ok(files)
}

impl PlayerView {
    pub(super) fn start_folder_scan(
        &mut self,
        items: Vec<(PathBuf, bool)>,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.folder_scan.is_some() {
            return;
        }

        let (recursive, hidden, sort) = (
            picker.include_subfolders,
            picker.filter.show_dot_folders,
            picker.sort,
        );
        let state = Arc::new(State::default());
        picker.folder_scan = Some(Scan(state.clone()));
        let monitor = state.clone();
        let timer = cx.background_executor().clone();
        let revoked = self.control.approval_epoch();
        cx.spawn(async move |view, cx| {
            while !monitor.cancelled.load(Ordering::Acquire) {
                timer.timer(Duration::from_millis(100)).await;
                if monitor.cancelled.load(Ordering::Acquire)
                    || view.update(cx, |_, cx| cx.notify()).is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let worker = state.clone();
        let result = cx
            .background_executor()
            .spawn(async move { expand(items, recursive, hidden, sort, &worker) });
        cx.spawn(async move |view, cx| {
            let result = result.await;
            let _ = view.update(cx, |v, cx| {
                let Some(picker) = &mut v.quick_open else {
                    return;
                };
                if !picker
                    .folder_scan
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.0, &state))
                {
                    return;
                }
                picker.folder_scan = None;
                cx.notify();
                if revoked.load(Ordering::Acquire) {
                    return;
                }
                match result {
                    Ok(files) if !files.is_empty() => {
                        v.close_quick_open(cx);
                        v.open_files(super::super::FileRequest::collected(files), append, cx);
                    }
                    Ok(_) => {
                        v.controller
                            .report_error(anyhow::anyhow!("{}", v.ui.label("queueSort.empty")));
                        v.after_command(cx)
                    }
                    Err(e) => {
                        v.controller.report_error(e.into());
                        v.after_command(cx)
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
#[test]
fn opt_in_recursive_import_respects_visibility_order_and_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["series", ".hidden"] {
        fs::create_dir(root.join(name)).unwrap()
    }
    for name in [
        "01.mp4",
        "series/03.mp4",
        "series/02.mp4",
        "series/04.txt",
        ".hidden/05.mp4",
    ] {
        fs::write(root.join(name), []).unwrap();
    }
    let state = State::default();
    let mixed = expand(
        vec![
            (root.join("series"), true),
            (root.join("series/03.mp4"), false),
            (root.join("01.mp4"), false),
        ],
        false,
        false,
        Sort::default(),
        &state,
    )
    .unwrap();
    assert_eq!(mixed.len(), 3);
    assert!(mixed[0].ends_with("02.mp4") && mixed[2].ends_with("01.mp4"));
    let scan = |deep, dot| collect(root.into(), deep, dot, Sort::default(), &state).unwrap();
    assert_eq!(scan(false, false).len(), 1);
    let all = scan(true, false);
    assert_eq!(all.len(), 3);
    assert!(all[1].ends_with("02.mp4"));
    assert_eq!(scan(true, true).len(), 4);
    state.cancelled.store(true, Ordering::Release);
    assert!(scan(true, true).is_empty());
}
