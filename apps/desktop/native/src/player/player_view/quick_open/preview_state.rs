use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui::{App, Context, RenderImage, Task};

use super::{
    DirectoryEntries, PlayerView,
    previews::{HOVER_INTERVAL, MAX_PENDING, PreviewFrames, PreviewWorker},
};

const MAX_COVERS: usize = 64;
const HOVER_DELAY: Duration = Duration::from_millis(360);

#[derive(Default)]
pub(super) struct QuickPreviews {
    worker: Option<PreviewWorker>,
    covers: VecDeque<(PathBuf, Option<Arc<RenderImage>>)>,
    visible: Vec<PathBuf>,
    cover_jobs: HashMap<PathBuf, Task<()>>,
    hover: Option<Hover>,
}

struct Hover {
    path: PathBuf,
    frames: PreviewFrames,
    frame: usize,
    _job: Task<()>,
}

impl QuickPreviews {
    pub(super) fn clear_visible(&mut self, cx: &mut App) {
        self.visible.clear();
        self.cover_jobs.clear();
        self.clear_hover(cx);
    }

    fn trim(&mut self, cx: &mut App) {
        while self.covers.len() > MAX_COVERS {
            let Some(index) = self
                .covers
                .iter()
                .position(|(path, _)| !self.visible.contains(path))
            else {
                break;
            };
            if let Some((_, Some(image))) = self.covers.remove(index) {
                release_images(vec![image], cx);
            }
        }
    }

    fn clear_hover(&mut self, cx: &mut App) {
        if let Some(hover) = self.hover.take() {
            release_images(hover.frames, cx);
        }
    }

    pub(super) fn release(&mut self, cx: &mut App) {
        if let Some(worker) = self.worker.take() {
            worker.close();
        }
        self.clear_visible(cx);
        release_images(
            self.covers
                .drain(..)
                .filter_map(|(_, image)| image)
                .collect(),
            cx,
        );
    }
}

impl PlayerView {
    pub(super) fn quick_thumbnail(&self, path: &Path) -> Option<Arc<RenderImage>> {
        let previews = &self.quick_open.as_ref()?.previews;
        if let Some(hover) = &previews.hover
            && hover.path == path
            && let Some(image) = hover.frames.get(hover.frame)
        {
            return Some(image.clone());
        }
        previews
            .covers
            .iter()
            .find_map(|(cached, image)| (cached == path).then(|| image.clone()).flatten())
    }

    pub(super) fn queue_quick_thumbnails(
        &mut self,
        mut paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        if picker.showing_search_results() {
            if let DirectoryEntries::Ready(entries) = picker.visible_entries() {
                paths.retain(|path| {
                    entries
                        .range(0, entries.len())
                        .any(|entry| &entry.path == path)
                });
            } else {
                paths.clear();
            }
        } else if !picker.show_media_favorites {
            paths.retain(|path| path.parent() == Some(picker.directory.as_path()));
        }
        let previews = &mut picker.previews;
        if let Some(hover) = &previews.hover
            && !paths.contains(&hover.path)
        {
            previews.clear_hover(cx);
        }
        previews.cover_jobs.retain(|path, _| paths.contains(path));
        if previews.visible == paths {
            return;
        }
        previews.visible = paths;
        previews.trim(cx);
        self.request_covers(cx);
    }

    fn request_covers(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let previews = &mut picker.previews;
        let cache = self.controller.browser_cache_directory();
        for path in &previews.visible {
            if previews.cover_jobs.len() >= MAX_PENDING {
                break;
            }
            if previews.cover_jobs.contains_key(path)
                || previews.covers.iter().any(|(cached, _)| cached == path)
            {
                continue;
            }
            let worker = previews
                .worker
                .get_or_insert_with(|| PreviewWorker::new(self.private_covers.clone()));
            let Some(reply) = worker.request(path.clone(), false, cache.clone()) else {
                break;
            };
            let request_path = path.clone();
            let task = cx.spawn(async move |view, cx| {
                let image = reply
                    .await
                    .ok()
                    .and_then(|frames| frames.into_iter().next());
                let _ = view.update(cx, |view, cx| {
                    let Some(picker) = &mut view.quick_open else {
                        return;
                    };
                    let previews = &mut picker.previews;
                    let Some(task) = previews.cover_jobs.remove(&request_path) else {
                        return;
                    };
                    task.detach();
                    let loaded = image.is_some();
                    previews.covers.push_back((request_path, image));
                    previews.trim(cx);
                    if loaded {
                        cx.notify();
                    }
                    if previews.visible.len() > MAX_PENDING {
                        view.request_covers(cx);
                    }
                });
            });
            previews.cover_jobs.insert(path.clone(), task);
        }
    }

    pub(super) fn quick_preview_hover(
        &mut self,
        path: &Path,
        entered: bool,
        cx: &mut Context<Self>,
    ) {
        if self.reduced_motion || cx.reduce_motion() {
            return;
        }
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let previews = &mut picker.previews;
        if !entered {
            if previews
                .hover
                .as_ref()
                .is_some_and(|hover| hover.path == path)
            {
                previews.clear_hover(cx);
                cx.notify();
            }
            return;
        }
        if previews
            .hover
            .as_ref()
            .is_some_and(|hover| hover.path == path)
        {
            return;
        }
        previews.clear_hover(cx);
        let worker = previews
            .worker
            .get_or_insert_with(|| PreviewWorker::new(self.private_covers.clone()))
            .clone();
        let path = path.to_path_buf();
        let request_path = path.clone();
        let timer = cx.background_executor().clone();
        let job = cx.spawn(async move |view, cx| {
            timer.timer(HOVER_DELAY).await;
            let Some(reply) = worker.request(request_path.clone(), true, None) else {
                return;
            };
            let Ok(frames) = reply.await else {
                return;
            };
            if frames.len() < 2 {
                return;
            }
            let count = frames.len();
            let attached = view.update(cx, |view, cx| {
                if let Some(hover) = view
                    .quick_open
                    .as_mut()
                    .and_then(|picker| picker.previews.hover.as_mut())
                    && hover.path == request_path
                {
                    hover.frames = frames;
                    cx.notify();
                    return true;
                }
                false
            });
            if !attached.unwrap_or(false) {
                return;
            }
            let mut frame = 0;
            loop {
                timer.timer(HOVER_INTERVAL).await;
                frame = (frame + 1) % count;
                let active = view.update(cx, |view, cx| {
                    if let Some(hover) = view
                        .quick_open
                        .as_mut()
                        .and_then(|picker| picker.previews.hover.as_mut())
                        && hover.path == request_path
                    {
                        hover.frame = frame;
                        cx.notify();
                        return true;
                    }
                    false
                });
                if !active.unwrap_or(false) {
                    break;
                }
            }
        });
        previews.hover = Some(Hover {
            path,
            frames: Vec::new(),
            frame: 0,
            _job: job,
        });
        cx.notify();
    }
}

fn release_images(images: PreviewFrames, cx: &mut App) {
    if !images.is_empty() {
        cx.defer(move |cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}
