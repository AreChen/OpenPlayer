//! Ctrl+Shift+P, Wasm tools and MCP share one per-window sample of the playing streams.
use super::*;
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::SubmissionDiagnostics;
mod sampling;
pub(super) use sampling::Observations;

#[cfg(windows)]
mod memory;
#[cfg(windows)]
pub(super) use memory::MemoryMonitor;

const INTERVAL: Duration = Duration::from_millis(800);

pub(super) struct DecodeStats {
    at: Instant,
    generation: u64,
    timeline: u64,
    renderer: Option<&'static str>,
    submissions: Option<SubmissionDiagnostics>,
    #[cfg(unix)]
    ram: [Option<u64>; 2],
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

// Seeking changes both the timeline generation and the advancing flag. Neither
// changes the stream or warrants another set of synchronous mpv property reads.
fn stream_changed(previous: &UiState, state: &UiState) -> bool {
    previous.loaded != state.loaded
        || previous.queue_id() != state.queue_id()
        || previous.software_decode != state.software_decode
        || (!Arc::ptr_eq(&previous.tracks, &state.tracks) && previous.tracks != state.tracks)
}

impl PlayerView {
    pub(super) fn set_monitor(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.monitor != enabled {
            self.monitor = enabled;
            self.observations.scroll.set_offset(Default::default());
            self.sync_sampling(cx);
            cx.notify();
        }
    }

    pub(super) fn monitor_visible(&self) -> bool {
        self.monitor && !self.workspace_expanded() && self.wall_state().is_none()
    }

    pub(super) fn video_monitor_visible(&self) -> bool {
        self.ui.loaded && !self.ui.audio_only && self.monitor_visible()
    }

    // DirectComposition presents plain video independently. Request a UI
    // update at the sample cadence instead of forcing one for every frame.
    pub(super) fn update_monitor(&mut self, state: &UiState) -> bool {
        if stream_changed(&self.ui, state) {
            self.observations.invalidate();
            self.decode_stats = None;
            return self.monitor_visible();
        }
        self.monitor_visible()
            && (self.ui.playing, self.ui.advancing) != (state.playing, state.advancing)
    }

    pub(super) fn monitor_background(&self) -> gpui::Rgba {
        gpui::Rgba {
            a: self.ui.monitor_opacity as f32,
            ..self.palette.playback_panel
        }
    }

    pub(super) fn performance_monitor(&self, window: &Window) -> Div {
        let size = window.viewport_size();
        let width = (f32::from(size.width) - 32.).clamp(0., 436.);
        let height = f32::from(size.height);
        let top = if window.is_fullscreen() { 16. } else { 51. };
        let compact = width < 380. || height < 600.;
        let line = if compact { 16. } else { 18. };
        let p = self.palette;
        let ui = &self.ui;
        let status = if !ui.loaded {
            "monitor.idle"
        } else if !ui.playing {
            "plugins.feedPaused"
        } else if !ui.advancing || self.sampling() {
            "monitor.sampling"
        } else {
            "plugins.feedPlaying"
        };
        let title = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(p.line)
            .pb_1()
            .mb_1()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.accent)
                    .child(ui.label("shortcuts.actions.performanceMonitor")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.muted)
                    .child(ui.label(status)),
            );
        let panel = div()
            .absolute()
            .left(px(16.))
            .top(px(top))
            .w(px(width))
            .rounded(px(11.))
            .border_1()
            .border_color(p.line)
            .map(|panel| {
                crate::player::widgets::chrome_fill(panel, self.monitor_background(), window)
            })
            .p_3()
            .text_color(p.text)
            .text_size(px(if compact { 11. } else { 12. }))
            .line_height(px(line))
            .child(title);
        let Some(stats) = &self.decode_stats else {
            return panel;
        };
        // Keep the title pinned. A short viewport can scroll to every row
        // without changing the player's volume at either end of the list.
        let scroll = self.observations.scroll.clone();
        let body = div()
            .id("monitor-content")
            .max_h(px((height - top - line - 52.).max(0.)))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&scroll)
            .child(self.monitor_rows(stats, width < 352.));
        panel.child(
            div()
                .relative()
                .mr(px(-10.))
                .pr(px(12.))
                .on_scroll({
                    let scroll = scroll.clone();
                    move |_, _, cx| {
                        if scroll.max_offset().y > px(0.) {
                            cx.stop_propagation();
                        }
                    }
                })
                .child(body)
                .child(crate::player::widgets::scrollbar(
                    "monitor-scroll",
                    scroll,
                    p,
                )),
        )
    }

    fn monitor_rows(&self, stats: &DecodeStats, single_column: bool) -> Div {
        let ui = &self.ui;
        let p = self.palette;
        let mut panel = div();
        let cell = |key: &str, value: SharedString| {
            let color = match key {
                "monitor.videoRate" | "monitor.audioRate" => p.accent,
                "monitor.decodeDrops" | "monitor.outputDrops"
                    if &*value != "0" && &*value != "—" =>
                {
                    p.danger
                }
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
            div()
                .when(!single_column, |row| row.flex().gap_4())
                .child(cell(a, av))
                .child(cell(b, bv))
        };
        let row =
            |values: [(&str, String); 2]| shared_row(values.map(|(key, text)| (key, text.into())));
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
        let count = |n: Option<u64>| n.map_or_else(|| "—".to_owned(), |n| n.to_string());
        let delivered = stats.submissions.as_ref();
        let fps = |n: Option<f64>| n.map_or_else(|| "—".into(), |n| format!("{n:.2} fps"));
        let interval = |n: Option<f64>| n.map_or_else(|| "—".into(), |n| format!("{n:.2} ms"));
        panel = panel
            .child(row([
                (
                    "media.properties.decoder",
                    stats.decoder.clone().unwrap_or_else(|| "—".into()),
                ),
                ("monitor.interval95", interval(delivered.map(|s| s.p95_ms))),
            ]))
            .child(row([
                ("media.properties.frameRate", fps(ui.fps)),
                ("monitor.handoff", fps(delivered.map(|s| s.fps))),
            ]))
            .child(row([
                ("monitor.decodeDrops", count(stats.decoder_dropped)),
                ("monitor.outputDrops", count(stats.dropped)),
            ]));
        panel = panel
            .child(cell(
                "monitor.renderer",
                stats.renderer.unwrap_or("—").into(),
            ))
            .child(row([
                (
                    "media.properties.resolution",
                    stats.resolution.clone().unwrap_or_else(|| "—".into()),
                ),
                ("media.properties.video", codec("video")),
            ]))
            .child(row([
                ("monitor.videoRate", bitrate(stats.video_bps)),
                ("monitor.audioRate", bitrate(stats.audio_bps)),
            ]));
        panel = panel.child(row([
            ("monitor.interval99", interval(delivered.map(|s| s.p99_ms))),
            ("monitor.sourceCount", count(delivered.map(|s| s.handoffs))),
        ]));
        #[cfg(windows)]
        {
            panel = panel.child(row([
                (
                    "monitor.generatedCount",
                    count(delivered.and_then(|s| s.generated)),
                ),
                ("monitor.repeats", count(delivered.and_then(|s| s.repeats))),
            ]));
        }
        #[cfg(unix)]
        {
            panel = panel.child(cell(
                "monitor.overwritten",
                count(delivered.and_then(|s| s.overwritten)).into(),
            ));
        }
        let bars = &self.observations.history;
        let scale = bars
            .iter()
            .copied()
            .fold(ui.fps.unwrap_or(1.).max(1.), f64::max);
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(22.))
                .gap_1()
                .child(
                    div()
                        .text_color(p.muted)
                        .truncate()
                        .child(ui.label("monitor.trend")),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(3.))
                        .items_end()
                        .children((0..12).map(|idx| {
                            let value = (idx + bars.len())
                                .checked_sub(12)
                                .and_then(|pos| bars.get(pos));
                            let h = value.map_or(2., |v| (16. * v / scale).clamp(2., 16.) as f32);
                            div()
                                .w(px(7.))
                                .h(px(h))
                                .rounded(px(2.))
                                .bg(if value.is_some() { p.accent } else { p.line })
                        })),
                ),
        );
        #[cfg(unix)]
        {
            let ram = |v: Option<u64>| {
                v.map_or_else(
                    || "—".to_string(),
                    |b| format!("{:.1} MiB", b as f64 / 1048576.),
                )
            };
            panel = panel.child(row([
                ("monitor.hostMemory", ram(stats.ram[0])),
                ("monitor.workerMemory", ram(stats.ram[1])),
            ]));
        }
        #[cfg(windows)]
        if let Some(memory) = &self.memory_monitor {
            panel = panel.children(memory.rows.iter().cloned().map(shared_row));
        }
        #[cfg(windows)]
        if let Some(renderer) = &self.renderer {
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
            // Keep the last completed counters across transient seek stalls.
            // Only an actual pause stops reporting live presentation rates.
            if ui.playing
                && let Some(rows) = renderer.monitor_rows()
            {
                panel = panel.child(
                    div()
                        .border_t_1()
                        .border_color(p.line)
                        .mt_1()
                        .pt_1()
                        .children(rows.iter().cloned().map(shared_row)),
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
        }
        state.playing = false;
        state.advancing = false;
        assert!(!stream_changed(&previous, &state));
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
