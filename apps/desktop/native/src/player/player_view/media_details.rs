use std::{
    cell::Cell,
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};

use gpui::{
    Anchor, Bounds, Context, Div, FontWeight, Pixels, Render, SharedString, Stateful, Task, Window,
    anchored, canvas, div, point, prelude::*, px,
};
use tokio::sync::Mutex;

use super::PlayerView;
use crate::{
    media_paths::local_disk_path,
    player::{
        media_info::{MediaInfo, probe_local},
        player_view::media_properties::{file_size, frame_rate},
        theme::{Palette, icon},
    },
};

/// The title and any already-known fields render immediately. Only local
/// playable files supply a path for a deferred metadata probe.
pub(in crate::player) struct MediaDetails {
    pub name: SharedString,
    pub path: Option<PathBuf>,
    pub duration_ms: Option<u64>,
    pub size: Option<u64>,
}

pub(super) fn duration_label(ms: u64) -> Option<String> {
    if ms == 0 {
        return None;
    }
    let seconds = (ms / 1000).max(1);
    Some(if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    })
}

// Serialize probes across the browser, playlist and recent items. Drop the
// summaries when the last panel closes or the privacy mode changes.
#[derive(Clone, Default)]
pub(super) struct DetailCache(Arc<Mutex<VecDeque<Cached>>>);

struct Cached {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    summary: Summary,
}

#[derive(Clone, Default)]
struct Summary {
    duration_ms: Option<u64>,
    size: Option<u64>,
    video: Option<String>,
    audio: Option<String>,
}

fn join<const N: usize>(parts: [Option<String>; N]) -> Option<String> {
    let line = parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ");
    (!line.is_empty()).then_some(line)
}

impl From<MediaInfo> for Summary {
    fn from(info: MediaInfo) -> Self {
        Self {
            duration_ms: info.duration_seconds.map(|s| (s * 1000.).round() as u64),
            size: info.size_bytes,
            video: info.video.and_then(|v| {
                join([
                    v.width.zip(v.height).map(|(w, h)| format!("{w} × {h}")),
                    v.fps.map(frame_rate),
                    v.codec.map(|s| s.to_ascii_uppercase()),
                ])
            }),
            audio: info.audio.and_then(|a| {
                join([
                    a.codec.map(|s| s.to_ascii_uppercase()),
                    a.sample_rate_hz
                        .map(|rate| format!("{} kHz", rate as f64 / 1000.)),
                ])
            }),
        }
    }
}

impl DetailCache {
    async fn lookup(&self, path: &Path) -> Option<Summary> {
        let mut cache = self.0.lock().await;
        if !local_disk_path(path) {
            return None;
        }
        let metadata = path.metadata().ok()?;
        let size = metadata.len();
        let modified = metadata.modified().ok();
        if let Some(hit) = cache
            .iter()
            .find(|e| e.path == path && e.size == size && Some(e.modified) == modified)
        {
            return Some(hit.summary.clone());
        }
        let summary = Summary::from(probe_local(path).ok()?);
        if let Some(modified) = modified {
            cache.retain(|e| e.path != path);
            cache.push_front(Cached {
                path: path.to_owned(),
                size,
                modified,
                summary: summary.clone(),
            });
            cache.truncate(32);
        }
        Some(summary)
    }
}

impl PlayerView {
    pub(in crate::player) fn with_media_details(
        &self,
        card: Stateful<Div>,
        details: MediaDetails,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let MediaDetails {
            name,
            size,
            path: media,
            duration_ms,
        } = details;
        let owner = cx.entity_id();
        let palette = self.palette;
        let cache = self.media_details.clone();
        // Keep the whole picture available for horizontal scrubbing.
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measured = bounds.clone();
        card.child(
            canvas(move |rect, _, _| measured.set(rect), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .tooltip_show_delay(Duration::from_millis(480))
        .tooltip(move |window, cx| {
            // In an idle virtualized list (e.g. audio only) no preview frame
            // will invalidate the retained owner when a tooltip becomes ready.
            cx.notify(owner);
            let mut target = bounds.get();
            target.origin.x = window
                .mouse_position()
                .x
                .min((target.right() - px(324.)).max(target.left()));
            cx.new(|cx| {
                let job = media.clone().map(|path| {
                    let cache = cache.clone();
                    let work = cx
                        .background_executor()
                        .spawn(async move { cache.lookup(&path).await });
                    cx.spawn(async move |tooltip: gpui::WeakEntity<Details>, cx| {
                        if let Some(mut summary) = work.await {
                            let _ = tooltip.update(cx, |tip, cx| {
                                summary.duration_ms =
                                    summary.duration_ms.or(tip.summary.duration_ms);
                                summary.size = summary.size.or(tip.summary.size);
                                tip.summary = summary;
                                cx.notify();
                                gpui::App::notify(cx, owner);
                            });
                        }
                    })
                });
                Details {
                    target,
                    name: name.clone(),
                    palette,
                    summary: Summary {
                        duration_ms,
                        size,
                        ..Default::default()
                    },
                    _job: job,
                }
            })
            .into()
        })
    }
}

struct Details {
    target: Bounds<Pixels>,
    name: SharedString,
    palette: Palette,
    summary: Summary,
    _job: Option<Task<()>>,
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let info = &self.summary;
        let general = join([
            info.duration_ms.and_then(duration_label),
            info.size.map(file_size),
        ]);
        let panel = div()
            .w(px(324.).min(window.viewport_size().width - px(28.)))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(10.))
            .border_1()
            .border_color(p.line)
            .bg(p.tooltip)
            .shadow(p.elevation())
            .px_3()
            .py_2()
            .text_color(p.text)
            .text_size(px(12.))
            .line_height(px(17.))
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .children(
                [
                    ("file", &general),
                    ("frames", &info.video),
                    ("headphones", &info.audio),
                ]
                .into_iter()
                .filter_map(|(glyph, line)| {
                    let line = line.as_ref()?;
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(p.muted)
                            .child(icon(glyph, p.accent, 13.))
                            .child(line.clone()),
                    )
                }),
            );
        anchored()
            .attach(self.target, Anchor::BottomLeft)
            .offset(point(px(0.), px(5.)))
            .snap_to_window_with_margin(px(8.))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::media_info::{AudioInfo, VideoInfo};

    #[test]
    fn compact_tracks_skip_missing_fields_and_keep_fractional_rates() {
        let audio = AudioInfo {
            codec: Some("aac".into()),
            sample_rate_hz: Some(44_100),
            ..Default::default()
        };
        let summary = Summary::from(MediaInfo {
            audio: Some(audio),
            duration_seconds: Some(1.5),
            ..Default::default()
        });
        assert_eq!(summary.duration_ms, Some(1500));
        assert_eq!(summary.audio.as_deref(), Some("AAC  ·  44.1 kHz"));
        assert!(summary.video.is_none());

        let summary = Summary::from(MediaInfo {
            video: Some(VideoInfo {
                width: Some(1920),
                height: Some(1080),
                fps: Some(23.976),
                ..Default::default()
            }),
            audio: Some(AudioInfo::default()),
            ..Default::default()
        });
        assert_eq!(summary.video.as_deref(), Some("1920 × 1080  ·  23.976 fps"));
        assert!(summary.audio.is_none());
    }
}
