//! The expanded export editor owns its input selection and playhead. Neither
//! file names nor signed URLs are passed to the guest.
use super::super::exports::{Job, Media};
use super::library::selection::{self, Catalog, Hit, PAGE};
use super::*;
use crate::player::{
    capture::export,
    media_info,
    player_view::quick_open::address::input_field,
    theme::Palette,
    widgets::{item_id, slider, text_button},
};
use gpui::{Div, ObjectFit, PathPromptOptions, RenderImage, div, img, px};
use openplayer_plugin_sdk::VideoExport;
use std::path::PathBuf;

use openplayer_core::PlaybackCommand;

// Bind the pause to the expanded editor, including every path that closes
// the guest. Resume through the controller so its playback clock wakes too.
struct Pause(u64);

impl Pause {
    fn playback(generation: u64, cx: &mut Context<PlayerView>) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|cx| {
            cx.on_release(move |pause: &mut Pause, cx| {
                let _ = owner.update(cx, |v, cx| {
                    if v.controller.media_generation() == pause.0
                        && v.ui.loaded
                        && !v.controller.playback_ended()
                    {
                        v.playback(PlaybackCommand::SetPaused(false), cx);
                    }
                });
            })
            .detach();
            Self(generation)
        })
    }
}

struct Clip {
    current: Option<u64>,
    name: String,
    media: Media,
    tracks: Vec<media_info::MediaTrackInfo>,
    duration: u64,
    cursor: u64,
    start: u64,
    end: u64,
}

impl Clip {
    fn new(
        name: String,
        media: Media,
        duration: u64,
        tracks: Vec<media_info::MediaTrackInfo>,
    ) -> Result<Self> {
        ensure!(duration >= 100, "Select a seekable video");
        Ok(Self {
            current: None,
            name,
            media,
            tracks,
            duration,
            cursor: 0,
            start: 0,
            end: duration,
        })
    }
    // When the playhead crosses the other mark, keep the newly chosen
    // boundary. Move the opposite one to a valid ten-second suggestion.
    fn mark(&mut self, start: bool) {
        if start {
            self.start = self.cursor.min(self.duration - 100);
            if self.end.saturating_sub(self.start) < 100 {
                self.end = self.start.saturating_add(10_000).min(self.duration);
            }
        } else {
            self.end = self.cursor.clamp(100, self.duration);
            if self.end.saturating_sub(self.start) < 100 {
                self.start = self.end.saturating_sub(10_000);
            }
        }
    }

    fn file(path: PathBuf) -> Result<Self> {
        let info = media_info::probe_local(&path)?;
        ensure!(info.video.is_some(), "No video track");
        let name = path
            .file_name()
            .context("Missing filename")?
            .to_string_lossy()
            .into_owned();
        Self::new(
            name,
            Media::File(path),
            (info.duration_seconds.unwrap_or_default() * 1000.) as u64,
            info.tracks,
        )
    }

    fn url(url: String) -> Result<Self> {
        let name = openplayer_plugin_runtime::network::http_url(&url)?
            .host_str()
            .unwrap_or("HTTP")
            .to_owned();
        let relay = library::Relay::start(openplayer_sources::Stream {
            url: url.clone(),
            headers: vec![],
        })?;
        let info = media_info::probe_relay(relay.url())?;
        ensure!(info.video.is_some(), "No video track");
        Self::new(
            name,
            Media::Http(url),
            (info.duration_seconds.unwrap_or_default() * 1000.) as u64,
            info.tracks,
        )
    }
}

// Keep selections while docked. Preview images, workers and the playback
// pause belong to the expanded editor and are released on every dock.
pub(super) struct Draft {
    generation: u64,
    clips: Vec<Clip>,
    active: usize,
}

pub(super) struct Editor {
    _pause: Option<Entity<Pause>>,
    clips: Vec<Clip>,
    active: usize,
    address: Entity<AddressInput>,
    picker: Option<Picker>,
    frame: Option<Arc<RenderImage>>,
    comparison: Option<Arc<RenderImage>>,
    comparing: bool,
    split: f64,
    preview: Arc<export::Control>,
    reading: bool,
    loading: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.preview.cancelled.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
    }
}

pub(super) fn timestamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn parse_time(text: &str) -> Option<u64> {
    let mut parts = text.trim().rsplit(':');
    let seconds = parts.next()?.parse::<f64>().ok()?;
    let minutes = parts.next().map(str::parse::<u64>).transpose().ok()?;
    let hours = parts.next().map(str::parse::<u64>).transpose().ok()?;
    if parts.next().is_some()
        || !(0.0..1e9).contains(&seconds)
        || (minutes.is_some() && seconds >= 60.)
        || (hours.is_some() && minutes? >= 60)
    {
        return None;
    }
    hours
        .unwrap_or_default()
        .checked_mul(3600000)?
        .checked_add(minutes.unwrap_or_default().checked_mul(60000)?)?
        .checked_add((seconds * 1000.).round() as u64)
}

fn fit_preview(width: f32, height: f32, image: [f32; 2]) -> (f32, f32) {
    let scale = (width.max(1.) / image[0]).min(height.max(1.) / image[1]);
    (image[0] * scale, image[1] * scale)
}

fn frame(
    media: Media,
    ms: u64,
    duration: u64,
    options: Option<VideoExport>,
    control: &export::Control,
) -> Result<Arc<RenderImage>> {
    let relay;
    let input = match &media {
        Media::File(path) => export::Input::Local(path),
        Media::Library(r) => export::Input::Relay(r.url()),
        Media::Http(url) => {
            relay = library::Relay::start(openplayer_sources::Stream {
                url: url.clone(),
                headers: vec![],
            })?;
            export::Input::Relay(relay.url())
        }
    };
    Ok(Arc::new(RenderImage::new([image::Frame::new(
        match options {
            Some(spec) => export::comparison(input, ms, duration, spec, control)?,
            None => export::preview(input, ms, &control.cancelled)?,
        },
    )])))
}

struct Picker {
    input: Entity<AddressInput>,
    offset: usize,
    hits: Vec<Hit>,
    loading: bool,
    id: Arc<()>,
}
enum Import {
    Library(Hit),
    Files(Vec<PathBuf>),
    Url(String),
}

fn load(input: Import, stop: &AtomicBool, limit: usize) -> Result<Vec<Clip>> {
    ensure!(limit > 0, "Export list full");
    let mut paths = match input {
        Import::Url(url) => return Ok(vec![Clip::url(url)?]),
        Import::Library(hit) => {
            let media = hit.resolve()?;
            let info = match &media {
                Media::File(path) => media_info::probe_local(path)?,
                Media::Library(relay) => media_info::probe_relay(relay.url())?,
                Media::Http(_) => anyhow::bail!("Expected a library item"),
            };
            ensure!(info.video.is_some(), "No video track");
            return Ok(vec![Clip::new(
                hit.label,
                media,
                (info.duration_seconds.unwrap_or_default() * 1000.) as u64,
                info.tracks,
            )?]);
        }
        Import::Files(paths) => paths,
    };
    let mut clips = Vec::new();
    paths.reverse();
    let mut inspected = 0;
    while let Some(path) = paths.pop() {
        ensure!(!stop.load(Ordering::Acquire), "Cancelled");
        inspected += 1;
        ensure!(inspected <= 10000, "Choose a smaller folder");
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            let mut children = path
                .read_dir()?
                .take(10001)
                .flatten()
                .map(|e| e.path())
                .collect::<Vec<_>>();
            ensure!(
                paths.len() + children.len() <= 10000,
                "Choose a smaller folder"
            );
            children.sort_unstable();
            paths.extend(children.into_iter().rev());
        } else if crate::media_paths::is_supported_media_path(&path)
            && let Ok(clip) = Clip::file(path)
        {
            ensure!(clips.len() < limit, "Too many videos for one batch");
            clips.push(clip);
        }
    }
    ensure!(!clips.is_empty(), "No playable videos");
    Ok(clips)
}

impl PlayerView {
    pub(super) fn show_export_queue(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.plugins.view.as_mut() {
            view.notice = None;
            view.export_page = ExportPage::Queue;
            cx.notify();
        }
    }

    fn editor(&mut self) -> Option<&mut Editor> {
        self.plugins.view.as_mut()?.editor.as_mut()
    }
    pub(super) fn sync_export_editor(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.plugins.view else {
            return;
        };
        if view.export_options.is_none() {
            return;
        }
        let generation = self.controller.media_generation();
        if !view.expanded {
            if let Some(mut editor) = view.editor.take() {
                let mut sync = false;
                if let Some(clip) = editor.clips.iter().find(|c| c.current == Some(generation)) {
                    for (key, ms) in [("start", clip.start), ("end", clip.end)] {
                        if let Some(input) = view.inputs.get_mut(key) {
                            *input = AddressInput::inline(timestamp(ms), cx);
                            sync = true;
                        }
                    }
                }
                for image in [editor.frame.take(), editor.comparison.take()]
                    .into_iter()
                    .flatten()
                {
                    cx.defer(move |cx| cx.drop_image(image, None));
                }
                if editor
                    .clips
                    .iter()
                    .all(|clip| clip.current.is_none_or(|g| g == generation))
                {
                    view.export_draft = Some(Draft {
                        generation,
                        clips: std::mem::take(&mut editor.clips),
                        active: editor.active,
                    });
                }
                if sync {
                    self.guest_event(ViewEvent::Open, cx);
                }
            }
            return;
        }
        if view.editor.is_some() {
            return;
        }
        let mut editor = Editor {
            _pause: None,
            clips: vec![],
            active: 0,
            address: AddressInput::inline(String::new(), cx),
            picker: None,
            frame: None,
            comparison: None,
            split: 50.,
            comparing: false,
            preview: Arc::default(),
            reading: false,
            loading: false,
            stop: Arc::default(),
        };
        let duration = (self.ui.duration * 1000.) as u64;
        let draft = view
            .export_draft
            .take()
            .filter(|d| d.generation == generation);
        if let Some(draft) = draft {
            editor.clips = draft.clips;
            editor.active = draft.active;
        } else if let Some((mpv, source)) = self.controller.plugin_media()
            && let Ok(job) = Job::current(
                &self.controller,
                self.plugins.catalog_playback.as_ref(),
                source,
                duration,
                VideoExport::default(),
                Arc::default(),
            )
            && let Ok(mut clip) = Clip::new(
                self.ui.label("plugins.exportCurrent").to_string(),
                job.media,
                duration,
                media_info::snapshot(&mpv).tracks,
            )
        {
            clip.cursor = ((self.ui.position * 1000.) as u64).min(duration);
            clip.current = Some(generation);
            editor.clips.push(clip);
        }
        // The standard quick panel exposes start/end as editable timestamps.
        if let Some(current) = editor
            .clips
            .iter_mut()
            .find(|c| c.current == Some(generation))
            && let (Some(a), Some(b)) = (view.inputs.get("start"), view.inputs.get("end"))
        {
            let read =
                |field: &Entity<AddressInput>| field.read(cx).unmarked_text().and_then(parse_time);
            match (read(a), read(b)) {
                (Some(start), Some(end))
                    if end <= current.duration && end.saturating_sub(start) >= 100 =>
                {
                    current.start = start;
                    current.end = end;
                }
                _ => {
                    view.expanded = false;
                    view.notice = Some(self.ui.label("plugins.exportInvalidRange").to_string());
                    view.export_draft = Some(Draft {
                        generation,
                        clips: std::mem::take(&mut editor.clips),
                        active: editor.active,
                    });
                    return;
                }
            }
        }
        if self.ui.playing
            && !self.controller.recording()
            && self
                .controller
                .plugin_media()
                .is_some_and(|(mpv, _)| mpv.get_property::<bool>("seekable").unwrap_or(false))
        {
            editor._pause = Some(Pause::playback(generation, cx));
        }
        let pause = editor._pause.is_some();
        view.editor = Some(editor);
        if pause {
            self.playback(PlaybackCommand::SetPaused(true), cx);
        }
        self.read_export_preview(cx);
    }

    pub(in crate::player) fn scrub_export(&mut self, value: f64, cx: &mut Context<Self>) {
        if let Some(e) = self.editor()
            && let Some(c) = e.clips.get_mut(e.active)
        {
            c.cursor = (value.round() as u64).min(c.duration);
            self.read_export_preview(cx);
        }
    }

    pub(in crate::player) fn split_export(&mut self, value: f64, cx: &mut Context<Self>) {
        if let Some(e) = self.editor() {
            e.split = value.clamp(0., 100.);
            cx.notify();
        }
    }

    pub(super) fn clear_comparison(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.editor() {
            if e.comparing {
                e.preview.cancelled.store(true, Ordering::Release);
                e.comparing = false;
            }
            if let Some(old) = e.comparison.take() {
                cx.defer(move |cx| cx.drop_image(old, None));
            }
        }
    }

    fn compare_export(&mut self, cx: &mut Context<Self>) {
        #[cfg(windows)]
        let effects = self
            .plugins
            .view
            .as_ref()
            .and_then(|v| v.export_options.as_ref())
            .map(|s| self.export_effects(s));
        let Some(view) = self.plugins.view.as_mut() else {
            return;
        };
        let Some(options) = view.export_options.clone() else {
            return;
        };
        let Some(e) = view.editor.as_mut() else {
            return;
        };
        if e.comparing || e.comparison.is_some() {
            self.clear_comparison(cx);
            cx.notify();
            return;
        }
        if e.reading || e.frame.is_none() {
            return;
        }
        let Some(clip) = e.clips.get(e.active) else {
            return;
        };
        let duration = clip.duration;
        let cursor = clip.cursor.min(duration.saturating_sub(100));
        let media = clip.media.clone();
        #[cfg(windows)]
        let effects = match effects {
            Some(Ok(plan)) => plan,
            Some(Err(err)) => {
                view.notice = Some(err.to_string());
                cx.notify();
                return;
            }
            None => return,
        };
        e.preview = Arc::new(export::Control {
            #[cfg(windows)]
            effects,
            ..Default::default()
        });
        let control = e.preview.clone();
        view.notice = None;
        e.comparing = true;
        cx.notify();
        cx.spawn(async move |v, cx| {
            let c = control.clone();
            let result = cx
                .background_executor()
                .spawn(async move { frame(media, cursor, duration, Some(options), &c) })
                .await;
            let _ = v.update(cx, |v, cx| {
                if let Some(view) = v.plugins.view.as_mut()
                    && let Some(e) = view.editor.as_mut()
                    && Arc::ptr_eq(&control, &e.preview)
                    && e.comparing
                {
                    e.comparing = false;
                    match result {
                        Ok(frame) => e.comparison = Some(frame),
                        Err(error) => view.notice = Some(error.to_string()),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn read_export_preview(&mut self, cx: &mut Context<Self>) {
        self.clear_comparison(cx);
        let Some(e) = self.editor() else { return };
        e.preview.cancelled.store(true, Ordering::Release);
        let Some(clip) = e.clips.get(e.active) else {
            e.frame = None;
            return;
        };
        let duration = clip.duration;
        let cursor = clip.cursor.min(duration.saturating_sub(100));
        let media = clip.media.clone();
        e.preview = Arc::default();
        let control = e.preview.clone();
        e.reading = true;
        cx.notify();
        cx.spawn(async move |v, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if control.cancelled.load(Ordering::Acquire) {
                return;
            }
            let c = control.clone();
            let result = cx
                .background_executor()
                .spawn(async move { frame(media, cursor, duration, None, &c) })
                .await;
            let _ = v.update(cx, |v, cx| {
                if let Some(e) = v.editor()
                    && Arc::ptr_eq(&e.preview, &control)
                {
                    if let Some(old) = e.frame.take() {
                        cx.defer(move |cx| cx.drop_image(old, None));
                    }
                    e.frame = result.ok();
                    e.reading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::player::player_view) fn drop_export_files(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> bool {
        if self.editor().is_none() {
            return false;
        }
        self.load_export(Import::Files(paths.to_vec()), cx);
        true
    }

    fn pick_export(&mut self, folder: bool, cx: &mut Context<Self>) {
        if self.picker_open {
            return;
        }
        let Some(view) = &self.plugins.view else {
            return;
        };
        let identity = view.identity.clone();
        self.picker_open = true;
        let task = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: None,
        });
        cx.spawn(async move |v, cx| {
            let result = task.await;
            let _ = v.update(cx, |v, cx| {
                v.picker_open = false;
                if v.plugins
                    .view
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&identity, &s.identity))
                    && let Ok(Ok(Some(paths))) = result
                {
                    v.load_export(Import::Files(paths), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_export_library(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.editor() {
            if e.picker.take().is_some() {
                cx.notify();
                return;
            }
            e.picker = Some(Picker {
                input: AddressInput::inline(String::new(), cx),
                offset: 0,
                hits: vec![],
                loading: false,
                id: Arc::default(),
            });
            self.search_export_library(0, cx);
        }
    }

    fn search_export_library(&mut self, offset: usize, cx: &mut Context<Self>) {
        let catalogs = Catalog::enabled(self);
        let Some(picker) = self.editor().and_then(|e| e.picker.as_mut()) else {
            return;
        };
        if picker.loading {
            return;
        }
        let Some(query) = picker.input.read(cx).unmarked_text().map(str::to_owned) else {
            return;
        };
        picker.loading = true;
        picker.hits.clear();
        let id = picker.id.clone();
        cx.notify();
        cx.spawn(async move |v, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { selection::search(&catalogs, &query, offset) })
                .await;
            let _ = v.update(cx, |v, cx| {
                let result = result.map(|mut hits| {
                    hits.retain(|h| h.valid(v));
                    hits
                });
                if let Some(view) = v.plugins.view.as_mut()
                    && let Some(picker) = view.editor.as_mut().and_then(|e| e.picker.as_mut())
                    && Arc::ptr_eq(&picker.id, &id)
                {
                    picker.loading = false;
                    picker.offset = offset;
                    match result {
                        Ok(hits) => {
                            picker.hits = hits;
                            view.notice = None;
                        }
                        Err(err) => view.notice = Some(err.to_string()),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn load_export(&mut self, input: Import, cx: &mut Context<Self>) {
        let owner = if let Import::Library(hit) = &input {
            if !hit.valid(self) {
                self.search_export_library(0, cx);
                return;
            }
            Some(hit.clone())
        } else {
            None
        };
        let Some(e) = self.editor() else { return };
        if e.loading {
            return;
        }
        e.loading = true;
        let limit = 64usize.saturating_sub(e.clips.len());
        let stop = e.stop.clone();
        let abort = stop.clone();
        let task = cx
            .background_executor()
            .spawn(async move { load(input, &abort, limit) });
        cx.spawn(async move |v, cx| {
            let result = task.await;
            let _ = v.update(cx, |v, cx| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let result = if owner.as_ref().is_some_and(|hit| !hit.valid(v)) {
                    Err(anyhow::anyhow!("Library disabled"))
                } else {
                    result
                };
                let Some(e) = v.editor() else { return };
                e.loading = false;
                match result {
                    Ok(clips) => {
                        e.active = e.clips.len();
                        e.clips.extend(clips);
                        e.picker = None;
                        if let Some(view) = v.plugins.view.as_mut() {
                            view.notice = None;
                            view.export_page = ExportPage::Edit;
                        }
                        v.read_export_preview(cx);
                    }
                    Err(err) => {
                        if let Some(view) = &mut v.plugins.view {
                            view.notice = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn queue_selection(
        &mut self,
        seconds: Option<u64>,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let view = self.plugins.view.as_ref().context("Closed")?;
        let e = view.editor.as_ref().context("No input")?;
        let plugin = view.plugin.clone();
        let approval = view.approval.clone();
        let mut jobs = vec![];
        for (idx, c) in e.clips.iter().enumerate() {
            if !all && idx != e.active {
                continue;
            }
            let mut options = view.export_options.clone().context("Export disabled")?;
            options.start_ms = c.start;
            options.end_ms = Some(if let Some(n) = seconds {
                c.cursor
                    .max(c.start)
                    .min(c.end.saturating_sub(n * 1000).max(c.start))
                    .saturating_add(n * 1000)
                    .min(c.end)
            } else {
                c.end
            });
            if let Some(n) = seconds {
                options.start_ms = options
                    .end_ms
                    .unwrap()
                    .saturating_sub(n * 1000)
                    .max(c.start);
            }
            jobs.push(Job::selected(
                &self.controller,
                c.media.clone(),
                c.duration,
                options,
            )?);
        }
        ensure!(!jobs.is_empty(), "No video selected");
        ensure!(
            self.plugins.exports.remaining() >= jobs.len(),
            "Export queue full"
        );
        for job in jobs {
            self.enqueue_export(&plugin, &approval, job, cx)?;
        }
        self.show_export_queue(cx);
        Ok(())
    }
}

impl Editor {
    pub(super) fn tracks(&self) -> &[media_info::MediaTrackInfo] {
        self.clips
            .get(self.active)
            .map_or(&[], |c| c.tracks.as_slice())
    }
    pub(super) fn render(
        &self,
        ui: &UiState,
        p: Palette,
        width: f32,
        height: f32,
        cx: &Context<PlayerView>,
    ) -> (Div, Option<Div>) {
        let mut actions = None;
        let reserved = if width >= 840. {
            400.
        } else if width >= 640. {
            445.
        } else {
            525.
        };
        let preview_height = (height - reserved).clamp(94., 420.);
        let row = || div().flex_none().flex().items_center().gap_2().flex_wrap();
        let button = |tag: &'static str| text_button(tag, ui.label(tag), p, false).cursor_pointer();
        let mut body = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                row()
                    .child(
                        button("plugins.exportFile")
                            .on_click(cx.listener(|v, _, _, cx| v.pick_export(false, cx))),
                    )
                    .child(
                        button("plugins.exportLibrary")
                            .on_click(cx.listener(|v, _, _, cx| v.toggle_export_library(cx))),
                    )
                    .child(
                        button("plugins.exportFolder")
                            .on_click(cx.listener(|v, _, _, cx| v.pick_export(true, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(145.))
                            .h(px(32.))
                            .flex()
                            .rounded(px(8.))
                            .bg(p.control)
                            .child(input_field(
                                &self.address,
                                Some(ui.label("plugins.exportUrl")),
                                p,
                                cx,
                            )),
                    )
                    .child(
                        button("plugins.exportAdd").on_click(cx.listener(|v, _, _, cx| {
                            if let Some(e) = v.editor()
                                && let Some(url) =
                                    e.address.read(cx).unmarked_text().map(str::to_owned)
                            {
                                e.address = AddressInput::inline(String::new(), cx);
                                v.load_export(Import::Url(url), cx);
                            }
                        })),
                    ),
            )
            .when_some(self.picker.as_ref(), |el, picker| {
                let offset = picker.offset;
                let page = |key: &'static str, cursor| {
                    button(key).on_click(
                        cx.listener(move |v, _, _, cx| v.search_export_library(cursor, cx)),
                    )
                };
                el.child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(160.))
                                .h(px(32.))
                                .flex()
                                .rounded(px(8.))
                                .bg(p.control)
                                .child(input_field(
                                    &picker.input,
                                    Some(ui.label("plugins.exportLibraryHint")),
                                    p,
                                    cx,
                                )),
                        )
                        .child(page("plugins.exportFind", 0))
                        .when(offset > 0, |r| {
                            r.child(page("plugins.exportPrevious", offset.saturating_sub(PAGE)))
                        })
                        .when(picker.hits.len() > PAGE, |r| {
                            r.child(page("plugins.exportNext", offset + PAGE))
                        }),
                )
                .when(picker.loading, |r| {
                    r.child(ui.label("plugins.exportReading"))
                })
                .when(!picker.loading && picker.hits.is_empty(), |r| {
                    r.child(ui.label("plugins.exportLibraryEmpty"))
                })
                .child(row().children(
                    picker.hits.iter().take(PAGE).enumerate().map(|(n, hit)| {
                        let hit = hit.clone();
                        text_button(
                            item_id("export-library-item", &n.to_string()),
                            format!("＋ {}", hit.label),
                            p,
                            false,
                        )
                        .max_w(px((width - 60.).clamp(140., 440.)))
                        .truncate()
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.load_export(Import::Library(hit.clone()), cx)
                        }))
                    }),
                ))
            })
            .when(self.loading, |el| {
                el.child(ui.label("plugins.exportReading"))
            })
            .child(row().children(self.clips.iter().enumerate().map(|(i, c)| {
                text_button(
                    item_id("export-input", &i.to_string()),
                    c.name.clone(),
                    p,
                    i == self.active,
                )
                .max_w(px(260.))
                .truncate()
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(e) = v.editor()
                        && i < e.clips.len()
                    {
                        e.active = i;
                        e.frame = None;
                        v.read_export_preview(cx);
                    }
                }))
            })));
        if let Some(c) = self.clips.get(self.active) {
            let send = |seconds: Option<u64>, all: bool| {
                let key = if all {
                    "plugins.exportAll"
                } else {
                    "plugins.exportSubmit"
                };
                let label = seconds.map_or_else(
                    || ui.label(key).to_string(),
                    |n| format!("{} {n}s", ui.label("plugins.exportSample")),
                );
                text_button(
                    item_id("export-submit", &label),
                    label,
                    p,
                    seconds.is_none() && !all,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| {
                    let err = v.queue_selection(seconds, all, cx).err();
                    if let Some(view) = &mut v.plugins.view {
                        view.notice = err.map(|e| e.to_string());
                    }
                    cx.notify();
                }))
            };
            let mark = |key: &'static str| {
                button(key).on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(e) = v.editor()
                        && let Some(c) = e.clips.get_mut(e.active)
                    {
                        match key {
                            "plugins.exportIn" => c.mark(true),
                            "plugins.exportOut" => c.mark(false),
                            _ => {
                                c.start = 0;
                                c.end = c.duration;
                            }
                        }
                        cx.notify();
                    }
                }))
            };
            body = body
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(preview_height))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .bg(p.control)
                        .when_some(self.frame.clone(), |el, frame| {
                            let Some(right) = self.comparison.clone() else {
                                return el
                                    .child(img(frame).size_full().object_fit(ObjectFit::Contain));
                            };
                            let size = frame.size(0);
                            let (w, h) = fit_preview(
                                width - 50.,
                                preview_height,
                                [size.width.0 as f32, size.height.0 as f32],
                            );
                            let split = w * (self.split as f32) / 100.;
                            el.child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .w(px(w))
                                    .h(px(h))
                                    .child(img(right).size_full())
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .h_full()
                                            .w(px(split))
                                            .overflow_hidden()
                                            .child(img(frame).flex_none().w(px(w)).h(px(h))),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(split))
                                            .top_0()
                                            .h_full()
                                            .w(px(2.))
                                            .bg(p.accent),
                                    ),
                            )
                        })
                        .when(self.frame.is_none(), |el| {
                            el.child(ui.label(if self.reading {
                                "plugins.exportReading"
                            } else {
                                "plugins.exportNoFrame"
                            }))
                        }),
                )
                .child(
                    row()
                        .child(
                            button(if self.comparing {
                                "plugins.exportComparing"
                            } else if self.comparison.is_some() {
                                "plugins.exportCompareClose"
                            } else {
                                "plugins.exportCompare"
                            })
                            .on_click(cx.listener(|v, _, _, cx| v.compare_export(cx))),
                        )
                        .when(self.comparison.is_some(), |el| {
                            el.child(ui.label("plugins.exportCompareOriginal"))
                                .child(slider("export-split", self.split, 100., p, cx))
                                .child(ui.label("plugins.exportCompareEncoded"))
                        }),
                )
                .child(
                    row()
                        .child(timestamp(c.cursor))
                        .child(slider(
                            "export-scrub",
                            c.cursor as f64,
                            c.duration as f64,
                            p,
                            cx,
                        ))
                        .child(timestamp(c.duration)),
                )
                .child(
                    row()
                        .child(mark("plugins.exportIn"))
                        .child(timestamp(c.start))
                        .child(mark("plugins.exportOut"))
                        .child(timestamp(c.end))
                        .child(mark("plugins.exportWhole"))
                        .child(div().text_color(p.muted).child(format!(
                            "{}  {}",
                            ui.label("plugins.exportDuration"),
                            timestamp(c.end - c.start)
                        )))
                        .child(button("plugins.exportDrop").on_click(cx.listener(
                            |v, _, _, cx| {
                                if let Some(e) = v.editor()
                                    && e.active < e.clips.len()
                                {
                                    e.clips.remove(e.active);
                                    e.active = e.active.min(e.clips.len().saturating_sub(1));
                                    e.frame = None;
                                    v.read_export_preview(cx);
                                    cx.notify();
                                }
                            },
                        ))),
                );
            actions = Some(
                row()
                    .child(send(None, false))
                    .when(self.clips.len() > 1, |r| r.child(send(None, true)))
                    .children(
                        [5, 10, 15]
                            .into_iter()
                            .filter(|n| n * 1000 <= c.end - c.start)
                            .map(|n| send(Some(n), false)),
                    ),
            );
        }
        (body, actions)
    }
}

#[cfg(all(test, windows))]
pub(super) async fn probe_export(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> Result<()> {
    use super::super::exports::State;
    use super::probe::wait;
    use openplayer_plugin_sdk::ExportFormat;
    let was_playing = window.update(cx, |v, _, cx| {
        let was_playing = v.ui.playing;
        let view = v.plugins.view.as_mut().unwrap();
        view.inputs
            .insert("start".into(), AddressInput::inline("1.250".into(), cx));
        view.inputs.insert(
            "end".into(),
            AddressInput::inline("00:00:13.500".into(), cx),
        );
        view.expanded = true;
        v.sync_export_editor(cx);
        cx.notify();
        was_playing
    })?;
    wait(window, cx, "frame", |v| {
        v.plugins
            .view
            .as_ref()
            .and_then(|s| s.editor.as_ref())
            .is_some_and(|e| e.frame.is_some())
    })
    .await?;
    let pos = window.update(cx, |v, _, cx| {
        ensure!(!v.ui.playing, "Export should pause playback");
        let clip = &v.editor().unwrap().clips[0];
        ensure!(
            (clip.start, clip.end) == (1250, 13500),
            "Quick panel selection was lost"
        );
        v.scrub_export(7200., cx);
        Ok::<_, anyhow::Error>(v.ui.position)
    })??;
    wait(window, cx, "scrub", |v| {
        v.plugins
            .view
            .as_ref()
            .and_then(|s| s.editor.as_ref())
            .is_some_and(|e| !e.reading && e.frame.is_some())
    })
    .await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        ensure!(
            (v.ui.position - pos).abs() < 0.12,
            "Scrubbing moved the main video"
        );
        let view = v.plugins.view.as_mut().unwrap();
        let options = view.export_options.as_mut().unwrap();
        options.width = Some(320);
        options.format = ExportFormat::Mkv;
        v.compare_export(cx);
        Ok(())
    })??;
    wait(window, cx, "comparison", |v| {
        v.plugins
            .view
            .as_ref()
            .and_then(|s| s.editor.as_ref())
            .is_some_and(|e| e.comparison.is_some())
    })
    .await?;
    window.update(cx, |v, _, cx| -> Result<()> {
        v.split_export(25., cx);
        ensure!(v.editor().is_some_and(|e| e.split == 25.));
        v.clear_comparison(cx);
        v.queue_selection(Some(5), false, cx)?;
        ensure!(v.plugins.view.as_ref().unwrap().export_page == ExportPage::Queue);
        v.plugins
            .view
            .as_mut()
            .unwrap()
            .export_options
            .as_mut()
            .unwrap()
            .format = ExportFormat::Webp;
        v.queue_selection(Some(5), false, cx)?;
        v.plugins.view = None;
        cx.notify();
        Ok(())
    })??;
    wait(window, cx, "background exports", |v| {
        v.plugins
            .exports
            .list("dev.openplayer.segment.export", false)
            .filter(|e| matches!(e.state, State::Failed | State::Saved))
            .count()
            == 2
    })
    .await?;
    window.update(cx, |v, _, _| -> Result<()> {
        ensure!(!was_playing || v.ui.playing, "Main video did not resume");
        for e in v
            .plugins
            .exports
            .list("dev.openplayer.segment.export", false)
        {
            ensure!(
                e.output.as_ref().is_some_and(|p| p.is_file()),
                "Failed to save: {:?}",
                e.failure
            );
            eprintln!("CADENCE background export {} {}", e.name, e.progress());
        }
        Ok(())
    })??;
    eprintln!("CADENCE end export340");
    Ok(())
}

#[test]
fn export_range_and_comparison_geometry() {
    for ms in [0, 1, 100, 61500, 3600111, 1023456789] {
        assert_eq!(parse_time(&timestamp(ms)), Some(ms));
    }
    assert_eq!(parse_time("1:02.25"), Some(62250));
    for invalid in ["NaN", "1:60", "1:70:00", "-1", "18446744073709551615:00:00"] {
        assert_eq!(parse_time(invalid), None);
    }
    assert_eq!(fit_preview(640., 320., [1080., 1920.]), (180., 320.));
    assert_eq!(fit_preview(360., 300., [1440., 1080.]), (360., 270.));
}

#[test]
fn export_marks_follow_the_cursor_across_the_previous_selection() {
    let mut clip = Clip::new(
        "test".into(),
        Media::File("test.mp4".into()),
        65_000,
        vec![],
    )
    .unwrap();
    clip.end = 10_000;
    clip.cursor = 32_000;
    clip.mark(true);
    assert_eq!((clip.start, clip.end), (32_000, 42_000));
    clip.cursor = 8900;
    clip.mark(false);
    assert_eq!((clip.start, clip.end), (0, 8900));
    clip.cursor = clip.duration;
    clip.mark(true);
    assert_eq!((clip.start, clip.end), (64_900, 65_000));
}
