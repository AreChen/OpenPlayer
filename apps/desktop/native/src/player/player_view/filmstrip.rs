//! Timeline previews never seek the playback core. One cancellable task feeds
//! the shared interactive decoder, with a small cache scoped to this hover.
use std::{
    collections::VecDeque,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, Div, MouseButton, MouseDownEvent, ObjectFit, Pixels, Point, RenderImage,
    Window, div, img, point, prelude::*, px, rgb, rgba, size,
};
use gpui_ce_motion::{Easing, MotionState, MotionValue, Transition};
use openplayer_core::PlaybackCommand;
use tokio::sync::watch;

use super::{
    PlayerView,
    quick_open::previews::{PreviewWorker, SeekMode, supports_preview},
    timeline::time_label,
};
use crate::player::motion::sample_disclosure;

const COUNT: usize = 5;
const MAX_FRAMES: usize = 12;
const GAP: f32 = 5.;
const WIDTH: f32 = 390.;
const TILE_TRANSITION: Transition = Transition::Tween(Duration::from_millis(82), Easing::EaseOut);

// Hit test the last rendered widths, sharing the gaps between adjacent
// columns. This also works above short tiles and before a frame is ready.
fn column_at(widths: &[f32; COUNT], x: f32) -> usize {
    let mut right = 0.;
    for (i, width) in widths.iter().enumerate() {
        right += width;
        if x < right + GAP / 2. {
            return i;
        }
        right += GAP;
    }
    COUNT - 1
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Samples {
    ms: [u64; COUNT],
    focus: usize,
}

impl Samples {
    fn at(fraction: f64, duration: f64) -> Self {
        // Keep all five choices distinct near either end. Leave room for the
        // last decodable frame instead of seeking to EOF.
        let end = (duration * 1000.) as u64 - 100;
        // Keep the whole neighborhood within a short sequential decode even
        // for feature-length media.
        let step = (end / 90).clamp(1000, 1800).min(end / COUNT as u64);
        let target = ((fraction.clamp(0., 1.) * duration * 1000.).round() as u64).min(end);
        // Snap neighbors to a shared grid. Small mouse movements only
        // invalidate the focused frame, not the four surrounding samples.
        let ticks = end / step;
        let closest = (target as f64 / end as f64 * ticks as f64).round() as u64;
        let first = closest.saturating_sub(2).min(ticks - 4);
        let focus = (closest - first) as usize;
        let mut ms = std::array::from_fn(|i| {
            ((first + i as u64) as u128 * u128::from(end) / u128::from(ticks)) as u64
        });
        ms[focus] = target;
        Self { ms, focus }
    }
}

pub(super) struct Filmstrip {
    source: String,
    duration: f64,
    track: Bounds<Pixels>,
    area: Bounds<Pixels>,
    entry: Bounds<Pixels>,
    rail_y: Pixels,
    anchor: f32,
    samples: Samples,
    expanded: bool,
    hover_x: Option<f32>,
    selected: usize,
    widths: [f32; COUNT],
    // Only the timestamp grid changes the decode target. The second field
    // tells the worker to skip the dwell when the pointer approaches the card.
    positions: watch::Sender<(Samples, bool)>,
    _job: gpui::Task<()>,
    #[cfg(windows)]
    tick: Option<gpui::Task<()>>,
    frames: VecDeque<(u64, Arc<RenderImage>)>,
    draft: Option<(u64, Arc<RenderImage>)>,
    entrance: MotionState,
    epoch: Instant,
    emphasis: [MotionValue; COUNT],
    reveal: [MotionValue; COUNT],
}

fn release(image: Arc<RenderImage>, cx: &mut Context<PlayerView>) {
    cx.defer(move |cx| {
        cx.drop_image(image, None);
    });
}

impl Filmstrip {
    fn prime(&self) {
        self.positions
            .send_if_modified(|(_, early)| !std::mem::replace(early, true));
    }

    fn select_hovered(&mut self) -> bool {
        let Some(x) = self.hover_x else { return false };
        let i = column_at(&self.widths, x - f32::from(self.area.left()));
        if i == self.selected
            || (i != self.samples.focus && self.cached(self.samples.ms[i]).is_none())
        {
            return false;
        }
        // Start the tween at the input event, not at the next paint.
        let now = self.epoch.elapsed();
        self.emphasis[self.selected].animate(0., TILE_TRANSITION, now);
        self.emphasis[i].animate(1., TILE_TRANSITION, now);
        self.selected = i;
        true
    }

    fn cached(&self, ms: u64) -> Option<&Arc<RenderImage>> {
        self.frames
            .iter()
            .find(|(key, _)| *key == ms)
            .map(|(_, image)| image)
    }

    fn insert(&mut self, ms: u64, image: Arc<RenderImage>, cx: &mut Context<PlayerView>) {
        if self.frames.len() >= MAX_FRAMES
            && let Some(index) = self
                .frames
                .iter()
                .position(|(key, _)| !self.samples.ms.contains(key))
            && let Some((_, old)) = self.frames.remove(index)
        {
            release(old, cx);
        }
        self.frames.push_back((ms, image));
        // A stationary cursor doesn't emit another MouseMove when a delayed
        // thumbnail replaces its spacer.
        self.select_hovered();
        if self.expanded || ms == self.samples.ms[self.samples.focus] {
            cx.notify();
        }
    }

    fn start(
        source: &str,
        duration: f64,
        track: Bounds<Pixels>,
        pointer: Point<Pixels>,
        samples: Samples,
        cx: &mut Context<PlayerView>,
    ) -> Self {
        let path = Path::new(source).to_owned();
        let worker = PreviewWorker::new(Default::default());
        let (positions, mut changes) = watch::channel((samples, false));
        let timer = cx.background_executor().clone();
        let job = cx.spawn(async move |view, cx| {
            let mut layout = None;
            let mut next_draft = Instant::now();
            'positions: loop {
                // Coalesce fast sweeps before submitting any work. Keep the
                // keyframe rate bounded even on tiny, inexpensive videos.
                if let Some(delay) = next_draft.checked_duration_since(Instant::now()) {
                    timer.timer(delay).await;
                }
                let (samples, _) = *changes.borrow_and_update();
                let started = Instant::now();
                let focus = samples.ms[samples.focus];
                let Ok(Some(mut missing)) = view.update(cx, |v, _| {
                    v.filmstrip.as_ref().map(|s| {
                        samples.ms.into_iter().filter(|ms| s.cached(*ms).is_none()).collect::<Vec<_>>()
                    })
                }) else { return };
                let seek = |ms: u64, mode| {
                    worker.scrub(path.clone(), ms as f64 / (duration * 1000.), mode)
                };
                if missing.contains(&focus) {
                    next_draft = started + Duration::from_millis(32);
                    if let Some(reply) = seek(focus, SeekMode::Keyframe)
                        && let Ok(Some(cover)) = reply.await
                    {
                        layout = Some(cover.info);
                        let _ = view.update(cx, |v, cx| {
                            if let Some(strip) = &mut v.filmstrip {
                                if let Some((_, old)) = strip.draft.replace((focus, cover.image)) {
                                    release(old, cx);
                                }
                                cx.notify();
                            }
                        });
                    }
                }
                if !missing.is_empty() {
                    // Motion towards the preview bypasses the dwell. Opening
                    // the strip must never restart an in-flight decode.
                    let delay = match openplayer_tasks::BACKGROUND.load() {
                        openplayer_tasks::Load::Idle => 55,
                        openplayer_tasks::Load::Playing => 75,
                        openplayer_tasks::Load::Contended => 150,
                    };
                    tokio::select! {
                        biased;
                        signal = changes.wait_for(|&(new, early)| new != samples || early) => {
                            let Ok(signal) = signal else { return };
                            if signal.0 != samples { continue 'positions; }
                        }
                        _ = timer.timer(Duration::from_millis(delay).saturating_sub(started.elapsed())) => {}
                    }
                }
                // One sequential pass refines the center and warms the four
                // surrounding cards. Never reread already cached timestamps.
                if !missing.is_empty()
                    && let Some(info) = layout
                    && let Some(mut stream) = worker.strip(path.clone(), missing.clone(), info)
                {
                    let mut received = 0;
                    for &ms in &missing {
                        let image = tokio::select! {
                            biased;
                            change = changes.wait_for(|&(new, _)| new != samples) => {
                                if change.is_err() { return }
                                continue 'positions;
                            }
                            image = stream.recv() => image,
                        };
                        let Some(image) = image else { break };
                        let _ = view.update(cx, |v, cx| {
                            if let Some(strip) = &mut v.filmstrip && strip.samples == samples {
                                strip.insert(ms, image, cx);
                            }
                        });
                        received += 1;
                    }
                    missing.drain(..received);
                }
                // Truncated streams (e.g. near EOF) or a missing draft layout.
                missing.sort_by_key(|ms| ms.abs_diff(focus));
                for ms in missing {
                    // Don't chase missing neighbors with separate seeks if
                    // the pointer is still on the rail.
                    if ms != focus && !changes.borrow().1 {
                        let Ok(signal) = changes.wait_for(|&(new, early)| new != samples || early).await else { return };
                        if signal.0 != samples { continue 'positions; }
                    }
                    let fetch = || async { seek(ms, SeekMode::Exact)?.await.ok()? };
                    let cover = tokio::select! {
                        biased;
                        change = changes.wait_for(|&(new, _)| new != samples) => {
                            if change.is_err() { return }
                            continue 'positions;
                        },
                        image = async {
                            let frame = fetch().await;
                            if frame.is_none() && ms == focus {
                                fetch().await
                            } else {
                                frame
                            }
                        } => image,
                    };
                    if let Some(cover) = cover {
                        layout = Some(cover.info);
                        let _ = view.update(cx, |v, cx| {
                            if let Some(strip) = &mut v.filmstrip && strip.samples == samples {
                                strip.insert(ms, cover.image, cx);
                            }
                        });
                    }
                }
                if changes.changed().await.is_err() {
                    break;
                }
            }
        });
        Self {
            source: source.to_owned(),
            duration,
            track,
            area: track,
            entry: track,
            anchor: f32::from(pointer.x),
            rail_y: pointer.y,
            samples,
            expanded: false,
            hover_x: None,
            selected: samples.focus,
            widths: [0.; COUNT],
            positions,
            _job: job,
            #[cfg(windows)]
            tick: None,
            frames: VecDeque::new(),
            draft: None,
            entrance: MotionState::default(),
            epoch: Instant::now(),
            emphasis: std::array::from_fn(|i| {
                MotionValue::new(if i == samples.focus { 1. } else { 0. })
            }),
            reveal: std::array::from_fn(|_| MotionValue::new(0.)),
        }
    }
}

impl PlayerView {
    pub(in crate::player) fn preview_timeline(
        &mut self,
        track: Bounds<Pixels>,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let duration = self.ui.duration;
        if !self.ui.timeline_preview
            || !duration.is_finite()
            || duration < 0.5
            || !track.contains(&pointer)
            || track.size.width <= px(0.)
        {
            return;
        }
        let Some(source) = self.controller.local_video_source() else {
            return;
        };
        let x = f32::from(pointer.x);
        let fraction = f64::from((pointer.x - track.origin.x) / track.size.width);
        let samples = Samples::at(fraction, duration);
        if let Some(strip) = &mut self.filmstrip {
            if strip.source != source || (strip.duration - duration).abs() > 0.1 {
                self.dismiss_filmstrip(cx);
                return;
            }
            let upward = strip.rail_y - pointer.y >= px(2.) && (x - strip.anchor).abs() <= 3.;
            strip.rail_y = pointer.y;
            if strip.samples == samples
                && strip.anchor == x
                && strip.track == track
                && !strip.expanded
            {
                if upward {
                    strip.prime();
                }
                return;
            }
            if samples != strip.samples {
                strip.samples = samples;
                strip.positions.send_replace((samples, upward));
            } else if upward {
                strip.prime();
            }
            if strip.expanded || strip.selected != samples.focus {
                let now = strip.epoch.elapsed();
                for i in 0..COUNT {
                    strip.emphasis[i].jump(if i == samples.focus { 1. } else { 0. }, now);
                    if i != samples.focus {
                        strip.reveal[i].jump(0., now);
                    }
                }
            }
            strip.expanded = false;
            strip.hover_x = None;
            strip.selected = samples.focus;
            strip.anchor = x;
            strip.track = track;
        } else {
            if !supports_preview(Path::new(source)) {
                return;
            }
            self.filmstrip = Some(Filmstrip::start(
                source, duration, track, pointer, samples, cx,
            ));
        }
        cx.notify();
    }

    pub(super) fn track_filmstrip(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(strip) = &mut self.filmstrip else {
            return;
        };
        if strip.track.contains(&pointer) {
            return;
        }
        if !strip.area.contains(&pointer) {
            self.dismiss_filmstrip(cx);
            cx.notify();
        } else if !strip.expanded {
            strip.prime();
            if strip.entry.contains(&pointer) {
                strip.expanded = true;
                strip.hover_x = Some(f32::from(pointer.x));
                cx.notify();
            }
        } else {
            strip.hover_x = Some(f32::from(pointer.x));
            if strip.select_hovered() {
                cx.notify();
            }
        }
    }

    pub(super) fn dismiss_filmstrip(&mut self, cx: &mut Context<Self>) {
        if let Some(strip) = self.filmstrip.take() {
            for (_, image) in strip.frames {
                release(image, cx);
            }
            if let Some((_, image)) = strip.draft {
                release(image, cx);
            }
        }
    }

    pub(super) fn render_filmstrip(
        &mut self,
        allowed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let strip = self.filmstrip.as_mut()?;
        let viewport = window.viewport_size();
        if !allowed
            || self.controller.local_video_source() != Some(strip.source.as_str())
            || (self.ui.duration - strip.duration).abs() > 0.1
            || strip.track.right() > viewport.width
            || strip.track.bottom() > viewport.height
        {
            self.dismiss_filmstrip(cx);
            return None;
        }
        let now = strip.epoch.elapsed();
        let reduced = self.reduced_motion || cx.reduce_motion();
        let entrance = sample_disclosure(&mut strip.entrance, true, now, reduced);
        let alpha = entrance.target().alpha().clamp(0., 1.);
        let mut animating = entrance.is_animating();
        let weights: [f32; COUNT] = std::array::from_fn(|i| {
            let frame = strip.emphasis[i].sample(now, reduced);
            animating |= frame.is_animating();
            frame.value() as f32
        });
        // Keep the row width fixed as a card grows. The transparent bottom
        // edge meets the slider so moving onto a frame never crosses a gap.
        let expanded = strip.expanded;
        let focus = strip.samples.focus;
        let full = (f32::from(viewport.width) - 16.).clamp(120., WIDTH);
        let near = if focus == 0 || focus == COUNT - 1 {
            1.
        } else {
            2.
        };
        let unit = (full - GAP * (COUNT - 1) as f32) / (52. * COUNT as f32 + 77. + 16. * near);
        let single = 129. * unit;
        let width = if expanded { full } else { single };
        let offset = if expanded {
            // Keep the focused frame under the pointer near either end.
            let preceding = focus as f32 * (52. * unit + GAP);
            preceding + if focus > 0 { 16. * unit } else { 0. } + single * 0.5
        } else {
            single * 0.5
        };
        let left =
            (strip.anchor - offset).clamp(8., (f32::from(viewport.width) - width - 8.).max(8.));
        let height = (full * 0.21 + 12.).min(f32::from(strip.track.top()).max(0.));
        let top = strip.track.top() - px(height);
        strip.area = Bounds::new(point(px(left), top), size(px(width), px(height + 1.)));
        let p = self.palette;
        let padding = 3. + 7. * alpha;
        let mut row = div()
            .absolute()
            .left(px(left))
            .top(top)
            .w(px(width))
            .h(px(height))
            .flex()
            .items_end()
            .gap(px(GAP))
            .pb(px(padding))
            .occlude()
            .opacity(alpha);
        let widths: [f32; COUNT] = std::array::from_fn(|i| {
            let neighbors = weights
                .iter()
                .enumerate()
                .filter(|(j, _)| i.abs_diff(*j) == 1)
                .map(|(_, w)| w)
                .sum::<f32>();
            52. + 77. * weights[i] + 16. * neighbors
        });
        let scale = (full - GAP * (COUNT - 1) as f32) / widths.iter().sum::<f32>();
        if !expanded {
            let h = (single * 9. / 16.).min((height - 10.).max(1.));
            strip.entry = Bounds::new(
                point(px(left), strip.track.top() - px(h + padding)),
                size(px(single), px(h)),
            );
        }
        strip.widths = widths.map(|w| w * scale);
        for (i, ms) in strip.samples.ms.iter().copied().enumerate() {
            if !expanded && i != focus {
                continue;
            }
            let selected = i == strip.selected;
            let w = if expanded { strip.widths[i] } else { single };
            let picture = strip
                .cached(ms)
                .or_else(|| {
                    strip
                        .draft
                        .as_ref()
                        .filter(|(key, _)| {
                            i == strip.samples.focus
                                && key.abs_diff(ms) <= (strip.duration * 40.) as u64
                        })
                        .map(|(_, image)| image)
                })
                .cloned();
            // Reserve the column without showing blank time chips or
            // accepting clicks until a frame actually exists.
            if i != focus && picture.is_none() {
                row = row.child(div().flex_none().w(px(w)));
                continue;
            }
            strip.reveal[i].animate(
                if picture.is_some() { 1. } else { 0. },
                TILE_TRANSITION,
                now,
            );
            let reveal = strip.reveal[i].sample(now, reduced);
            animating |= reveal.is_animating();
            // A warm image should already be visible on its first paint.
            let show = 0.55 + 0.45 * reveal.value() as f32;
            let h = (w * 9. / 16.).min((height - 10.).max(1.));
            let tile = div()
                .relative()
                .flex_none()
                .w(px(w))
                .h(px(if i == focus {
                    h
                } else {
                    h * (0.78 + 0.22 * show)
                }))
                .rounded(px(7.))
                .overflow_hidden()
                .bg(p.strong)
                .opacity(if i == focus {
                    1.
                } else {
                    show * (0.78 + 0.22 * weights[i])
                })
                .border_1()
                .border_color(if selected { p.accent } else { p.line })
                .when_some(picture, |el, frame| {
                    el.child(
                        img(frame)
                            .opacity(if i == focus { show } else { 1. })
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(6.)),
                    )
                })
                .when(selected, |el| {
                    let stamp = time_label(ms as f64 / 1000., &self.ui);
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_end()
                            .justify_center()
                            .pb(px(3.))
                            .child(
                                div()
                                    .bg(rgba(0x07090bd9))
                                    .rounded(px(4.))
                                    .px(px(4.))
                                    .text_color(rgb(0xffffff))
                                    .font_family("Consolas")
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .child(stamp),
                            ),
                    )
                });
            // A level sweep from the tall middle frame must still reach
            // shorter neighbors. Keep the hit columns at the same height.
            let tile = div()
                .id(("timeline-frame", i))
                .when(expanded, |el| el.h_full())
                .when(!expanded, |el| el.h(px(h)))
                .w(px(w))
                .flex_none()
                .flex()
                .items_end()
                .cursor_pointer()
                .child(tile)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(s) = &view.filmstrip
                            && s.samples.ms[i] == ms
                            && (s.expanded || s.samples.focus == i)
                            && view.controller.local_video_source() == Some(s.source.as_str())
                        {
                            view.dismiss_filmstrip(cx);
                            view.playback(PlaybackCommand::SeekTo(ms as f64 / 1000.), cx);
                        }
                    }),
                );
            row = row.child(tile);
        }
        if expanded && strip.select_hovered() {
            cx.notify();
        }
        if animating && window.visibility().is_visible() {
            // As with plugin disclosures, a paused Windows swap chain
            // may not deliver the next GPUI animation frame. Keep just
            // one wake-up pending and stop as soon as the motion settles.
            #[cfg(windows)]
            if strip.tick.is_none() {
                strip.tick = Some(cx.spawn(async move |owner, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(12))
                        .await;
                    let _ = owner.update(cx, |v, cx| {
                        if let Some(strip) = &mut v.filmstrip {
                            strip.tick = None;
                            cx.notify();
                        }
                    });
                }));
            }
            #[cfg(not(windows))]
            window.request_animation_frame();
        }
        Some(row)
    }
}

#[cfg(all(test, windows))]
pub(super) mod probe;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_columns_share_gaps_and_cover_the_entire_strip() {
        let widths = [135., 71., 54., 54., 54.];
        assert_eq!(column_at(&widths, 0.), 0);
        assert_eq!(column_at(&widths, 137.), 0);
        assert_eq!(column_at(&widths, 138.), 1);
        assert_eq!(column_at(&widths, 173.), 1);
        assert_eq!(column_at(&widths, 387.), 4);
    }

    #[test]
    fn nearby_pointer_moves_keep_neighbor_times_stable() {
        let a = Samples::at(0.45, 162.);
        let b = Samples::at(0.451, 162.);
        assert_ne!(a.ms[2], b.ms[2]);
        for i in [0, 1, 3, 4] {
            assert_eq!(a.ms[i], b.ms[i]);
        }
    }

    #[test]
    fn five_distinct_samples_keep_focus_under_pointer_even_at_boundaries() {
        for duration in [0.5, 3., 162., 7200.] {
            for pixel in 0..=1000 {
                let fraction = pixel as f64 / 1000.;
                let samples = Samples::at(fraction, duration);
                assert!(samples.ms.windows(2).all(|t| t[0] < t[1]));
                assert!(samples.ms[4] - samples.ms[0] <= 7500);
                assert!(samples.ms[4] < (duration * 1000.) as u64);
                let requested = (duration * fraction * 1000.).round() as u64;
                assert!(requested.abs_diff(samples.ms[samples.focus]) <= 100);
            }
        }
    }
}
