//! Directory enumeration and natural sorting can take seconds on network drives.
//! Only commit a complete request to the queue while it still owns the selection.
use super::{Context, PlayerView, Task};
use gpui::{Div, HitboxBehavior, Window, canvas, div, prelude::*, px};
use std::{collections::VecDeque, rc::Rc};
use tokio::sync::oneshot::{self, error::TryRecvError};

type Files = Result<Vec<String>, String>;
pub(in crate::player) struct FileRequest(oneshot::Receiver<Files>);

impl FileRequest {
    pub(super) fn collected(files: Vec<String>) -> Self {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(files));
        Self(rx)
    }
    pub(in crate::player) fn from_selection(paths: Vec<String>) -> Self {
        Self::enumerate(paths, true)
    }
    pub(in crate::player) fn start(paths: Vec<String>) -> Self {
        Self::enumerate(paths, false)
    }
    fn enumerate(paths: Vec<String>, ordered: bool) -> Self {
        let (tx, rx) = oneshot::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("open-media".into())
            .spawn(move || {
                let mut files =
                    crate::media_paths::collect_media_files_cancellable(&paths, || tx.is_closed());
                if ordered
                    && paths.len() > 1
                    && let Ok(media) = &mut files
                {
                    let ranks: std::collections::HashMap<_, _> = paths
                        .iter()
                        .enumerate()
                        // Keep the first position when a drop repeats a file.
                        .rev()
                        .map(|(i, s)| (s.as_str(), i))
                        .collect();
                    media.sort_by_key(|s| ranks.get(s.as_str()).copied().unwrap_or(usize::MAX));
                }
                let _ = tx.send(files);
            })
        {
            eprintln!("Starting file enumeration: {error}");
        }
        Self(rx)
    }
}

pub(super) struct PendingFiles {
    generation: u64,
    owner: Rc<()>,
    append: VecDeque<(FileRequest, Destination)>,
    _wait: Task<()>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Destination {
    Replace,
    Append,
    // A drop on the list only edits the queue, even if playback is stopped.
    Playlist,
}

impl PlayerView {
    // GPUI hit-tests the release position against the last painted frame. A
    // covered or unmounted playlist cannot intercept an ordinary media drop.
    pub(super) fn playlist_drop_target(&self, window: &Window) -> bool {
        self.ui.playlist
            && self
                .playlist_ui
                .drop_target
                .get()
                .is_some_and(|id| id.is_hovered(window))
    }

    pub(in crate::player) fn playlist_drop_overlay(&self, window: &Window) -> Div {
        let target = Rc::clone(&self.playlist_ui.drop_target);
        let overlay = div().absolute().inset_0().child(
            canvas(
                move |bounds, window, _| {
                    target.set(Some(
                        window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
                    ));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        #[cfg(all(test, windows))]
        let overlay = overlay.child(super::cadence_probe::package_drop::marker("playlist"));
        if self
            .external_drag
            .as_ref()
            .is_none_or(|drag| drag.package_count > 0 || !drag.has_media)
            || !self.playlist_drop_target(window)
        {
            return overlay;
        }
        let p = self.palette;
        let overlay = overlay
            .rounded(px(13.))
            .border_2()
            .border_color(p.accent)
            .bg(p.accent_soft)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(p.radius))
                    .px_3()
                    .py_2()
                    .bg(p.tooltip)
                    .text_color(p.text)
                    .child(super::icon("folderAdd", p.accent, 18.))
                    .child(self.ui.label("playlist.dropToAppend")),
            );
        #[cfg(all(test, windows))]
        let overlay = overlay.child(super::cadence_probe::package_drop::marker("append-hint"));
        overlay
    }

    pub(super) fn cancel_stale_files(&mut self, privacy_changed: bool) {
        if let Some(request) = &self.pending_files
            && (request.generation != self.controller.media_generation() || privacy_changed)
        {
            self.pending_files = None;
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            if !self.controller.awaiting_playback_core() {
                self.video_preparation = None;
            }
        }
    }

    #[cfg(windows)]
    pub(in crate::player) fn append_explorer_selection(
        &mut self,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.open_files_to(FileRequest::collected(paths), Destination::Playlist, cx);
    }

    pub(in crate::player) fn open_files(
        &mut self,
        files: FileRequest,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        let target = if append {
            Destination::Append
        } else {
            Destination::Replace
        };
        self.open_files_to(files, target, cx);
    }

    pub(super) fn open_files_to(
        &mut self,
        mut files: FileRequest,
        target: Destination,
        cx: &mut Context<Self>,
    ) {
        if target != Destination::Replace
            && let Some(request) = &mut self.pending_files
        {
            request.append.push_back((files, target));
            return;
        }
        self.pending_files = None;
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if target != Destination::Playlist
            && self.ui.media.is_none()
            && self.renderer.is_none()
            && self.video_preparation.is_none()
            && self.preparing_video.is_none()
        {
            // Overlap local worker setup with enumeration, as on a file launch.
            // No paths are sent until the current request wins and is validated.
            self.video_preparation = Some(super::super::video::PreparedVideo::start(
                self.video_adapter,
                true,
                #[cfg(windows)]
                self.controller.preferred_renderer(),
            ));
        }
        let closed = || Err("Media file enumeration interrupted".to_owned());
        match files.0.try_recv() {
            Ok(paths) => self.finish_files(paths, target, cx),
            Err(TryRecvError::Closed) => self.finish_files(closed(), target, cx),
            Err(TryRecvError::Empty) => {
                let generation = self.controller.media_generation();
                // Two pending opens may share a generation until one commits.
                let owner = Rc::new(());
                let marker = Rc::clone(&owner);
                let wait = cx.spawn(async move |view, cx| {
                    let result = files.0.await.unwrap_or_else(|_| closed());
                    let _ = view.update(cx, |view, cx| {
                        let Some(request) = view
                            .pending_files
                            .take_if(|r| Rc::ptr_eq(&r.owner, &marker))
                        else {
                            return;
                        };
                        if generation == view.controller.media_generation() {
                            view.finish_files(result, target, cx);
                            for (next, destination) in request.append {
                                view.open_files_to(next, destination, cx);
                            }
                        }
                    });
                });
                self.pending_files = Some(PendingFiles {
                    generation,
                    owner,
                    append: VecDeque::new(),
                    _wait: wait,
                });
            }
        }
    }

    fn finish_files(&mut self, paths: Files, target: Destination, cx: &mut Context<Self>) {
        if let Err(error) = paths
            .map_err(anyhow::Error::msg)
            .and_then(|paths| match target {
                Destination::Playlist => {
                    self.controller.enqueue_ordered(paths);
                    Ok(())
                }
                _ => self
                    .controller
                    .open_ordered(paths, target == Destination::Append),
            })
        {
            self.controller.report_error(error);
        }
        // A single-file open normally hides the queue. Respect a user's
        // explicit pin even when the video itself is the drop target.
        if self.playlist_ui.pinned && !self.controller.snapshot().playlist {
            self.controller
                .dispatch("togglePlaylist", serde_json::Value::Null);
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if !self.controller.awaiting_playback_core() {
            self.video_preparation = None;
        }
        self.after_command(cx);
    }
}

#[cfg(test)]
#[test]
fn selected_files_keep_first_drop_order() {
    let folder = tempfile::tempdir().unwrap();
    let [last, first, ignored] = ["z.mp4", "a.mkv", "notes.txt"].map(|name| {
        let path = folder.path().join(name);
        std::fs::write(&path, []).unwrap();
        path.to_string_lossy().into_owned()
    });
    let paths = vec![last.clone(), ignored, first.clone(), last.clone()];
    let selected = FileRequest::from_selection(paths.clone())
        .0
        .blocking_recv()
        .unwrap()
        .unwrap();
    assert_eq!(selected, [last.clone(), first.clone()]);
    let opened = FileRequest::start(paths)
        .0
        .blocking_recv()
        .unwrap()
        .unwrap();
    assert_eq!(opened, [first, last]);
}
