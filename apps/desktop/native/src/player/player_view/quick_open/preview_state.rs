use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{App, Bounds, Context, MouseButton, MouseMoveEvent, Pixels, Task};
use tokio::sync::watch;

use super::{
    DirectoryEntries, EntryKind, Listing, PlayerView,
    previews::{
        HOVER_FRAME_COUNT, HOVER_INTERVAL, MAX_PENDING, PreviewFrames, PreviewWorker, SeekMode,
        VideoCover, supports_preview,
    },
};

const MAX_COVERS: usize = 64;
const HOVER_DELAY: Duration = Duration::from_millis(95);
const SCRUB_INTERVAL: Duration = Duration::from_millis(32);
const REFINE_DELAY: Duration = Duration::from_millis(90);
const SCRUB_STEPS: u8 = 32;

#[derive(Default)]
pub(super) struct QuickPreviews {
    worker: Option<PreviewWorker>,
    covers: VecDeque<(PathBuf, Option<VideoCover>)>,
    visible: Vec<PathBuf>,
    cover_jobs: HashMap<PathBuf, Task<()>>,
    hover: Option<Hover>,
}

struct Hover {
    path: PathBuf,
    entered: Instant,
    anchor_x: f32,
    scrub: Option<watch::Sender<u8>>,
    frames: PreviewFrames,
    frame: usize,
    loop_len: usize,
    job: Task<()>,
}

fn scrub_step(x: f32, width: f32) -> u8 {
    ((x / width.max(1.) * f32::from(SCRUB_STEPS)) as u8).min(SCRUB_STEPS - 1)
}

// Use the center of each bucket, never the end-of-file timestamp.
fn scrub_fraction(step: u8) -> f32 {
    (f32::from(step) + 0.5) / f32::from(SCRUB_STEPS)
}

impl QuickPreviews {
    fn changed_paths(
        &self,
        entries: &Listing,
        range: Range<usize>,
        directory: Option<&Path>,
    ) -> Option<Vec<PathBuf>> {
        let paths = || {
            entries
                .range(range.start, range.end)
                .filter(|entry| {
                    !entry.unavailable
                        && entry.kind == EntryKind::Video
                        && directory.is_none_or(|dir| entry.path.parent() == Some(dir))
                        && supports_preview(&entry.path)
                })
                .map(|entry| &entry.path)
        };
        (!self.visible.iter().eq(paths())).then(|| paths().cloned().collect())
    }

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
            if let Some((_, Some(cover))) = self.covers.remove(index) {
                release_images(vec![cover.image], cx);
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
                .filter_map(|(_, cover)| cover.map(|cover| cover.image))
                .collect(),
            cx,
        );
    }
}

impl PlayerView {
    pub(super) fn quick_hovering(&self, path: &Path) -> bool {
        self.quick_open
            .as_ref()
            .and_then(|picker| picker.previews.hover.as_ref())
            .is_some_and(|hover| hover.path == path)
    }

    pub(super) fn quick_hover_progress(&self, path: &Path) -> Option<f32> {
        let hover = self.quick_open.as_ref()?.previews.hover.as_ref()?;
        if hover.path != path {
            return None;
        }
        if let Some(scrub) = &hover.scrub {
            return Some(scrub_fraction(*scrub.borrow()));
        }
        (!hover.frames.is_empty() && hover.loop_len > 1)
            .then(|| (hover.frame + 1) as f32 / hover.loop_len as f32)
    }

    pub(super) fn quick_thumbnail(&self, path: &Path) -> Option<VideoCover> {
        let previews = &self.quick_open.as_ref()?.previews;
        let cover = previews
            .covers
            .iter()
            .find(|(cached, _)| cached == path)
            .and_then(|(_, cover)| cover.as_ref());
        if let Some(hover) = &previews.hover
            && hover.path == path
            && let Some(image) = hover.frames.get(hover.frame)
        {
            return Some(VideoCover {
                image: image.clone(),
                info: cover.map(|cover| cover.info).unwrap_or_default(),
            });
        }
        cover.cloned()
    }

    pub(super) fn queue_quick_thumbnails(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        // Resolve the visible range after paint, using the latest search batch and sort.
        let DirectoryEntries::Ready(entries) = picker.visible_entries() else {
            return;
        };
        let directory = (!picker.showing_search_results() && !picker.show_media_favorites)
            .then_some(picker.directory.as_path());
        let Some(paths) = picker.previews.changed_paths(entries, range, directory) else {
            return;
        };
        let previews = &mut picker.previews;
        if let Some(hover) = &previews.hover
            && !paths.contains(&hover.path)
        {
            previews.clear_hover(cx);
        }
        previews.cover_jobs.retain(|path, _| paths.contains(path));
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
            let Some(reply) = worker.cover(path.clone(), cache.clone()) else {
                break;
            };
            let request_path = path.clone();
            let task = cx.spawn(async move |view, cx| {
                let image = reply.await.ok().flatten();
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
        anchor_x: f32,
        cx: &mut Context<Self>,
    ) {
        if entered && (self.reduced_motion || cx.reduce_motion()) {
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
            // Reuse the cover's composition when ready, but never gate
            // interactive feedback on the background directory scan.
            let Ok(Some(info)) = view.update(cx, |view, _| {
                let previews = &view.quick_open.as_ref()?.previews;
                let hover = previews.hover.as_ref()?;
                (hover.path == request_path && hover.scrub.is_none()).then(|| {
                    previews
                        .covers
                        .iter()
                        .find(|(path, _)| *path == request_path)
                        .and_then(|(_, cover)| cover.as_ref())
                        .map(|cover| cover.info)
                        .unwrap_or_default()
                })
            }) else {
                return;
            };
            let Some(mut stream) = worker.hover(request_path.clone(), info) else {
                return;
            };
            loop {
                // Display the first frame immediately. Once the stream ends, loop
                // the sampled frames at their original cadence without decoding again.
                let frame = stream.recv().await;
                let active = view.update(cx, |view, cx| {
                    if let Some(hover) = view
                        .quick_open
                        .as_mut()
                        .and_then(|picker| picker.previews.hover.as_mut())
                        && hover.path == request_path
                        && hover.scrub.is_none()
                    {
                        if view.reduced_motion || cx.reduce_motion() {
                            hover.loop_len = 0;
                            cx.notify();
                            return false;
                        }
                        if let Some(frame) = frame {
                            hover.frame = hover.frames.len();
                            hover.frames.push(frame);
                        } else {
                            hover.loop_len = hover.frames.len();
                            if hover.loop_len < 2 {
                                cx.notify();
                                return false;
                            }
                            hover.frame = (hover.frame + 1) % hover.loop_len;
                        }
                        cx.notify();
                        return true;
                    }
                    false
                });
                if !active.unwrap_or(false) {
                    break;
                }
                timer.timer(HOVER_INTERVAL).await;
            }
        });
        previews.hover = Some(Hover {
            path,
            entered: Instant::now(),
            anchor_x,
            scrub: None,
            frames: Vec::new(),
            frame: 0,
            loop_len: HOVER_FRAME_COUNT,
            job,
        });
        cx.notify();
    }

    pub(super) fn quick_preview_scrub(
        &mut self,
        path: &Path,
        bounds: Bounds<Pixels>,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.reduced_motion || cx.reduce_motion() || !bounds.contains(&event.position) {
            return;
        }
        let Some(picker) = &mut self.quick_open else {
            return;
        };
        let Some(hover) = picker.previews.hover.as_mut().filter(|h| h.path == path) else {
            return;
        };
        let x = f32::from(event.position.x);
        // Entering a card and stopping should still give the normal autoplay.
        if event.pressed_button != Some(MouseButton::Left)
            && hover.entered.elapsed() < HOVER_DELAY / 2
        {
            hover.anchor_x = x;
            return;
        }
        let step = scrub_step(x - f32::from(bounds.origin.x), f32::from(bounds.size.width));
        if let Some(scrub) = &hover.scrub {
            let previous = *scrub.borrow();
            if previous != step && scrub.send(step).is_ok() {
                cx.notify();
            }
            return;
        }
        if (x - hover.anchor_x).abs() < 6. {
            return;
        }
        let Some(worker) = picker.previews.worker.clone() else {
            return;
        };
        let path = path.to_owned();
        let (scrub, mut positions) = watch::channel(step);
        hover.scrub = Some(scrub);
        let timer = cx.background_executor().clone();
        // Replace the autoplay task and keep only the latest requested position.
        // Dropping this task on exit also closes the in-flight decoder's reply.
        hover.job = cx.spawn(async move |view, cx| {
            let mut next = Instant::now();
            'scrub: loop {
                if let Some(delay) = next.checked_duration_since(Instant::now()) {
                    timer.timer(delay).await;
                }
                let step = *positions.borrow_and_update();
                let start = Instant::now();
                next = start + SCRUB_INTERVAL;
                // While moving, return a nearby keyframe. Only pay for a
                // long GOP seek once the pointer rests on the same bucket.
                for mode in [SeekMode::Keyframe, SeekMode::Exact] {
                    if mode == SeekMode::Exact {
                        tokio::select! {
                            _ = timer.timer(REFINE_DELAY.saturating_sub(start.elapsed())) => {},
                            _ = positions.changed() => continue 'scrub,
                        }
                    }
                    let Some(reply) =
                        worker.scrub(path.clone(), f64::from(scrub_fraction(step)), mode)
                    else {
                        break;
                    };
                    let frames = if mode == SeekMode::Exact {
                        tokio::select! {
                            result = reply => result,
                            _ = positions.changed() => continue 'scrub,
                        }
                    } else {
                        reply.await
                    };
                    let Ok(Some(cover)) = frames else { continue };
                    let active = view.update(cx, |view, cx| {
                        let Some(hover) = view
                            .quick_open
                            .as_mut()
                            .and_then(|picker| picker.previews.hover.as_mut())
                            .filter(|hover| hover.path == path)
                        else {
                            return false;
                        };
                        if view.reduced_motion || cx.reduce_motion() || hover.scrub.is_none() {
                            return false;
                        }
                        if mode == SeekMode::Keyframe || *positions.borrow() == step {
                            release_images(
                                std::mem::replace(&mut hover.frames, vec![cover.image]),
                                cx,
                            );
                            hover.frame = 0;
                            cx.notify();
                        }
                        true
                    });
                    if !active.unwrap_or(false) {
                        break 'scrub;
                    }
                }
                if positions.changed().await.is_err() {
                    break;
                }
            }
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

#[cfg(test)]
mod tests {
    use super::super::{BrowserOptions, Entry, Filter, QuickOpenMode, Sort};
    use super::*;

    #[test]
    fn horizontal_scrub_coalesces_nearby_pixels_and_avoids_eof() {
        assert_eq!(scrub_step(-2., 320.), 0);
        assert_eq!(scrub_step(160., 320.), scrub_step(169., 320.));
        assert_ne!(scrub_step(160., 320.), scrub_step(170., 320.));
        assert_eq!(scrub_step(321., 320.), SCRUB_STEPS - 1);
        assert!(scrub_fraction(0) > 0.);
        assert!(scrub_fraction(SCRUB_STEPS - 1) < 1.);
    }

    #[test]
    fn viewport_tracks_visible_paths_across_search_batches_and_navigation() {
        let root = std::env::temp_dir();
        let first = root.join("a/movie.mp4");
        let second = root.join("b/movie.mp4");
        let filter = Filter::new(QuickOpenMode::Open, BrowserOptions::default());
        let mut listing = Listing::new(Vec::new(), Sort::default(), filter);
        listing.append_hits(vec![
            Entry::new(root.join("song.wav"), EntryKind::Audio, None),
            Entry::new(first.clone(), EntryKind::Video, None),
        ]);
        let previews = QuickPreviews {
            visible: QuickPreviews::default()
                .changed_paths(&listing, 0..2, None)
                .unwrap(),
            ..Default::default()
        };
        assert_eq!(previews.visible, [first]);
        listing.append_hits(vec![Entry::new(second.clone(), EntryKind::Video, None)]);
        assert!(previews.changed_paths(&listing, 0..2, None).is_none());
        assert_eq!(
            previews.changed_paths(&listing, 2..5, None).unwrap(),
            [second]
        );
        assert!(
            previews
                .changed_paths(&listing, 0..2, Some(&root))
                .unwrap()
                .is_empty()
        );
    }
}
