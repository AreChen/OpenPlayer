//! Directory enumeration and natural sorting can take seconds on network drives.
//! Only commit a complete request to the queue while it still owns the selection.
use super::{Context, PlayerView, Task};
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
    pub(super) fn from_selection(paths: Vec<String>) -> Self {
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
    append: VecDeque<FileRequest>,
    _wait: Task<()>,
}

impl PlayerView {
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

    pub(in crate::player) fn open_files(
        &mut self,
        mut files: FileRequest,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        if append && let Some(request) = &mut self.pending_files {
            request.append.push_back(files);
            return;
        }
        self.pending_files = None;
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if self.ui.media.is_none()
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
            Ok(paths) => self.finish_files(paths, append, cx),
            Err(TryRecvError::Closed) => self.finish_files(closed(), append, cx),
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
                            view.finish_files(result, append, cx);
                            for next in request.append {
                                view.open_files(next, true, cx);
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

    fn finish_files(&mut self, paths: Files, append: bool, cx: &mut Context<Self>) {
        if let Err(error) = paths
            .map_err(anyhow::Error::msg)
            .and_then(|paths| self.controller.open_ordered(paths, append))
        {
            self.controller.report_error(error);
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if !self.controller.awaiting_playback_core() {
            self.video_preparation = None;
        }
        self.after_command(cx);
    }
}
