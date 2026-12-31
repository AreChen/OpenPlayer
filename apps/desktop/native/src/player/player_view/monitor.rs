//! Ctrl+Shift+P and MCP share one per-window sample of the playing streams.
use super::*;
use openplayer_backend_mpv::Mpv;

#[cfg(windows)]
mod memory;
#[cfg(windows)]
pub(super) use memory::MemoryMonitor;

const INTERVAL: Duration = Duration::from_millis(800);

pub(super) struct DecodeStats {
    at: Instant,
    decoder: Option<String>,
    resolution: Option<String>,
    pub(super) video_bps: Option<u64>,
    pub(super) audio_bps: Option<u64>,
    pub(super) dropped: Option<u64>,
    pub(super) decoder_dropped: Option<u64>,
}

fn bitrate(value: Option<u64>) -> String {
    match value {
        Some(n) if n >= 1_000_000 => format!("{:.2} Mb/s", n as f64 / 1e6),
        Some(n) if n >= 1_000 => format!("{:.1} kb/s", n as f64 / 1e3),
        Some(n) if n > 0 => format!("{n} b/s"),
        _ => "—".into(),
    }
}

impl DecodeStats {
    fn sample(mpv: &Mpv) -> Self {
        let count = |key| u64::try_from(mpv.get_property::<i64>(key).ok()?).ok();
        let positive = |key| count(key).filter(|n| *n > 0);
        // mpv estimates packet rates over recent keyframe intervals. A missing
        // estimate must never fall back to the file or track average.
        Self {
            at: Instant::now(),
            video_bps: positive("video-bitrate"),
            audio_bps: positive("audio-bitrate"),
            dropped: count("frame-drop-count"),
            decoder_dropped: count("decoder-frame-drop-count"),
            resolution: positive("width")
                .zip(positive("height"))
                .map(|(w, h)| format!("{w}×{h}")),
            decoder: mpv
                .get_property::<String>("hwdec-current")
                .ok()
                .filter(|hw| !hw.is_empty())
                .map(|hw| {
                    if hw == "no" {
                        "CPU".into()
                    } else {
                        hw.to_uppercase()
                    }
                }),
        }
    }

    fn expired(&self) -> bool {
        self.at.elapsed() >= INTERVAL
    }
}

// Seeking changes both the timeline generation and the advancing flag. Neither
// changes the stream or warrants another set of synchronous mpv property reads.
fn stream_changed(previous: &UiState, state: &UiState) -> bool {
    previous.loaded != state.loaded
        || previous.queue_id() != state.queue_id()
        || previous.software_decode != state.software_decode
        || (!Arc::ptr_eq(&previous.tracks, &state.tracks) && previous.tracks != state.tracks)
}

#[cfg(windows)]
fn presentation_row_count(ui: &UiState, height: f32, memory_rows: usize) -> usize {
    // A seek briefly stalls the clock. Keep the last completed sample in place
    // while the header says "Sampling", but hide the rows on a real pause.
    if !ui.playing {
        return 0;
    }
    let available = ((height - 263.) / 18.).max(0.) as usize;
    available.saturating_sub(memory_rows)
}

impl PlayerView {
    pub(super) fn set_monitor(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.monitor != enabled {
            self.monitor = enabled;
            self.decode_stats = None;
            cx.notify();
        }
    }

    pub(super) fn monitor_visible(&self) -> bool {
        self.monitor && !self.workspace_expanded() && self.wall_state().is_none()
    }

    // DirectComposition presents plain video independently. Request a UI
    // update at the sample cadence instead of forcing one for every frame.
    pub(super) fn update_monitor(&mut self, state: &UiState) -> bool {
        if self.decode_stats.is_some() && stream_changed(&self.ui, state) {
            self.decode_stats = None;
        }
        state.loaded
            && self.decode_stats.as_ref().is_none_or(DecodeStats::expired)
            && self.monitor_visible()
    }

    pub(super) fn refresh_decode_stats(&mut self) -> bool {
        if self.decode_stats.as_ref().is_some_and(|s| !s.expired()) {
            return false;
        }
        self.decode_stats = self
            .controller
            .plugin_media()
            .map(|(mpv, _)| DecodeStats::sample(&mpv));
        self.decode_stats.is_some()
    }

    pub(super) fn performance_monitor(&mut self, window: &Window) -> Div {
        self.refresh_decode_stats();
        let size = window.viewport_size();
        let width = (f32::from(size.width) - 32.).clamp(0., 436.);
        let compact = width < 380.;
        #[cfg(any(windows, target_os = "linux"))]
        let height = f32::from(size.height);
        let p = self.palette;
        let ui = &self.ui;
        let status = if !ui.loaded {
            "monitor.idle"
        } else if !ui.playing {
            "plugins.feedPaused"
        } else if !ui.advancing {
            "monitor.sampling"
        } else {
            "plugins.feedPlaying"
        };
        let title = div()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(p.line)
            .pb_1()
            .mb_1()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.accent)
                    .child(ui.label("shortcuts.actions.performanceMonitor")),
            )
            .child(div().text_color(p.muted).child(ui.label(status)));
        let mut panel = div()
            .absolute()
            .left(px(16.))
            .top(px(if window.is_fullscreen() { 16. } else { 51. }))
            .w(px(width))
            .rounded(px(11.))
            .border_1()
            .border_color(p.line)
            .map(|panel| crate::player::widgets::chrome_fill(panel, p.transport, window))
            .p_3()
            .text_color(p.text)
            .text_size(px(if compact { 11. } else { 12. }))
            .line_height(px(if compact { 16. } else { 18. }))
            .child(title);
        let cell = |key: &str, value: SharedString| {
            let color = match key {
                "monitor.videoRate" | "monitor.audioRate" => p.accent,
                "plugins.drops" if &*value != "0" && &*value != "—" => p.danger,
                _ => p.text,
            };
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_1()
                .child(div().truncate().text_color(p.muted).child(ui.label(key)))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(value),
                )
        };
        let shared_row = |[(a, av), (b, bv)]: [(&str, SharedString); 2]| {
            div().flex().gap_4().child(cell(a, av)).child(cell(b, bv))
        };
        let row =
            |values: [(&str, String); 2]| shared_row(values.map(|(key, text)| (key, text.into())));
        #[cfg(windows)]
        if let Some(memory) = &self.memory_monitor {
            panel = panel.children(memory.rows.iter().cloned().map(shared_row));
        }
        let Some(stats) = &self.decode_stats else {
            return panel;
        };
        let codec = |kind: &str| {
            ui.tracks
                .iter()
                .find(|t| t.selected && t.kind == kind)
                .and_then(|t| t.codec.as_ref())
                .map_or_else(|| "—".into(), |c| c.to_uppercase())
        };
        if ui.audio_only {
            return panel.child(row([
                ("media.properties.audio", codec("audio")),
                ("monitor.audioRate", bitrate(stats.audio_bps)),
            ]));
        }
        let drops = match (stats.dropped, stats.decoder_dropped) {
            (None, None) => "—".into(),
            (a, b) => (a.unwrap_or_default() + b.unwrap_or_default()).to_string(),
        };
        panel = panel
            .child(row([
                ("monitor.videoRate", bitrate(stats.video_bps)),
                ("monitor.audioRate", bitrate(stats.audio_bps)),
            ]))
            .child(row([
                (
                    "media.properties.resolution",
                    stats.resolution.clone().unwrap_or_else(|| "—".into()),
                ),
                (
                    "media.properties.frameRate",
                    ui.fps.map_or_else(|| "—".into(), |v| format!("{v:.2} fps")),
                ),
            ]))
            .child(row([
                ("media.properties.video", codec("video")),
                ("media.properties.audio", codec("audio")),
            ]))
            .child(row([
                (
                    "media.properties.decoder",
                    stats.decoder.clone().unwrap_or_else(|| "—".into()),
                ),
                ("plugins.drops", drops),
            ]));
        #[cfg(any(windows, target_os = "linux"))]
        if height >= 280.
            && let Some(renderer) = &self.renderer
        {
            panel = panel.child(cell("monitor.renderer", renderer.render_path().into()));
        }
        #[cfg(windows)]
        if height >= 280.
            && let Some(renderer) = &self.renderer
        {
            // mpv may reconfigure tracks during a seek. Reserve both lines
            // while the renderer refreshes its color description.
            let source = renderer.source_label();
            panel = panel
                .child(cell(
                    "monitor.color",
                    source.unwrap_or_else(|| "—".into()).into(),
                ))
                .child(cell(
                    "settings.picture.output",
                    renderer.output_label().unwrap_or("—").into(),
                ));
            let memory_rows = self.memory_monitor.as_ref().map_or(0, |m| m.rows.len());
            let count = presentation_row_count(ui, height, memory_rows);
            if count > 0
                && let Some(rows) = renderer.monitor_rows()
            {
                panel = panel.child(
                    div()
                        .border_t_1()
                        .border_color(p.line)
                        .mt_1()
                        .pt_1()
                        .children(rows.iter().take(count).cloned().map(shared_row)),
                );
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeks_keep_the_current_sample_but_switching_streams_does_not() {
        let previous = UiState {
            loaded: true,
            playing: true,
            advancing: true,
            queue_ids: Arc::from([11, 12]),
            queue_index: Some(0),
            ..Default::default()
        };
        let mut state = previous.clone();
        for generation in 1..=12 {
            state.timeline_generation = generation;
            state.advancing = generation % 2 == 0;
            assert!(!stream_changed(&previous, &state));
            #[cfg(windows)]
            assert_eq!(presentation_row_count(&state, 480., 2), 10);
        }
        state.playing = false;
        state.advancing = false;
        #[cfg(windows)]
        assert_eq!(presentation_row_count(&state, 480., 2), 0);
        state.queue_index = Some(1);
        assert!(stream_changed(&previous, &state));
        state.queue_index = Some(0);
        state.software_decode = true;
        assert!(stream_changed(&previous, &state));
    }

    #[test]
    fn bitrate_units_use_decimal_bits_and_preserve_unknowns() {
        assert_eq!(bitrate(None), "—");
        assert_eq!(bitrate(Some(0)), "—");
        assert_eq!(bitrate(Some(999)), "999 b/s");
        assert_eq!(bitrate(Some(128_000)), "128.0 kb/s");
        assert_eq!(bitrate(Some(12_345_678)), "12.35 Mb/s");
    }
}
