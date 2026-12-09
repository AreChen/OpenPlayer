use std::{path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, PathPromptOptions, div, prelude::*, px};
use libmpv2::Mpv;
use openplayer_plugin_sdk::{
    ImageFormat, NativePanel, RecordingAcceleration, RecordingCodec, RecordingEncoding,
    RecordingFormat,
};
use serde_json::{Value, json};

use super::{PlaybackControlPopup, PlayerView};
use crate::player::{
    capture::{recording_encoding_available, save_screenshot},
    theme::icon,
    widgets::{command, icon_button, item_id, text_button, tooltip},
};

impl PlayerView {
    pub(in crate::player::player_view) fn capture_panel_plugin(&self) -> Option<&str> {
        match &self.plugins.playback_control_popup {
            Some(PlaybackControlPopup::Plugin {
                id,
                panel: Some(NativePanel::Capture),
            }) => Some(id),
            _ => None,
        }
    }

    pub(super) fn capture_fields(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let options = self.controller.capture_options();
        let recording = self.controller.recording();
        let finalizing = self.controller.recording_finalizing();
        let directory = options.output_directory().ok();
        let directory_name = directory.as_ref().map_or_else(
            || self.ui.label("plugins.captureDownloads").to_string(),
            |path| path.display().to_string(),
        );
        let screenshot_options = ImageFormat::ALL.into_iter().map(|format| {
            let name = match format {
                ImageFormat::Png => "PNG",
                ImageFormat::Jpeg => "JPEG",
                ImageFormat::Webp => "WebP",
            };
            command(
                text_button(
                    item_id("capture-image", format.extension()),
                    name,
                    palette,
                    format == options.image_format,
                ),
                "captureImageFormat",
                json!(format),
                !self.plugins.screenshot_pending,
                cx,
            )
        });
        let recording_options = RecordingFormat::ALL.into_iter().map(|format| {
            command(
                text_button(
                    item_id("capture-container", format.extension()),
                    format.extension().to_ascii_uppercase(),
                    palette,
                    format == options.recording_format,
                ),
                "captureRecordingFormat",
                json!(format),
                !recording && !finalizing,
                cx,
            )
        });
        let recording_label = if recording {
            "plugins.captureStopRecording"
        } else if finalizing {
            "plugins.captureFinalizing"
        } else {
            "plugins.captureStartRecording"
        };
        let screenshot_label = if self.plugins.screenshot_pending {
            "plugins.captureSavingScreenshot"
        } else {
            "plugins.captureTakeScreenshot"
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(self.ui.label("plugins.captureImageFormat")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(screenshot_options),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(self.ui.label("plugins.captureRecordingFormat")),
            )
            .child(div().flex().flex_wrap().gap_1().children(recording_options))
            .child(self.recording_encoders(!recording && !finalizing, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(command(
                        text_button(
                            "capture-frame",
                            self.ui.label(screenshot_label),
                            palette,
                            false,
                        )
                        .gap_2()
                        .child(icon("camera", palette.accent, 15.)),
                        "captureFrame",
                        Value::Null,
                        self.ui.loaded && !self.ui.audio_only && !self.plugins.screenshot_pending,
                        cx,
                    ))
                    .child(command(
                        text_button(
                            "capture-record",
                            self.ui.label(recording_label),
                            palette,
                            recording,
                        )
                        .gap_2()
                        .child(icon(
                            if recording { "stop" } else { "record" },
                            palette.danger,
                            14.,
                        )),
                        "captureToggleRecording",
                        Value::Null,
                        (self.ui.loaded || recording) && !finalizing,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(self.ui.label("plugins.captureRecordingHelp")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_t_1()
                    .border_color(palette.line)
                    .pt_2()
                    .child(command(
                        tooltip(
                            icon_button("open-capture-directory", "folder", palette, false)
                                .size(px(30.)),
                            self.ui.label("plugins.captureOpenDirectory"),
                            palette,
                        ),
                        "captureOpenDirectory",
                        Value::Null,
                        directory.is_some(),
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .truncate()
                            .child(directory_name),
                    )
                    .child(command(
                        text_button(
                            "choose-capture-directory",
                            self.ui.label("plugins.captureChangeDirectory"),
                            palette,
                            false,
                        ),
                        "captureChooseDirectory",
                        Value::Null,
                        !self.picker_open,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(options.directory.is_some(), |el| {
                        el.child(command(
                            text_button(
                                "default-capture-directory",
                                self.ui.label("plugins.captureUseDownloads"),
                                palette,
                                false,
                            ),
                            "captureUseDownloads",
                            Value::Null,
                            true,
                            cx,
                        ))
                    })
                    .child(command(
                        text_button(
                            "capture-reveal",
                            self.ui.label("plugins.captureReveal"),
                            palette,
                            options.reveal,
                        ),
                        "captureReveal",
                        json!(!options.reveal),
                        true,
                        cx,
                    )),
            )
            .when(recording, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(12.))
                        .text_color(palette.danger)
                        .child(icon("record", palette.danger, 12.))
                        .child(self.ui.label("plugins.captureRecording")),
                )
            })
            .when_some(
                self.plugins.capture_notice.as_ref(),
                |el, (message, is_error)| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(if *is_error {
                                palette.danger
                            } else {
                                palette.accent
                            })
                            .child(message.clone()),
                    )
                },
            )
    }

    fn recording_encoders(&self, unlocked: bool, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let encoding = &self.controller.capture_options().encoding;
        let available = recording_encoding_available();
        let codecs = [
            (
                "original",
                RecordingCodec::Original,
                self.ui.label("plugins.captureOriginalCodec"),
            ),
            ("h264", RecordingCodec::H264, "H.264".into()),
            ("hevc", RecordingCodec::Hevc, "HEVC".into()),
        ];
        let processors = [
            (
                "automatic",
                RecordingAcceleration::Automatic,
                "plugins.captureEncodeAutomatic",
            ),
            (
                "hardware",
                RecordingAcceleration::Hardware,
                "plugins.captureEncodeHardware",
            ),
            (
                "software",
                RecordingAcceleration::Software,
                "plugins.captureEncodeSoftware",
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(self.ui.label("plugins.captureRecordingCodec")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(codecs.into_iter().map(|(id, codec, label)| {
                        command(
                            text_button(
                                item_id("recording-codec", id),
                                label,
                                palette,
                                codec == encoding.codec,
                            ),
                            "captureRecordingCodec",
                            json!(codec),
                            unlocked && (available || codec == RecordingCodec::Original),
                            cx,
                        )
                    })),
            )
            .when(
                available && encoding.codec != RecordingCodec::Original,
                |el| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(self.ui.label("plugins.captureEncodingMode")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(processors.into_iter().map(|(id, mode, label)| {
                                command(
                                    text_button(
                                        item_id("recording-acceleration", id),
                                        self.ui.label(label),
                                        palette,
                                        mode == encoding.acceleration,
                                    ),
                                    "captureRecordingAcceleration",
                                    json!(mode),
                                    unlocked,
                                    cx,
                                )
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .child(self.ui.label("plugins.captureEncodeOnStop")),
                    )
                },
            )
            .when(!available, |el| {
                el.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(self.ui.label("plugins.captureEncodingUnavailable")),
                )
            })
    }

    pub(in crate::player::player_view) fn dispatch_capture_controls(
        &mut self,
        kind: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(plugin) = self.capture_panel_plugin().map(str::to_owned) else {
            return;
        };
        self.plugins.capture_notice = None;
        if let Err(error) = self.handle_capture_control(&plugin, kind, value, cx) {
            self.plugins.capture_notice = Some((format!("{error:#}"), true));
        }
        self.activity(cx);
        self.schedule_samples(cx);
        cx.notify();
    }

    fn handle_capture_control(
        &mut self,
        plugin: &str,
        kind: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut options = self.controller.capture_options().clone();
        let source = self
            .controller
            .plugin_media()
            .map(|(_, source)| source.to_owned());
        match kind {
            "captureFrame" => {
                return self.capture_screenshot(source.as_deref(), options.image_format, cx);
            }
            "captureToggleRecording" if self.controller.recording() => {
                self.controller.stop_capture_recording();
                return Ok(());
            }
            "captureToggleRecording" => {
                return self.start_recording(
                    plugin,
                    source.as_deref(),
                    options.recording_format,
                    options.encoding,
                    cx,
                );
            }
            "captureOpenDirectory" => return self.controller.open_capture_directory(),
            "captureChooseDirectory" => {
                self.choose_capture_directory(plugin.to_owned(), cx);
                return Ok(());
            }
            "captureImageFormat" => options.image_format = serde_json::from_value(value)?,
            "captureRecordingFormat" => options.recording_format = serde_json::from_value(value)?,
            "captureRecordingCodec" => options.encoding.codec = serde_json::from_value(value)?,
            "captureRecordingAcceleration" => {
                options.encoding.acceleration = serde_json::from_value(value)?
            }
            "captureUseDownloads" => options.directory = None,
            "captureReveal" => options.reveal = serde_json::from_value(value)?,
            _ => return Ok(()),
        }
        self.controller.set_capture_options(options)
    }

    fn choose_capture_directory(&mut self, plugin: String, cx: &mut Context<Self>) {
        if self.picker_open {
            return;
        }
        self.picker_open = true;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.ui.label("plugins.captureChangeDirectory")),
        });
        cx.spawn(async move |view, cx| {
            let result = paths.await;
            let _ = view.update(cx, |view, cx| {
                view.picker_open = false;
                if view.capture_panel_plugin() == Some(plugin.as_str()) {
                    let result = match result {
                        Ok(Ok(Some(paths))) => {
                            let mut options = view.controller.capture_options().clone();
                            options.directory = paths.into_iter().next();
                            view.controller.set_capture_options(options)
                        }
                        Ok(Err(error)) => Err(error),
                        _ => Ok(()),
                    };
                    if let Err(error) = result {
                        view.plugins.capture_notice = Some((format!("{error:#}"), true));
                    }
                    view.schedule_samples(cx);
                }
                view.activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn capture_media(&self, source: Option<&str>) -> Result<Arc<Mpv>> {
        let (mpv, active) = self
            .controller
            .plugin_media()
            .with_context(|| self.ui.label("plugins.needsMedia").to_string())?;
        ensure!(
            source == Some(active),
            "{}",
            self.ui.label("plugins.mediaChanged")
        );
        Ok(mpv)
    }

    pub(super) fn capture_screenshot(
        &mut self,
        source: Option<&str>,
        format: ImageFormat,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mpv = self.capture_media(source)?;
        ensure!(
            !self.ui.audio_only,
            "{}",
            self.ui.label("plugins.needsVideo")
        );
        if self.plugins.screenshot_pending {
            return Ok(());
        }
        let source = mpv.get_property::<String>("path")?;
        let directory = self.controller.capture_options().output_directory()?;
        self.plugins.screenshot_pending = true;
        self.plugins.capture_notice = None;
        let task = cx
            .background_executor()
            .spawn(async move { save_screenshot(&mpv, &source, &directory, format) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.plugins.screenshot_pending = false;
                view.report_capture_output(result, false, None, cx);
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    pub(super) fn start_recording(
        &mut self,
        plugin: &str,
        source: Option<&str>,
        format: RecordingFormat,
        encoding: RecordingEncoding,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.capture_media(source)?;
        if encoding.codec != RecordingCodec::Original {
            ensure!(
                !self.ui.audio_only,
                "{}",
                self.ui.label("plugins.needsVideoEncoding")
            );
        }
        let directory = self.controller.capture_options().output_directory()?;
        self.controller
            .start_capture_recording(plugin, format, encoding, &directory)?;
        self.plugins.capture_notice = None;
        self.show_indicator("record", self.ui.label("plugins.captureRecording"), cx);
        self.schedule_samples(cx);
        Ok(())
    }

    pub(in crate::player::player_view) fn report_finished_recording(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if let Some(result) = self.controller.poll_capture_recording() {
            let detail = result.as_ref().ok().and_then(|saved| {
                if let Some(warning) = saved.warning.as_ref() {
                    Some(
                        self.ui
                            .label("plugins.captureEncodingFallback")
                            .replace("{error}", warning),
                    )
                } else {
                    saved.encoder.map(|encoder| {
                        self.ui
                            .label("plugins.captureEncoderUsed")
                            .replace("{encoder}", encoder)
                    })
                }
            });
            self.report_capture_output(result.map(|saved| saved.path), true, detail, cx);
        }
    }

    fn report_capture_output(
        &mut self,
        result: Result<PathBuf>,
        recording: bool,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (mut message, is_error) = match result {
            Ok(path) => {
                if self.controller.capture_options().reveal {
                    cx.reveal_path(&path);
                }
                let key = if recording {
                    "plugins.captureRecordingSaved"
                } else {
                    "plugins.saved"
                };
                (
                    self.ui
                        .label(key)
                        .replace("{path}", &path.display().to_string()),
                    false,
                )
            }
            Err(error) => (format!("{error:#}"), true),
        };
        if let Some(detail) = detail {
            message.push('\n');
            message.push_str(&detail);
        }
        if self.ui.settings.as_deref() == Some("plugins") {
            self.plugins.message = Some(message.clone());
        }
        if self.capture_panel_plugin().is_none() {
            let label = match (recording, is_error) {
                (true, true) => "plugins.captureRecordingFailed",
                (true, false) => "plugins.captureRecordingSavedShort",
                (false, true) => "plugins.captureScreenshotFailed",
                (false, false) => "plugins.captureScreenshotSavedShort",
            };
            self.show_indicator(
                if recording { "record" } else { "camera" },
                self.ui.label(label),
                cx,
            );
        }
        self.plugins.capture_notice = Some((message, is_error));
        cx.notify();
    }
}
