use super::*;
use crate::player::theme::Palette;
use openplayer_plugin_sdk::{
    ExportCodec, ExportFormat, ExportPriority, RecordingAcceleration, TrackSelection, VideoExport,
};

#[derive(Clone, Copy)]
enum Pick {
    Enhanced(bool),
    Preset(ExportFormat),
    Bitrate(Option<u32>),
    Size(Option<u64>),
    Track(bool, TrackSelection),
    Burn(Option<u16>),
    Format(ExportFormat),
    Codec(ExportCodec),
    Width(Option<u32>),
    Rate(Option<u32>),
    Quality(u8),
    Encoder(RecordingAcceleration),
    Priority(ExportPriority),
    Device(Option<u8>),
    Repeat(u16),
    Audio,
    Subtitles,
    Chapters,
}

fn toggle(track: &mut TrackSelection) {
    *track = if *track == TrackSelection::None {
        TrackSelection::All
    } else {
        TrackSelection::None
    }
}

fn preset(format: ExportFormat, current: &VideoExport) -> VideoExport {
    let mut next = VideoExport {
        format,
        enhanced: current.enhanced,
        start_ms: current.start_ms,
        end_ms: current.end_ms,
        priority: current.priority,
        acceleration: current.acceleration,
        nvenc_device: if format.animated() {
            None
        } else {
            current.nvenc_device
        },
        ..Default::default()
    };
    match format {
        ExportFormat::Mkv => {
            next.codec = ExportCodec::Hevc;
            next.quality = 95;
        }
        ExportFormat::Gif | ExportFormat::Webp => {
            next.width = Some(320);
            next.fps = Some(12);
            next.quality = 65;
        }
        _ => {}
    }
    next
}

impl Pick {
    fn update(self, s: &mut VideoExport) {
        match self {
            Self::Enhanced(v) => s.enhanced = v,
            Self::Preset(v) => *s = preset(v, s),
            Self::Bitrate(v) => s.bitrate_kbps = v,
            Self::Size(v) => s.max_bytes = v,
            Self::Track(true, v) => s.audio = v,
            Self::Track(false, v) => {
                s.subtitles = v;
                s.burn_subtitle = None;
            }
            Self::Burn(v) => s.burn_subtitle = v,
            Self::Format(v) => {
                if v.animated() != s.format.animated() {
                    s.max_bytes = None;
                    s.bitrate_kbps = None;
                    s.width = None;
                    s.fps = None;
                    s.nvenc_device = None;
                }
                s.format = v;
            }
            Self::Priority(v) => s.priority = v,
            Self::Device(v) => s.nvenc_device = v,
            Self::Codec(v) => s.codec = v,
            Self::Width(v) => s.width = v,
            Self::Rate(v) => s.fps = v,
            Self::Quality(v) => {
                s.bitrate_kbps = None;
                s.quality = v;
            }
            Self::Encoder(v) => {
                if v == RecordingAcceleration::Software {
                    s.nvenc_device = None;
                }
                s.acceleration = v;
            }
            Self::Repeat(v) => s.loop_count = v,
            Self::Audio => toggle(&mut s.audio),
            Self::Subtitles => {
                s.burn_subtitle = None;
                toggle(&mut s.subtitles)
            }
            Self::Chapters => s.chapters = !s.chapters,
        }
    }
}

pub(super) fn output_summary(s: &VideoExport) -> String {
    let format = s.format.extension().to_ascii_uppercase();
    if s.format.animated() {
        format!(
            "{format} · {} px · {} fps",
            s.width.unwrap_or(480),
            s.fps.unwrap_or(15)
        )
    } else {
        let codec = match s.codec {
            ExportCodec::H264 => "H.264",
            ExportCodec::Hevc => "HEVC",
            ExportCodec::Av1 => "AV1",
        };
        format!("{format} · {codec}")
    }
}

pub(super) fn navigation(
    page: ExportPage,
    count: usize,
    live: bool,
    ui: &UiState,
    palette: Palette,
    cx: &Context<PlayerView>,
) -> Div {
    let tab = |target: ExportPage, key: &'static str| {
        let label = if target == ExportPage::Queue {
            format!("{} · {count}", ui.label(key))
        } else {
            ui.label(key).to_string()
        };
        text_button(key, label, palette, page == target)
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, window, cx| {
                v.focus.focus(window, cx);
                if let Some(s) = v.plugins.view.as_mut() {
                    s.export_page = target;
                    s.notice = None;
                    cx.notify();
                }
            }))
    };
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(tab(ExportPage::Edit, "plugins.exportEdit"))
        .when(!live, |r| {
            r.child(tab(ExportPage::Options, "plugins.exportAdvanced"))
        })
        .child(tab(ExportPage::Queue, "plugins.exportQueue"))
}

pub(super) fn controls(
    s: &VideoExport,
    view: &Session,
    devices: &[(u8, String)],
    ui: &UiState,
    palette: Palette,
    width: f32,
    cx: &Context<PlayerView>,
) -> Div {
    let advanced = view.export_page == ExportPage::Options;
    let tracks = view.editor.as_ref().map(|e| e.tracks());
    let animated = s.format.animated();
    let group = |key: &str| {
        let heading = div()
            .text_color(palette.muted)
            .text_size(px(12.))
            .child(ui.label(key));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(if width >= 930. {
                (width - 80.) / 3.
            } else if width >= 620. {
                (width - 64.) / 2.
            } else {
                (width - 50.).max(120.)
            }))
            .child(heading)
    };
    let row = || div().flex().gap_1().flex_wrap();
    let button = |key: &str, label: String, selected: bool, action: Pick| {
        text_button(item_id(key, &label), label, palette, selected)
            .when(!advanced, |b| b.px_2())
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, _, cx| {
                if let Some(options) = v
                    .plugins
                    .view
                    .as_mut()
                    .and_then(|view| view.export_options.as_mut())
                {
                    action.update(options);
                    v.clear_comparison(cx);
                    cx.notify();
                }
            }))
    };
    let choice = |value: Option<u32>, fallback: u32| {
        value.map_or_else(
            || {
                if animated {
                    fallback.to_string()
                } else {
                    ui.label("plugins.exportSource").to_string()
                }
            },
            |v| v.to_string(),
        )
    };
    let base = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .when(width >= 840., |el| {
            el.flex_row().items_center().justify_between()
        })
        .border_b_1()
        .border_color(palette.line)
        .pb_2()
        .child(
            row()
                .items_center()
                .gap_1()
                .child(button(
                    "export-source",
                    ui.label("plugins.captureOriginal").to_string(),
                    !s.enhanced,
                    Pick::Enhanced(false),
                ))
                .when(cfg!(windows), |el| {
                    el.child(button(
                        "export-source",
                        ui.label("plugins.exportActiveEffects").to_string(),
                        s.enhanced,
                        Pick::Enhanced(true),
                    ))
                })
                .child(
                    div()
                        .when(width < 840., |el| el.flex_1())
                        .when(width >= 840., |el| el.w_2()),
                )
                .child(
                    div()
                        .text_color(palette.muted)
                        .text_size(px(12.))
                        .child(output_summary(s)),
                ),
        )
        .child(
            row().items_center().children(
                [
                    (ExportFormat::Mp4, "plugins.exportUniversal"),
                    (ExportFormat::Mkv, "plugins.exportHigh"),
                    (ExportFormat::Webp, "plugins.exportCompact"),
                    (ExportFormat::Gif, "plugins.exportGif"),
                ]
                .map(|(format, key)| {
                    button(
                        "export-preset",
                        ui.label(key).to_string(),
                        preset(format, s) == *s,
                        Pick::Preset(format),
                    )
                }),
            ),
        );
    if !advanced {
        return base;
    }
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .child(base)
        .child(
            div()
                .flex()
                .gap_3()
                .flex_wrap()
                .child(
                    group("plugins.exportContainer").child(
                        row().children(
                            [
                                (ExportFormat::Mp4, "MP4"),
                                (ExportFormat::Mkv, "MKV"),
                                (ExportFormat::Gif, "GIF"),
                                (ExportFormat::Webp, "WebP"),
                            ]
                            .map(|(v, label)| {
                                button(
                                    "export-format",
                                    label.into(),
                                    s.format == v,
                                    Pick::Format(v),
                                )
                            }),
                        ),
                    ),
                )
                .when(!animated, |el| {
                    el.child(
                        group("plugins.exportCodec").child(
                            row().children(
                                [
                                    (ExportCodec::H264, "H.264"),
                                    (ExportCodec::Hevc, "HEVC"),
                                    (ExportCodec::Av1, "AV1"),
                                ]
                                .map(|(v, label)| {
                                    button(
                                        "export-codec",
                                        label.into(),
                                        s.codec == v,
                                        Pick::Codec(v),
                                    )
                                }),
                            ),
                        ),
                    )
                })
                .child(
                    group("plugins.exportResolution").child(
                        row().children(
                            if animated {
                                [None, Some(320), Some(640), Some(960)]
                            } else {
                                [None, Some(1280), Some(1920), Some(3840)]
                            }
                            .map(|v| {
                                button("export-width", choice(v, 480), s.width == v, Pick::Width(v))
                            }),
                        ),
                    ),
                )
                .child(
                    group("plugins.exportFps").child(
                        row().children(
                            if animated {
                                [None, Some(10), Some(12), Some(24), Some(30)]
                            } else {
                                [None, Some(24), Some(30), Some(60), Some(120)]
                            }
                            .map(|v| {
                                button("export-fps", choice(v, 15), s.fps == v, Pick::Rate(v))
                            }),
                        ),
                    ),
                )
                .child(
                    group("plugins.exportPriority").child(
                        row().children(
                            [
                                (ExportPriority::Playback, "plugins.exportPlayback"),
                                (ExportPriority::Balanced, "plugins.exportBalanced"),
                                (ExportPriority::Export, "plugins.exportFast"),
                            ]
                            .map(|(v, key)| {
                                button(
                                    "export-priority",
                                    ui.label(key).to_string(),
                                    s.priority == v,
                                    Pick::Priority(v),
                                )
                            }),
                        ),
                    ),
                )
                .when(
                    !animated
                        && !devices.is_empty()
                        && s.acceleration != RecordingAcceleration::Software,
                    |el| {
                        el.child(
                            group("plugins.exportDevice").child(
                                row()
                                    .child(button(
                                        "export-device",
                                        ui.label("plugins.captureAuto").to_string(),
                                        s.nvenc_device.is_none(),
                                        Pick::Device(None),
                                    ))
                                    .children(devices.iter().map(|(id, name)| {
                                        button(
                                            "export-device",
                                            name.clone(),
                                            s.nvenc_device == Some(*id),
                                            Pick::Device(Some(*id)),
                                        )
                                    })),
                            ),
                        )
                    },
                )
                .child(
                    group("plugins.exportQuality").child(row().children([45, 65, 80, 95].map(
                        |v| {
                            button(
                                "export-quality",
                                v.to_string(),
                                s.bitrate_kbps.is_none() && s.quality == v,
                                Pick::Quality(v),
                            )
                        },
                    ))),
                )
                .when(tracks.is_some() && !animated, |el| {
                    el.child(group("plugins.exportRate").child(row().children(
                        [None, Some(4), Some(8), Some(16), Some(32)].map(|rate| {
                            let kbps = rate.map(|n| n * 1000);
                            button(
                                "export-rate",
                                rate.map_or_else(
                                    || ui.label("plugins.captureAuto").to_string(),
                                    |n| format!("{n} Mbps"),
                                ),
                                s.bitrate_kbps == kbps,
                                Pick::Bitrate(kbps),
                            )
                        }),
                    )))
                })
                .when(animated, |el| {
                    el.child(group("plugins.exportLimit").child(row().children(
                        [None, Some(2), Some(5), Some(10)].map(|size| {
                            let bytes = size.map(|n: u64| n * 1024 * 1024);
                            button(
                                "export-limit",
                                size.map_or_else(
                                    || ui.label("plugins.exportUnlimited").to_string(),
                                    |n| format!("{n} MiB"),
                                ),
                                s.max_bytes == bytes,
                                Pick::Size(bytes),
                            )
                        }),
                    )))
                    .child(
                        group("plugins.exportRepeat").child(row().children([0, 1, 2, 3].map(
                            |v| {
                                button(
                                    "export-loop",
                                    if v == 0 {
                                        ui.label("plugins.exportInfinite").to_string()
                                    } else {
                                        v.to_string()
                                    },
                                    s.loop_count == v,
                                    Pick::Repeat(v),
                                )
                            },
                        ))),
                    )
                })
                .when(!animated, |el| {
                    el.child(
                        group("plugins.captureEncodingMode").child(
                            row().children(
                                [
                                    (
                                        RecordingAcceleration::Automatic,
                                        "plugins.captureEncodeAutomatic",
                                    ),
                                    (
                                        RecordingAcceleration::Hardware,
                                        "plugins.captureEncodeHardware",
                                    ),
                                    (
                                        RecordingAcceleration::Software,
                                        "plugins.captureEncodeSoftware",
                                    ),
                                ]
                                .map(|(v, label)| {
                                    button(
                                        "export-encoder",
                                        ui.label(label).to_string(),
                                        s.acceleration == v,
                                        Pick::Encoder(v),
                                    )
                                }),
                            ),
                        ),
                    )
                    .child(
                        group("plugins.exportTracks").child(
                            row()
                                .when(tracks.is_none(), |el| {
                                    el.child(button(
                                        "export-audio",
                                        ui.label("plugins.exportAudio").to_string(),
                                        s.audio != TrackSelection::None,
                                        Pick::Audio,
                                    ))
                                    .child(button(
                                        "export-subs",
                                        ui.label("plugins.exportSubs").to_string(),
                                        s.subtitles != TrackSelection::None,
                                        Pick::Subtitles,
                                    ))
                                })
                                .child(button(
                                    "export-chapters",
                                    ui.label("plugins.exportChapter").to_string(),
                                    s.chapters,
                                    Pick::Chapters,
                                )),
                        ),
                    )
                })
                .when_some(tracks, |mut el, tracks| {
                    for (audio, kind, label, key, selected) in [
                        (
                            true,
                            "audio",
                            "plugins.exportAudio",
                            "export-audio",
                            s.audio,
                        ),
                        (
                            false,
                            "sub",
                            "plugins.exportSubs",
                            "export-subs",
                            s.subtitles,
                        ),
                    ] {
                        let mut keep = row().children(
                            [
                                (TrackSelection::All, "plugins.exportKeepAll"),
                                (TrackSelection::None, "plugins.exportNoTrack"),
                            ]
                            .map(|(v, name)| {
                                button(
                                    key,
                                    ui.label(name).to_string(),
                                    selected == v && (audio || s.burn_subtitle.is_none()),
                                    Pick::Track(audio, v),
                                )
                            }),
                        );
                        let mut burn = row().child(button(
                            "export-burn",
                            ui.label("plugins.exportBurnOff").to_string(),
                            s.burn_subtitle.is_none(),
                            Pick::Burn(None),
                        ));
                        let mut any = false;
                        for (n, t) in tracks
                            .iter()
                            .filter(|t| !t.external && t.kind == kind)
                            .take(64)
                            .enumerate()
                        {
                            any = true;
                            let name = format!(
                                "#{} {}",
                                n + 1,
                                t.language
                                    .as_deref()
                                    .or(t.title.as_deref())
                                    .or(t.codec.as_deref())
                                    .unwrap_or("")
                                    .chars()
                                    .take(16)
                                    .collect::<String>()
                            );
                            let index = n as u16;
                            let v = TrackSelection::Index(index);
                            keep = keep.child(button(
                                key,
                                name.clone(),
                                selected == v && (audio || s.burn_subtitle.is_none()),
                                Pick::Track(audio, v),
                            ));
                            if !audio {
                                burn = burn.child(button(
                                    "export-burn",
                                    name,
                                    s.burn_subtitle == Some(index),
                                    Pick::Burn(Some(index)),
                                ));
                            }
                        }
                        if any && !animated {
                            el = el.child(group(label).child(keep));
                        }
                        if !audio && (any || s.burn_subtitle.is_some()) {
                            el = el.child(group("plugins.exportBurn").child(burn));
                        }
                    }
                    el
                }),
        )
        .when(tracks.is_some(), |el| {
            el.child(
                div()
                    .text_color(palette.muted)
                    .text_size(px(12.))
                    .child(ui.label("plugins.exportOrdinals")),
            )
        })
}

use crate::player::player_view::plugins::exports::{Action, Queue, State};

pub(super) fn queue(
    q: &Queue,
    plugin: &str,
    private: bool,
    ui: &UiState,
    palette: Palette,
    cx: &Context<PlayerView>,
) -> Div {
    let heading = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_1()
        .child(ui.label("plugins.exportQueue"))
        .child(
            text_button(
                "export-reveal",
                ui.label("plugins.exportAutoReveal"),
                palette,
                q.reveal,
            )
            .cursor_pointer()
            .on_click(cx.listener(|v, _, _, cx| {
                v.plugins.exports.reveal = !v.plugins.exports.reveal;
                cx.notify();
            })),
        );
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(palette.line)
        .child(heading)
        .when(q.list(plugin, private).next().is_none(), |el| {
            el.child(
                div()
                    .text_color(palette.muted)
                    .child(ui.label("plugins.exportQueueEmpty")),
            )
        })
        .children(
            q.list(plugin, private)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|e| {
                    let id = e.id;
                    let action = |name: &str, action: Action| {
                        let owner = plugin.to_owned();
                        text_button(
                            item_id(name, &id.to_string()),
                            ui.label(name),
                            palette,
                            false,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Err(err) = v.export_action(&owner, id, action, cx)
                                && let Some(view) = &mut v.plugins.view
                            {
                                view.notice = Some(err.to_string());
                                cx.notify();
                            }
                        }))
                    };
                    let label = ui.label(match e.state {
                        State::Waiting => "plugins.exportWaiting",
                        State::Held | State::Paused => "plugins.exportPaused",
                        State::Running => "plugins.exportRunning",
                        State::Cancelling => "plugins.exportCancelling",
                        State::Saved => "plugins.exportSaved",
                        State::Cancelled => "plugins.exportCancelled",
                        State::Failed => "plugins.exportFailed",
                    });
                    let mut actions = div().flex().flex_wrap().gap_1();
                    if matches!(e.state, State::Waiting | State::Held) {
                        actions = actions.child(action("plugins.exportFirst", Action::First));
                    }
                    actions = match e.state {
                        State::Paused | State::Held => {
                            actions.child(action("plugins.resumeJob", Action::Resume))
                        }
                        State::Waiting | State::Running => {
                            actions.child(action("plugins.pauseJob", Action::Pause))
                        }
                        State::Failed => {
                            actions.child(action("plugins.exportRetry", Action::Retry))
                        }
                        _ => actions,
                    };
                    if let Some(path) = e.output.clone() {
                        actions = actions.child(
                            text_button(
                                item_id("export-show", &id.to_string()),
                                ui.label("plugins.exportShow"),
                                palette,
                                false,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                        );
                    }
                    actions = match e.state {
                        State::Failed | State::Saved | State::Cancelled => {
                            actions.child(action("plugins.exportRemove", Action::Remove))
                        }
                        State::Cancelling => actions,
                        _ => actions.child(action("common.cancel", Action::Cancel)),
                    };
                    let pct = e.progress();
                    let eta = e.estimate().map_or(String::new(), |(speed, seconds)| {
                        format!(
                            "  ·  {speed:.1}×  ·  {} {}:{:02}",
                            ui.label("plugins.exportEta"),
                            seconds / 60,
                            seconds % 60
                        )
                    });
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .py_1()
                        .child(div().truncate().child(e.name.clone()))
                        .when_some(e.output.as_ref(), |row, path| {
                            row.child(
                                div()
                                    .text_color(palette.muted)
                                    .text_size(px(12.))
                                    .truncate()
                                    .child(path.display().to_string()),
                            )
                        })
                        .child(
                            div()
                                .text_color(palette.muted)
                                .text_size(px(12.))
                                .child(format!("{label}  {pct}%{eta}")),
                        )
                        .when_some(e.failure.clone(), |el, error| {
                            el.child(div().text_color(palette.muted).child(error))
                        })
                        .when(matches!(e.state, State::Running | State::Paused), |el| {
                            el.child(controls::progress(
                                &format!("export-{id}"),
                                &e.name,
                                pct,
                                palette,
                            ))
                        })
                        .child(actions)
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_presets_preserve_range_and_reset_conflicting_settings() {
        let mut spec = VideoExport {
            start_ms: 1200,
            end_ms: Some(8000),
            nvenc_device: Some(1),
            priority: ExportPriority::Balanced,
            bitrate_kbps: Some(8000),
            ..Default::default()
        };
        Pick::Preset(ExportFormat::Mkv).update(&mut spec);
        assert_eq!(spec.codec, ExportCodec::Hevc);
        assert_eq!(spec.nvenc_device, Some(1));
        assert_eq!(spec.bitrate_kbps, None);
        Pick::Preset(ExportFormat::Webp).update(&mut spec);
        assert_eq!(spec.nvenc_device, None);
        assert_eq!(spec.bounds(9000), Ok((1200, 8000)));
        assert_eq!(spec.priority, ExportPriority::Balanced);
        Pick::Size(Some(1024)).update(&mut spec);
        Pick::Format(ExportFormat::Mp4).update(&mut spec);
        assert_eq!(spec.max_bytes, None);
        Pick::Burn(Some(1)).update(&mut spec);
        Pick::Track(false, TrackSelection::None).update(&mut spec);
        assert_eq!(spec.burn_subtitle, None);
    }
}
