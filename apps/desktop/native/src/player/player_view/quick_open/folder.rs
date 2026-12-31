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
                state.count.store(entries.len(), Ordering::Relaxed);
            }
        }
    }
    sort_entries(&mut entries, sort);
    Ok(entries
        .into_iter()
        .filter_map(|e| e.path.into_os_string().into_string().ok())
        .collect())
}

impl PlayerView {
    pub(super) fn start_folder_scan(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.folder_scan.is_some() {
            return;
        }
        let root = picker.directory.clone();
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
            .spawn(async move { collect(root, recursive, hidden, sort, &worker) });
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
                        v.open_files(super::super::FileRequest::collected(files), true, cx);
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
    let scan = |deep, dot| collect(root.into(), deep, dot, Sort::default(), &state).unwrap();
    assert_eq!(scan(false, false).len(), 1);
    let all = scan(true, false);
    assert_eq!(all.len(), 3);
    assert!(all[1].ends_with("02.mp4"));
    assert_eq!(scan(true, true).len(), 4);
    state.cancelled.store(true, Ordering::Release);
    assert!(scan(true, true).is_empty());
}
