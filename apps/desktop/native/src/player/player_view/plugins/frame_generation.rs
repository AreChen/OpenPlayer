use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, Task, Window, div, prelude::*, px};
use openplayer_backend_mpv::Mpv;
use openplayer_plugin_sdk::FrameGenerationFactor;
use serde_json::{Value, json};

mod providers;
pub(super) use providers::Providers;
use providers::preference_key;

use super::{
    PlayerView, PluginPanel,
    views::controls::{Controls, Form, Target},
};
use crate::player::{
    video::{
        ComputeGpuId, ComputeGpuPreferences, EnhancementConfig, EnhancementFrame,
        EnhancementPlayback, EnhancementSession, FrameGenerationActivity,
        FrameGenerationResolution, NR_FRAME_LIMITS, NeuralRenderingStyle, NeuralRuntimeBusy,
        VerifiedInterpolator, VerifiedNrRuntime, VideoEffect, compute_adapters,
    },
    widgets::{command, icon_button, slider, text_button, tooltip},
};
use openplayer_plugin_sdk::{Component, native::Settings};

const SLOW_ACTIVATION_NOTICE: Duration = Duration::from_secs(8);
const QUEUE_RETRY_INTERVAL: Duration = Duration::from_secs(20);
const NR_RETIRE_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Startup {
    config: EnhancementConfig,
    started: Instant,
    result: Option<Result<EnhancementSession>>,
}

impl Startup {
    fn matches(&self, config: &EnhancementConfig) -> bool {
        self.config.same_runtimes(config)
            && self.config.frame_generation_resolution == config.frame_generation_resolution
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::player::player_view) enum EffectChoice {
    FrameGeneration(FrameGenerationFactor),
    NeuralRendering,
}

impl EffectChoice {
    fn verify(self, directory: &std::path::Path, module: &[u8]) -> Result<EffectRequest> {
        // Only immutable built-in bytes or an explicitly approved content hash can reach this call.
        use openplayer_plugin_sdk::native::{FILTER, INTERPOLATOR};
        match self {
            Self::FrameGeneration(factor) => Ok(EffectRequest::FrameGeneration(
                Arc::new(unsafe {
                    crate::player::isolation::effects::verify(directory, module, INTERPOLATOR)
                }?),
                factor,
            )),
            Self::NeuralRendering => Ok(EffectRequest::NeuralRendering(Arc::new(unsafe {
                crate::player::isolation::effects::verify(directory, module, FILTER)
            }?))),
        }
    }
}

enum EffectRequest {
    FrameGeneration(Arc<VerifiedInterpolator>, FrameGenerationFactor),
    NeuralRendering(Arc<VerifiedNrRuntime>),
}

impl EffectRequest {
    fn choice(&self) -> EffectChoice {
        match self {
            Self::FrameGeneration(_, factor) => EffectChoice::FrameGeneration(*factor),
            Self::NeuralRendering(_) => EffectChoice::NeuralRendering,
        }
    }
}

pub(in crate::player::player_view) struct Panel {
    pub(super) form: Form,
    options: Settings,
    pub(super) plugin: String,
    pub(super) approval: String,
    checking: Option<Task<()>>,
    requested: Option<EffectRequest>,
    frame: Option<EnhancementFrame>,
    compare_original: bool,
    error: Option<EffectError>,
    last_queue_recovery: Option<Instant>,
}

struct EffectError {
    label: &'static str,
    detail: Option<String>,
}

impl Panel {
    fn stop(&mut self) {
        self.checking = None;
        self.requested = None;
        self.frame = None;
        self.compare_original = false;
        self.last_queue_recovery = None;
    }

    fn retry_queue(&mut self, now: Instant) -> bool {
        if self.requested.is_none()
            || self
                .last_queue_recovery
                .is_some_and(|last| now.duration_since(last) < QUEUE_RETRY_INTERVAL)
        {
            return false;
        }
        self.last_queue_recovery = Some(now);
        self.frame = None;
        self.error = None;
        true
    }

    pub(super) fn running(&self) -> bool {
        self.requested.is_some() && self.frame.is_some() && self.error.is_none()
    }

    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }

    pub(super) fn selected(&self) -> Option<EffectChoice> {
        self.requested.as_ref().map(EffectRequest::choice)
    }
}

impl PluginPanel {
    pub(in crate::player::player_view) fn reset_enhancement_support(&mut self) {
        self.enhancement_support = None;
        self.release_ready_session();
        for panel in self
            .frame_generation
            .all_mut()
            .chain(self.neural_rendering.all_mut())
        {
            panel.frame = None;
            if panel
                .error
                .as_ref()
                .is_some_and(|error| error.label == "plugins.enhancementNeedsVideo")
            {
                panel.error = None;
            }
        }
    }

    pub(super) fn providers(&self, effect: VideoEffect) -> &Providers {
        match effect {
            VideoEffect::FrameGeneration => &self.frame_generation,
            VideoEffect::NeuralRendering => &self.neural_rendering,
        }
    }

    pub(super) fn providers_mut(&mut self, effect: VideoEffect) -> &mut Providers {
        match effect {
            VideoEffect::FrameGeneration => &mut self.frame_generation,
            VideoEffect::NeuralRendering => &mut self.neural_rendering,
        }
    }

    pub(super) fn video_effect_panel(&self, effect: VideoEffect) -> Option<&Panel> {
        self.providers(effect).active.as_ref()
    }

    // A finished session can still be waiting for its first draw. Never
    // abandon a pending receiver: it serializes vendor initialization.
    fn release_ready_session(&mut self) {
        self.enhancement_start
            .take_if(|start| start.result.is_some());
    }

    pub(in crate::player::player_view) fn stop_video_effects(&mut self) {
        self.release_ready_session();
        self.frame_generation.rollback = None;
        self.neural_rendering.rollback = None;
        for panel in self
            .frame_generation
            .all_mut()
            .chain(self.neural_rendering.all_mut())
        {
            panel.stop();
            panel.error = None;
        }
    }

    fn enhancement_config(
        &self,
        mut gpus: ComputeGpuPreferences,
        mut resolution: FrameGenerationResolution,
    ) -> Option<EnhancementConfig> {
        let frame_generation = match self
            .frame_generation
            .active
            .as_ref()
            .and_then(|panel| panel.requested.as_ref())
        {
            Some(EffectRequest::FrameGeneration(runtime, factor)) => {
                Some((runtime.clone(), *factor))
            }
            _ => None,
        };
        let neural_rendering = match self
            .neural_rendering
            .active
            .as_ref()
            .and_then(|panel| panel.requested.as_ref())
        {
            Some(EffectRequest::NeuralRendering(runtime)) => Some(runtime.clone()),
            _ => None,
        };
        if frame_generation.is_none() {
            gpus.frame_generation = None;
            resolution = FrameGenerationResolution::default();
        }
        if neural_rendering.is_none() {
            gpus.neural_rendering = None;
        }
        (frame_generation.is_some() || neural_rendering.is_some()).then_some(EnhancementConfig {
            frame_generation,
            interpolation_settings: self
                .frame_generation
                .active
                .as_ref()
                .map_or_default(|p| p.options),
            frame_generation_resolution: resolution,
            neural_rendering,
            gpus,
        })
    }
}

impl PlayerView {
    pub(super) fn open_video_effect(
        &mut self,
        effect: VideoEffect,
        plugin: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.prepare_video_effect(effect, plugin, cx)?;
        self.plugins.expanded_plugin = Some(plugin.to_owned());
        self.send("openPlugins", Value::Null, cx);
        Ok(())
    }

    pub(super) fn prepare_video_effect(
        &mut self,
        effect: VideoEffect,
        plugin: &str,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            cfg!(target_arch = "x86_64"),
            "{}",
            self.ui.label("plugins.enhancementWindows")
        );
        let approval = self
            .plugins
            .registry
            .as_ref()
            .filter(|registry| self.is_plugin_enabled(registry, plugin))
            .and_then(|registry| registry.approval_key(plugin))
            .context("The video enhancement plugin is disabled")?
            .to_owned();
        if self
            .plugins
            .providers(effect)
            .get(plugin)
            .is_none_or(|panel| panel.plugin != plugin || panel.approval != approval)
        {
            let manifest = self
                .plugins
                .registry
                .as_ref()
                .and_then(|r| r.plugin(plugin))
                .context("Missing provider")?;
            let mut saved = self
                .controller
                .plugin_preference(&approval)
                // 2.2 stored these preferences under the bundled provider ID.
                // Only values declared by the newly approved provider are used.
                .or_else(|| self.controller.plugin_preference(plugin))
                .and_then(|s| {
                    serde_json::from_str::<std::collections::BTreeMap<String, String>>(&s).ok()
                })
                .unwrap_or_default();
            // Preserve existing 2.x neural-rendering preferences on first use.
            if plugin == "dev.openplayer.dlssnr" && saved.is_empty() {
                let nr = self.controller.neural_rendering_parameters();
                for (key, value) in [
                    ("strength", nr.strength.to_string()),
                    ("detail", nr.detail.to_string()),
                    ("tone", nr.tone.to_string()),
                    ("skin-detail", nr.skin_detail.to_string()),
                    ("skin-mask", nr.skin_mask.to_string()),
                    ("style", (nr.style as u8).to_string()),
                ] {
                    saved.insert(key.into(), value);
                }
            }
            let mut options = Settings::default();
            let language = crate::player::locale::resolve_language(&self.ui.language);
            let components: Vec<_> = manifest
                .video_settings
                .iter()
                .enumerate()
                .map(|(index, setting)| {
                    let mut control = setting.control_for_locale(language);
                    if let Some(value) = saved.get(&control.id) {
                        control.set_value(value);
                    }
                    options.values[index] = control.slot();
                    options.count += 1;
                    Component::Control(control)
                })
                .collect();
            let mut form = Form::default();
            form.refresh(&components);
            self.plugins.providers_mut(effect).insert(Panel {
                options,
                form,
                plugin: plugin.to_owned(),
                approval,
                checking: None,
                requested: None,
                frame: None,
                compare_original: false,
                error: None,
                last_queue_recovery: None,
            });
        }
        self.plugins.providers_mut(effect).viewed = plugin.to_owned();
        if self.plugins.compute_adapters.is_none() {
            self.refresh_compute_adapters(cx);
        }
        Ok(())
    }

    pub(in crate::player::player_view) fn configure_video_option(
        &mut self,
        effect: VideoEffect,
        id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        let Some(panel) = self.plugins.providers_mut(effect).viewed_mut() else {
            return;
        };
        let Some(manifest) = registry.plugin(&panel.plugin) else {
            return;
        };
        let Some((index, setting)) = manifest
            .video_settings
            .iter()
            .enumerate()
            .find(|(_, s)| s.id == id)
        else {
            return;
        };
        let mut control =
            setting.control_for_locale(crate::player::locale::resolve_language(&self.ui.language));
        if control.set_value(&value).is_none() {
            return;
        }
        panel.options.values[index] = control.slot();
        panel.form.values.insert(id, value);
        panel.form.close_menu();
        panel.compare_original = false;
        if let Ok(data) = serde_json::to_string(&panel.form.values) {
            self.controller
                .save_plugin_preference(&panel.approval, data);
        }
        cx.notify();
    }

    fn video_options(&self, effect: VideoEffect, panel: &Panel, cx: &Context<Self>) -> Div {
        let Some(plugin) = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(&panel.plugin))
        else {
            return div();
        };
        if plugin.video_settings.is_empty() {
            return div();
        }
        let language = crate::player::locale::resolve_language(&self.ui.language);
        let items: Vec<_> = plugin
            .video_settings
            .iter()
            .map(|option| {
                let mut c = option.control_for_locale(language);
                if let Some(value) = panel.form.values.get(&c.id) {
                    c.set_value(value);
                }
                Component::Control(c)
            })
            .collect();
        let mut devices = vec![self.ui.label("settings.picture.auto").to_string()];
        if let Some(Ok(adapters)) = &self.plugins.compute_adapters {
            devices.extend(
                adapters
                    .iter()
                    .enumerate()
                    .map(|(i, d)| format!("{} · {} {}", i + 1, d.name, d.pci)),
            );
        }
        let controls = Controls {
            target: Target::Video(effect),
            style: plugin.settings_ui.as_ref(),
            ui: &self.ui,
            palette: self.palette,
            form: &panel.form,
            busy: false,
            devices: &devices,
            cx,
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(panel.form.visible(&items).filter_map(|item| match item {
                Component::Control(c) => Some(controls.render(c)),
                _ => None,
            }))
    }

    pub(in crate::player::player_view) fn refresh_compute_adapters(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.compute_adapters_scan.is_some() {
            return;
        }
        let scan = cx.background_executor().spawn(async { compute_adapters() });
        self.plugins.compute_adapters_scan = Some(cx.spawn(async move |view, cx| {
            let devices = scan.await.map_err(|error| format!("{error:#}"));
            let _ = view.update(cx, |view, cx| {
                view.plugins.compute_adapters_scan = None;
                view.plugins.compute_adapters = Some(devices);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::player::player_view) fn select_compute_gpu(
        &mut self,
        effect: VideoEffect,
        gpu: Option<ComputeGpuId>,
        cx: &mut Context<Self>,
    ) {
        if gpu.is_some_and(|id| {
            !self
                .plugins
                .compute_adapters
                .as_ref()
                .and_then(|devices| devices.as_ref().ok())
                .is_some_and(|devices| devices.iter().any(|device| device.id == id))
        }) {
            return;
        }
        if self.controller.compute_gpus().selected(effect) == gpu {
            return;
        }
        let Some(panel) = self.plugins.providers_mut(effect).active.as_mut() else {
            self.controller.set_compute_gpu(effect, gpu);
            cx.notify();
            return;
        };
        panel.error = None;
        panel.frame = None;
        panel.last_queue_recovery = None;
        self.plugins.last_enhancement_selection = Some(effect);
        self.controller.set_compute_gpu(effect, gpu);
        cx.notify();
    }

    fn compute_gpu_controls(&self, effect: VideoEffect, cx: &Context<Self>) -> Div {
        let palette = self.palette;
        let ui = &self.ui;
        let selected = self.controller.compute_gpus().selected(effect);
        let runtime = effect.runtime_folder();
        let command_name = match effect {
            VideoEffect::FrameGeneration => "setFrameGenerationGpu",
            VideoEffect::NeuralRendering => "setNeuralRenderingGpu",
        };
        let auto = command(
            text_button(
                format!("{runtime}-gpu-auto"),
                ui.label("plugins.computeGpuAuto"),
                palette,
                selected.is_none(),
            ),
            command_name,
            Value::Null,
            true,
            cx,
        );
        let group = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.muted)
                    .child(ui.label("plugins.computeGpu")),
            )
            .child(div().child(auto));
        let refresh = || {
            command(
                text_button(
                    format!("{runtime}-gpu-refresh"),
                    ui.label("plugins.computeGpuRefresh"),
                    palette,
                    false,
                ),
                "refreshComputeGpus",
                Value::Null,
                self.plugins.compute_adapters_scan.is_none(),
                cx,
            )
        };
        match self.plugins.compute_adapters.as_ref() {
            None => group.child(
                div()
                    .text_sm()
                    .text_color(palette.muted)
                    .child(ui.label("plugins.computeGpuChecking")),
            ),
            Some(Ok(devices)) if !devices.is_empty() => group
                .children(devices.iter().enumerate().map(|(index, gpu)| {
                    let label = if gpu.pci.is_empty() {
                        gpu.name.clone()
                    } else {
                        format!("{} · PCI {}", gpu.name, gpu.pci)
                    };
                    div().child(command(
                        text_button(
                            format!("{runtime}-gpu-{index}"),
                            label,
                            palette,
                            selected == Some(gpu.id),
                        ),
                        command_name,
                        json!(gpu.id),
                        true,
                        cx,
                    ))
                }))
                .when(
                    selected.is_some_and(|id| devices.iter().all(|device| device.id != id)),
                    |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(palette.danger)
                                .child(ui.label("plugins.computeGpuMissing")),
                        )
                        .child(div().child(refresh()))
                    },
                ),
            Some(_) if effect == VideoEffect::FrameGeneration && selected.is_none() => {
                group.child(refresh())
            }
            Some(result) => group
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.muted)
                        .child(ui.label("plugins.computeGpuNone")),
                )
                .when_some(result.as_ref().err(), |el, error| {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(palette.muted)
                            .child(error.clone()),
                    )
                })
                .child(div().child(refresh())),
        }
    }

    pub(in crate::player::player_view) fn showing_original(&self) -> bool {
        self.plugins
            .video_effect_panel(VideoEffect::NeuralRendering)
            .is_some_and(|panel| {
                panel.running()
                    && matches!(
                        panel.frame,
                        Some(EnhancementFrame::NeuralRendering { original: true })
                    )
            })
    }

    pub(super) fn last_provider(
        &self,
        effect: VideoEffect,
    ) -> Option<(String, Option<FrameGenerationFactor>)> {
        serde_json::from_str(&self.controller.plugin_preference(preference_key(effect))?).ok()
    }

    pub(super) fn video_effect_fields(
        &self,
        effect: VideoEffect,
        panel: &Panel,
        cx: &Context<Self>,
    ) -> Div {
        let ui = &self.ui;
        let palette = self.palette;
        let (command_name, off) = match effect {
            VideoEffect::FrameGeneration => ("setFrameGeneration", Value::Null),
            VideoEffect::NeuralRendering => ("setNeuralRendering", Value::Bool(false)),
        };
        let selection = panel.selected();
        let waiting = panel.checking.is_some();
        let starting_slowly = self
            .plugins
            .enhancement_start
            .as_ref()
            .is_some_and(|start| {
                start.result.is_none()
                    && start.config.contains(effect)
                    && start.started.elapsed() >= SLOW_ACTIVATION_NOTICE
            });
        let runtime_folder = effect.runtime_folder();
        let other_active = self
            .plugins
            .video_effect_panel(effect)
            .is_some_and(|other| other.plugin != panel.plugin && other.selected().is_some());
        let toggles = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .when(!other_active || waiting, |row| {
                row.child(command(
                    text_button(
                        format!("{runtime_folder}-off"),
                        ui.label(if waiting {
                            "plugins.enhancementCancel"
                        } else {
                            "plugins.enhancementOff"
                        }),
                        palette,
                        selection.is_none() && !waiting,
                    ),
                    command_name,
                    off,
                    true,
                    cx,
                ))
            });
        let toggles = match effect {
            VideoEffect::FrameGeneration => toggles.children(
                self.plugins
                    .registry
                    .as_ref()
                    .and_then(|r| r.plugin(&panel.plugin))
                    .into_iter()
                    .flat_map(|m| m.interpolation_factors().iter().copied())
                    .map(|factor| {
                        let label = if other_active {
                            format!("{} {}×", ui.label("plugins.switchTo"), factor.multiplier())
                        } else {
                            format!("{}×", factor.multiplier())
                        };
                        command(
                            text_button(
                                format!("frame-generation-{}", factor.multiplier()),
                                label,
                                palette,
                                selection == Some(EffectChoice::FrameGeneration(factor)),
                            ),
                            command_name,
                            json!(factor),
                            !waiting,
                            cx,
                        )
                    }),
            ),
            VideoEffect::NeuralRendering => toggles.child(command(
                text_button(
                    "dlssnr-on",
                    ui.label("plugins.enhancementOn"),
                    palette,
                    selection == Some(EffectChoice::NeuralRendering),
                ),
                command_name,
                Value::Bool(true),
                !waiting,
                cx,
            )),
        };
        let status = if waiting {
            Some(ui.label("plugins.enhancementChecking"))
        } else if selection.is_some() && starting_slowly {
            Some(ui.label("plugins.enhancementStartingSlowly"))
        } else {
            match selection {
                Some(EffectChoice::FrameGeneration(_)) => Some(ui.label(if !ui.advancing {
                    "plugins.xefgPaused"
                } else {
                    match panel.frame {
                        Some(EnhancementFrame::FrameGeneration {
                            activity: FrameGenerationActivity::Generating,
                            ..
                        }) => "plugins.xefgRunning",
                        Some(EnhancementFrame::FrameGeneration {
                            activity: FrameGenerationActivity::SourceOnly,
                            ..
                        }) => "plugins.xefgSourceOnly",
                        _ => "plugins.xefgWaiting",
                    }
                })),
                Some(EffectChoice::NeuralRendering) => Some(ui.label(match panel.frame {
                    Some(EnhancementFrame::NeuralRendering { original: false }) => {
                        "plugins.nrProcessed"
                    }
                    Some(EnhancementFrame::NeuralRendering { original: true }) => {
                        "plugins.nrOriginal"
                    }
                    _ => "plugins.nrWaiting",
                })),
                _ => None,
            }
        };
        let timing = match panel.frame {
            Some(EnhancementFrame::FrameGeneration {
                input_fps,
                target_fps,
                refresh_hz,
                ..
            }) => Some((input_fps, target_fps, refresh_hz)),
            _ => match selection {
                Some(EffectChoice::FrameGeneration(factor)) => ui.fps.map(|fps| {
                    let source = (fps * ui.speed) as f32;
                    let input = if self
                        .plugins
                        .neural_rendering
                        .active
                        .as_ref()
                        .is_some_and(|nr| nr.selected().is_some())
                    {
                        self.controller
                            .neural_rendering_parameters()
                            .input_fps(source)
                    } else {
                        source
                    };
                    (input, input * factor.multiplier() as f32, None)
                }),
                _ => None,
            },
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .child(toggles)
                    .child(command(
                        tooltip(
                            icon_button(
                                format!("{runtime_folder}-runtime-folder"),
                                "folder",
                                palette,
                                false,
                            )
                            .size(px(30.)),
                            ui.label("plugins.enhancementFolder"),
                            palette,
                        ),
                        "openEnhancementRuntime",
                        json!(runtime_folder),
                        true,
                        cx,
                    )),
            )
            .when(effect == VideoEffect::FrameGeneration, |el| {
                el.child(self.frame_generation_resolution_controls(cx))
            })
            .when_some(status, |el, label| {
                el.child(div().text_sm().text_color(palette.muted).child(label))
            })
            .when_some(timing, |el, (source, target, refresh_hz)| {
                let description = ui
                    .label(if panel.frame.is_some() {
                        "plugins.xefgTarget"
                    } else {
                        "plugins.xefgEstimate"
                    })
                    .replace("{source}", &format!("{source:.1}"))
                    .replace("{target}", &format!("{target:.1}"));
                el.child(div().text_sm().text_color(palette.muted).child(description))
                    .when_some(refresh_hz, |el, rate| {
                        el.child(
                            div().text_sm().text_color(palette.muted).child(
                                ui.label("plugins.xefgDisplay")
                                    .replace("{refresh}", &rate.to_string()),
                            ),
                        )
                    })
            })
            .child(self.compute_gpu_controls(effect, cx))
            .when(panel.options.count > 0, |el| {
                el.child(self.video_options(effect, panel, cx))
            })
            .when(effect == VideoEffect::NeuralRendering, |el| {
                el.child(self.neural_rendering_controls(panel, cx))
            })
            .when_some(panel.error.as_ref(), |el, error| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .child(
                            div()
                                .text_color(palette.danger)
                                .child(ui.label(error.label)),
                        )
                        .when_some(error.detail.as_ref(), |el, detail| {
                            el.child(div().text_color(palette.muted).child(detail.clone()))
                        }),
                )
            })
    }

    fn frame_generation_resolution_controls(&self, cx: &Context<Self>) -> Div {
        let selected = self.controller.frame_generation_resolution();
        let palette = self.palette;
        let resolutions = [
            (
                FrameGenerationResolution::Original,
                "original",
                self.ui.label("plugins.xefgOriginalResolution"),
            ),
            (FrameGenerationResolution::P1080, "1080p", "1080p".into()),
            (FrameGenerationResolution::P720, "720p", "720p".into()),
        ];
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.muted)
                    .child(self.ui.label("plugins.xefgResolution")),
            )
            .child(div().flex().flex_wrap().gap_2().children(resolutions.map(
                |(resolution, id, label)| {
                    command(
                        text_button(
                            format!("xefg-resolution-{id}"),
                            label,
                            palette,
                            selected == resolution,
                        ),
                        "setFrameGenerationResolution",
                        json!(resolution),
                        true,
                        cx,
                    )
                },
            )))
    }

    fn neural_rendering_controls(&self, panel: &Panel, cx: &Context<Self>) -> Div {
        let parameters = self.controller.neural_rendering_parameters();
        let ui = &self.ui;
        let palette = self.palette;
        let field = |key, label, value: u8| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(div().w(px(96.)).flex_none().child(ui.label(label)))
                .child(slider(key, f64::from(value), 100., palette, cx))
                .child(
                    div()
                        .w(px(36.))
                        .flex_none()
                        .text_right()
                        .child(format!("{value}%")),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.muted)
                    .child(ui.label("plugins.nrRateLimit")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(NR_FRAME_LIMITS.map(|rate| {
                        let name = if rate == 0 {
                            ui.label("plugins.nrSourceRate").to_string()
                        } else {
                            format!("{rate} fps")
                        };
                        command(
                            text_button(
                                format!("dlssnr-rate-{rate}"),
                                name,
                                palette,
                                parameters.max_fps == rate,
                            ),
                            "setNeuralRenderingRate",
                            json!(rate),
                            true,
                            cx,
                        )
                    })),
            )
            .when(
                panel.options.count == 0
                    && self
                        .plugins
                        .registry
                        .as_ref()
                        .and_then(|r| r.plugin(&panel.plugin))
                        .is_some_and(|p| p.runtime != Some(openplayer_plugin_sdk::Runtime::Native)),
                |el| {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(palette.muted)
                            .child(ui.label("plugins.nrStyle")),
                    )
                    .child(
                        div().flex().flex_wrap().gap_1().children(
                            [
                                (NeuralRenderingStyle::Standard, "plugins.nrStyleStandard"),
                                (NeuralRenderingStyle::Natural, "plugins.nrStyleNatural"),
                                (NeuralRenderingStyle::Cinema, "plugins.nrStyleCinema"),
                            ]
                            .map(|(style, label)| {
                                command(
                                    text_button(
                                        label,
                                        ui.label(label),
                                        palette,
                                        parameters.style == style,
                                    ),
                                    "setNeuralRenderingStyle",
                                    json!(style),
                                    true,
                                    cx,
                                )
                            }),
                        ),
                    )
                    .child(field(
                        "setNeuralRenderingStrength",
                        "plugins.nrStrength",
                        parameters.strength,
                    ))
                    .child(field(
                        "setNeuralRenderingDetail",
                        "plugins.nrDetail",
                        parameters.detail,
                    ))
                    .child(field(
                        "setNeuralRenderingTone",
                        "plugins.nrTone",
                        parameters.tone,
                    ))
                    .child(div().child(command(
                        text_button(
                            "dlssnr-skin-mask",
                            ui.label("plugins.nrSkinMask"),
                            palette,
                            parameters.skin_mask,
                        ),
                        "setNeuralRenderingSkinMask",
                        json!(!parameters.skin_mask),
                        true,
                        cx,
                    )))
                    .when(parameters.skin_mask, |el| {
                        el.child(field(
                            "setNeuralRenderingSkinDetail",
                            "plugins.nrSkinDetail",
                            parameters.skin_detail,
                        ))
                    })
                },
            )
            .when(
                panel.requested.is_some() && (panel.options.count > 0 || parameters.strength > 0),
                |el| {
                    el.child(div().child(command(
                        text_button(
                            "dlssnr-compare",
                            self.ui.label(if panel.compare_original {
                                "plugins.nrShowProcessed"
                            } else {
                                "plugins.nrShowOriginal"
                            }),
                            palette,
                            panel.compare_original,
                        ),
                        "compareNeuralRendering",
                        json!(!panel.compare_original),
                        true,
                        cx,
                    )))
                },
            )
    }

    pub(in crate::player::player_view) fn compare_neural_rendering(&mut self, original: bool) {
        if let Some(panel) = &mut self.plugins.neural_rendering.active
            && panel.requested.is_some()
        {
            panel.compare_original = original;
        }
    }

    pub(in crate::player::player_view) fn update_neural_rendering_controls(
        &mut self,
        kind: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        let mut parameters = self.controller.neural_rendering_parameters();
        match kind {
            "setNeuralRenderingStyle" => {
                let Ok(style) = serde_json::from_value(value) else {
                    return;
                };
                parameters.style = style;
            }
            "setNeuralRenderingRate" => {
                let Ok(rate) = serde_json::from_value(value) else {
                    return;
                };
                parameters.max_fps = rate;
            }
            "setNeuralRenderingSkinMask" => {
                let Some(enabled) = value.as_bool() else {
                    return;
                };
                parameters.skin_mask = enabled;
            }
            _ => {
                let Some(value) = value.as_f64() else { return };
                let percent = value.clamp(0., 100.).round() as u8;
                match kind {
                    "setNeuralRenderingStrength" => parameters.strength = percent,
                    "setNeuralRenderingDetail" => parameters.detail = percent,
                    "setNeuralRenderingTone" => parameters.tone = percent,
                    "setNeuralRenderingSkinDetail" => parameters.skin_detail = percent,
                    _ => return,
                }
            }
        }
        self.controller.set_neural_rendering_parameters(parameters);
        self.compare_neural_rendering(false);
        cx.notify();
    }

    pub(super) fn control_effect(
        &mut self,
        id: &str,
        change: Option<bool>,
        requested: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> Result<Value> {
        let manifest = self
            .plugins
            .registry
            .as_ref()
            .and_then(|r| r.plugin(id))
            .context("Missing video provider")?;
        let (effect, choice) = if manifest
            .permissions
            .contains(&openplayer_plugin_sdk::Permission::NeuralRendering)
        {
            (VideoEffect::NeuralRendering, EffectChoice::NeuralRendering)
        } else {
            let factors = manifest.interpolation_factors();
            let factor = requested
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .or_else(|| {
                    self.controller
                        .plugin_preference(&format!("host:factor:{id}"))
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .filter(|factor| factors.contains(factor))
                })
                .unwrap_or(factors[0]);
            ensure!(
                factors.contains(&factor),
                "Unsupported interpolation multiplier"
            );
            (
                VideoEffect::FrameGeneration,
                EffectChoice::FrameGeneration(factor),
            )
        };
        let current = self.plugins.providers(effect).get(id);
        let runtime = self
            .controller
            .plugin_directory()
            .with_file_name("video-runtimes")
            .join(effect.runtime_folder());
        let installed = runtime_present(id, &runtime);
        let candidate = installed
            && self
                .controller
                .plugin_local_video()
                .is_some_and(|(mpv, _)| supports_enhancement(&mpv, self.ui.fps));
        // A read-only status request must never replace another active provider.
        let Some(enabled) = change else {
            let active = current.is_some_and(Panel::running);
            return Ok(
                json!({"available":candidate && current.is_none_or(|p|p.error.is_none()),"enabled":active}),
            );
        };
        if !enabled && current.is_none_or(|p| p.selected().is_none() && p.checking.is_none()) {
            return Ok(json!({"ok":true}));
        }
        ensure!(
            !enabled || candidate,
            "Requires supported local SDR video, GPU and installed runtime"
        );
        let viewed = self.plugins.providers(effect).viewed.clone();
        self.prepare_video_effect(effect, id, cx)?;
        self.select_video_effect(effect, enabled.then_some(choice), cx);
        self.plugins.providers_mut(effect).viewed = viewed;
        let panel = self
            .plugins
            .providers(effect)
            .get(id)
            .context("Effect not installed")?;
        if enabled && panel.error.is_some() {
            anyhow::bail!("GPU runtime unavailable")
        }
        let active = panel.running();
        if enabled && !active {
            return Ok(json!({"status":"accepted"}));
        }
        Ok(json!({"ok":enabled==active}))
    }

    pub(in crate::player::player_view) fn effect_diagnostics(&self) -> Value {
        let status = |effect| {
            self.plugins.video_effect_panel(effect).map(|p| {
                let state = match p.frame {
                    _ if p.error.is_some() => "failed",
                    _ if p.checking.is_some() => "checking",
                    _ if p.requested.is_none() => "off",
                    Some(EnhancementFrame::NeuralRendering { original: false }) => "processed",
                    Some(EnhancementFrame::NeuralRendering { original: true }) => "original",
                    Some(EnhancementFrame::FrameGeneration {
                        activity: FrameGenerationActivity::Generating,
                        ..
                    }) => "generating",
                    Some(EnhancementFrame::FrameGeneration { .. }) => "sourceOnly",
                    _ => "starting",
                };
                json!({"provider":p.plugin,"factor":p.selected().and_then(EffectChoice::factor),"state":state,"reason":p.error.as_ref().map(|error|error.label)})
            })
        };
        let fg = status(VideoEffect::FrameGeneration);
        let xefg = fg
            .as_ref()
            .filter(|v| v["provider"] == "dev.openplayer.xefg");
        json!({"dlssnr":status(VideoEffect::NeuralRendering),"xefg":xefg,"frameGeneration":fg})
    }

    fn enhancement_runtime(&self, effect: VideoEffect) -> PathBuf {
        let custom = self.plugins.providers(effect).viewed().and_then(|panel| {
            let plugin = self.plugins.registry.as_ref()?.plugin(&panel.plugin)?;
            (plugin.runtime == Some(openplayer_plugin_sdk::Runtime::Native)
                && !matches!(
                    panel.plugin.as_str(),
                    "dev.openplayer.dlssnr" | "dev.openplayer.xefg"
                ))
            .then_some(panel.plugin.as_str())
        });
        self.controller
            .plugin_directory()
            .with_file_name("video-runtimes")
            .join(custom.unwrap_or_else(|| effect.runtime_folder()))
    }

    pub(in crate::player::player_view) fn open_enhancement_runtime(
        &mut self,
        effect: VideoEffect,
        cx: &mut Context<Self>,
    ) {
        let path = self.enhancement_runtime(effect);
        match fs::create_dir_all(&path) {
            Ok(()) => cx.reveal_path(&path),
            Err(error) => {
                if let Some(panel) = self.plugins.providers_mut(effect).viewed_mut() {
                    panel.error = Some(EffectError {
                        label: "plugins.enhancementFolderError",
                        detail: Some(error.to_string()),
                    });
                }
                cx.notify();
            }
        }
    }

    pub(in crate::player::player_view) fn select_video_effect(
        &mut self,
        effect: VideoEffect,
        choice: Option<EffectChoice>,
        cx: &mut Context<Self>,
    ) {
        let directory = self.enhancement_runtime(effect);
        let Some(registry) = self.plugins.registry.clone() else {
            return;
        };
        let Some(current) = self.plugins.providers(effect).viewed() else {
            return;
        };
        if !self.is_plugin_enabled(&registry, &current.plugin)
            || registry.approval_key(&current.plugin) != Some(&current.approval)
        {
            return;
        }
        if let Some(EffectChoice::FrameGeneration(factor)) = choice
            && !registry
                .plugin(&current.plugin)
                .is_some_and(|m| m.interpolation_factors().contains(&factor))
        {
            return;
        }
        let providers = self.plugins.providers_mut(effect);
        let Some(choice) = choice else {
            providers.stop_viewed();
            cx.notify();
            return;
        };
        providers.cancel_other_checks();
        let Some(panel) = providers.viewed_mut() else {
            return;
        };
        panel.error = None;
        if panel.checking.is_some() || panel.selected() == Some(choice) {
            return;
        }
        let Some((mpv, source)) = self
            .controller
            .plugin_local_video()
            .filter(|(mpv, _)| supports_enhancement(mpv, self.ui.fps))
        else {
            panel.error = Some(EffectError {
                label: "plugins.enhancementNeedsVideo",
                detail: None,
            });
            cx.notify();
            return;
        };
        if let Some(EffectRequest::FrameGeneration(runtime, factor)) = &mut panel.requested
            && let EffectChoice::FrameGeneration(selected) = choice
        {
            if !runtime.supports_factor(selected) {
                return;
            }
            *factor = selected;
            panel.frame = None;
            panel.last_queue_recovery = None;
            self.plugins.last_enhancement_selection = Some(effect);
            cx.notify();
            return;
        }
        let source = source.to_owned();
        let approval = panel.approval.clone();
        let id = panel.plugin.clone();
        let Some(module) = registry.native_module(&panel.plugin, &approval) else {
            panel.error = Some(EffectError {
                label: "plugins.enhancementProvider",
                detail: None,
            });
            cx.notify();
            return;
        };
        let verify = cx.background_executor().spawn({
            let plugin = id.clone();
            async move {
                ensure!(
                    runtime_present(&plugin, &directory),
                    "Missing runtime for {plugin}"
                );
                choice.verify(&directory, &module)
            }
        });
        panel.checking = Some(cx.spawn(async move |view, cx| {
            let result = verify.await;
            let _ = view.update(cx, |view, cx| {
                let same_media = view
                    .controller
                    .plugin_local_video()
                    .is_some_and(|(current, path)| Arc::ptr_eq(&mpv, &current) && source == path);
                let providers = view.plugins.providers_mut(effect);
                let Some(panel) = providers.get_mut(&id) else {
                    return;
                };
                if panel.approval != approval {
                    return;
                }
                panel.checking = None;
                let supported=supports_enhancement(&mpv,view.ui.fps);
                #[cfg(test)]
                eprintln!("CADENCE {effect:?} provider verified={} same_media={same_media} supported={supported}",result.is_ok());
                if same_media && supported {
                    match result {
                        Ok(config) => {
                            providers.activate(&id, config);
                            view.plugins.last_enhancement_selection = Some(effect);
                        }
                        Err(error) => {
                            eprintln!("{effect:?} runtime: {error:#}");
                            let key = match effect {
                                VideoEffect::FrameGeneration => "plugins.xefgMissingRuntime",
                                VideoEffect::NeuralRendering => "plugins.nrMissingRuntime",
                            };
                            panel.error = Some(EffectError {
                                label: key,
                                detail: Some(format!("{error:#}")),
                            });
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_frame(&mut self, effect: VideoEffect, frame: Option<EnhancementFrame>) {
        let providers = self.plugins.providers_mut(effect);
        let Some(panel) = providers.active.as_mut() else {
            return;
        };
        let first = panel.frame.is_none() && frame.is_some();
        panel.frame = frame;
        if first && let Some(choice) = panel.selected() {
            let saved = json!([panel.plugin, choice.factor()]).to_string();
            let key = preference_key(effect);
            if self.controller.plugin_preference(key).as_ref() != Some(&saved) {
                self.controller.save_plugin_preference(key, saved);
            }
            if let Some(factor) = choice.factor() {
                let key = format!("host:factor:{}", panel.plugin);
                let value = json!(factor).to_string();
                if self.controller.plugin_preference(&key).as_ref() != Some(&value) {
                    self.controller.save_plugin_preference(&key, value);
                }
            }
            providers.rollback = None;
        }
    }

    pub(in crate::player::player_view) fn draw_video_enhancements(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        let config = self.enhancement_config();
        if config.is_none() || self.renderer.is_none() || !window.visibility().is_visible() {
            self.plugins.release_ready_session();
        }
        let Some(renderer) = &mut self.renderer else {
            return Ok(false);
        };
        let Some(config) = config else {
            renderer.stop_enhancement(window)?;
            return Ok(false);
        };
        if !window.visibility().is_visible() && renderer.uses_enhancement(&config) {
            renderer.hold_enhancement_frame()?;
            return Ok(true);
        }
        let Some(fps) = self.ui.fps.filter(|_| self.ui.loaded && !self.ui.loading) else {
            if renderer.uses_enhancement(&config) {
                renderer.hold_enhancement_frame()?;
                return Ok(true);
            }
            renderer.stop_enhancement(window)?;
            return Ok(false);
        };
        if self.plugins.enhancement_support.is_none() {
            self.plugins.enhancement_support = self
                .controller
                .plugin_local_video()
                .map_or(Some(false), |(mpv, _)| enhancement_format_supported(&mpv));
            if self.plugins.enhancement_support == Some(false) {
                for panel in [
                    &mut self.plugins.frame_generation.active,
                    &mut self.plugins.neural_rendering.active,
                ]
                .into_iter()
                .flatten()
                {
                    if panel.requested.is_some() {
                        panel.error = Some(EffectError {
                            label: "plugins.enhancementNeedsVideo",
                            detail: None,
                        });
                    }
                }
            }
        }
        if self.plugins.enhancement_support.is_none() && renderer.uses_enhancement(&config) {
            renderer.hold_enhancement_frame()?;
            return Ok(true);
        }
        if self.plugins.enhancement_support != Some(true) {
            renderer.stop_enhancement(window)?;
            return Ok(false);
        }
        let primary = if config.frame_generation.is_some() {
            VideoEffect::FrameGeneration
        } else {
            VideoEffect::NeuralRendering
        };
        let mut neural_rendering = self.controller.neural_rendering_parameters();
        if self
            .plugins
            .neural_rendering
            .active
            .as_ref()
            .is_some_and(|p| p.options.count > 0)
        {
            neural_rendering.strength = 100;
        }
        if self
            .plugins
            .neural_rendering
            .active
            .as_ref()
            .is_some_and(|panel| panel.compare_original)
        {
            neural_rendering.strength = 0;
        }
        let playback = EnhancementPlayback {
            options: [
                self.plugins
                    .neural_rendering
                    .active
                    .as_ref()
                    .map_or_default(|p| p.options),
                self.plugins
                    .frame_generation
                    .active
                    .as_ref()
                    .map_or_default(|p| p.options),
            ],
            capture_clock: self
                .controller
                .recording()
                .then(|| self.controller.plugin_media().map(|(mpv, _)| mpv))
                .flatten(),
            generation: self.ui.timeline_generation,
            advancing: self.ui.advancing && window.visibility().is_visible(),
            source_fps: (fps * self.ui.speed) as f32,
            multiplier: config.frame_generation.as_ref().map(|(_, factor)| *factor),
            frame_generation_resolution: config.frame_generation_resolution,
            neural_rendering,
        };
        let (result, failed_effect) = match self.ensure_enhancement(window, &config, cx) {
            Ok(false) => return Ok(false),
            Ok(true) => (
                self.prepare_effect_subtitles(window, cx).and_then(|()| {
                    self.renderer
                        .as_mut()
                        .context("Missing video renderer")?
                        .draw_enhancement(window, playback)
                }),
                primary,
            ),
            Err(error) => (
                Err(error),
                self.plugins
                    .last_enhancement_selection
                    .filter(|effect| config.contains(*effect))
                    .unwrap_or(primary),
            ),
        };
        match result {
            Ok(Some(frames)) => {
                self.confirm_frame(VideoEffect::FrameGeneration, frames.frame_generation);
                self.confirm_frame(VideoEffect::NeuralRendering, frames.neural_rendering);
            }
            Ok(None) => {}
            Err(error) => {
                let failed_effect = VideoEffect::failed(&error).unwrap_or(failed_effect);
                eprintln!("{failed_effect:?}: {error:#}");
                self.renderer
                    .as_mut()
                    .context("Missing video renderer")?
                    .stop_enhancement(window)?;
                let providers = self.plugins.providers_mut(failed_effect);
                if let Some(panel) = providers.active.as_mut() {
                    if VideoEffect::queue_stalled(&error) && panel.retry_queue(Instant::now()) {
                        self.plugins.last_enhancement_selection = Some(failed_effect);
                    } else {
                        panel.stop();
                        panel.error = Some(EffectError {
                            label: "plugins.enhancementFailed",
                            detail: Some(format!("{error:#}")),
                        });
                        providers.restore();
                    }
                }
                if self.enhancement_config().is_some() {
                    window.request_animation_frame();
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(in crate::player::player_view) fn enhancement_config(&self) -> Option<EnhancementConfig> {
        self.plugins.enhancement_config(
            self.controller.compute_gpus(),
            self.controller.frame_generation_resolution(),
        )
    }

    fn ensure_enhancement(
        &mut self,
        window: &Window,
        config: &EnhancementConfig,
        cx: &mut Context<Self>,
    ) -> Result<bool> {
        let renderer = self.renderer.as_mut().context("Missing video renderer")?;
        if renderer.uses_enhancement(config) {
            return Ok(true);
        }
        renderer.stop_enhancement(window)?;
        if !window.visibility().is_visible() {
            return Ok(false);
        }
        let slot = &mut self.plugins.enhancement_start;
        if let Some(start) = slot.take_if(|start| start.result.is_some()) {
            if start.matches(config) {
                renderer
                    .attach_enhancement(window, start.result.context("Missing GPU result")??)?;
                return Ok(true);
            }
        } else if slot.is_some() {
            // Continue regular playback while the driver owns initialization.
            // A busy driver can take far longer than a normal runtime startup.
            return Ok(false);
        }

        #[cfg(test)]
        eprintln!("CADENCE initializing GPU session");
        let initialize = renderer.prepare_enhancement(window)?;
        let generation = self.controller.media_generation();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let config = config.clone();
        let request = config.clone();
        // Keep libmpv and the window responsive while the vendor opens its graphics context.
        thread::Builder::new()
            .name("openplayer-video-effects".into())
            .spawn(move || {
                let started = Instant::now();
                loop {
                    let result = initialize.build(request.clone());
                    if result
                        .as_ref()
                        .is_err_and(|error| error.is::<NeuralRuntimeBusy>())
                        && started.elapsed() < NR_RETIRE_TIMEOUT
                    {
                        thread::sleep(Duration::from_millis(30));
                        continue;
                    }
                    let _ = sender.send(result);
                    break;
                }
            })
            .context("start GPU initialization")?;
        *slot = Some(Startup {
            config,
            started: Instant::now(),
            result: None,
        });
        for panel in [
            &mut self.plugins.frame_generation.active,
            &mut self.plugins.neural_rendering.active,
        ]
        .into_iter()
        .flatten()
        {
            panel.frame = None;
        }
        cx.spawn(async move |view, cx| {
            let result = receiver
                .await
                .context("The GPU initialization worker exited")
                .and_then(|result| result);
            let _ = view.update(cx, |view, cx| {
                let still_selected = (view.controller.media_generation() == generation
                    && view.renderer.is_some()
                    && view.ui.loaded
                    && !view.ui.audio_only
                    && view.plugins.enhancement_support == Some(true))
                .then(|| view.enhancement_config())
                .flatten();
                let slot = &mut view.plugins.enhancement_start;
                if slot.as_ref().is_some_and(|start| {
                    still_selected
                        .as_ref()
                        .is_some_and(|selected| start.matches(selected))
                }) {
                    if let Some(start) = slot {
                        start.result = Some(result);
                    }
                } else {
                    *slot = None;
                    cx.background_executor()
                        .spawn(async move {
                            drop(result);
                        })
                        .detach();
                }
                cx.notify();
            });
        })
        .detach();
        let timer = cx.background_executor().timer(SLOW_ACTIVATION_NOTICE);
        cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |_, cx| cx.notify());
        })
        .detach();
        Ok(false)
    }
}

// Check cheap prerequisites before replacing a working session. The native
// provider still validates the actual libraries when creating its GPU context.
fn runtime_present(id: &str, directory: &std::path::Path) -> bool {
    match id {
        "dev.openplayer.xefg" => {
            directory.join("libxess_fg.dll").is_file() && directory.join("libxell.dll").is_file()
        }
        "dev.openplayer.dlssnr" => directory.join("nvngx_dlssnr.dll").is_file(),
        _ => true,
    }
}

fn supports_enhancement(mpv: &Mpv, fps: Option<f64>) -> bool {
    fps.is_some_and(|fps| fps.is_finite() && fps > 0.)
        && enhancement_format_supported(mpv) == Some(true)
}

pub(in crate::player::player_view) fn enhancement_format_supported(mpv: &Mpv) -> Option<bool> {
    if !mpv.get_property::<bool>("seekable").ok()? {
        return Some(false);
    }
    let gamma = mpv.get_property::<String>("video-out-params/gamma").ok()?;
    let source = mpv.get_property::<String>("video-params/gamma").ok();
    let format = mpv
        .get_property::<String>("video-params/pixelformat")
        .ok()?;
    let format = mpv
        .get_property::<String>("video-params/hw-pixelformat")
        .ok()
        .filter(|hw| !hw.is_empty() && hw != "unknown")
        .unwrap_or(format);
    let depth = mpv.get_property::<i64>("video-params/plane-depth").ok();
    Some(supported_sdr(&gamma, source.as_deref(), &format, depth))
}

// The shared texture is RGBA8. Check the source before libmpv's output conversion.
fn supported_sdr(gamma: &str, source: Option<&str>, format: &str, depth: Option<i64>) -> bool {
    matches!(
        gamma,
        "srgb" | "bt.1886" | "bt.709" | "gamma2.2" | "gamma2.4"
    ) && !matches!(
        source,
        Some("pq" | "hlg" | "st2084" | "smpte2084" | "arib-std-b67")
    ) && depth.is_none_or(|bits| bits <= 8)
        && ![
            "p9", "p10", "p12", "p14", "p16", "010", "012", "016", "rgb48", "rgba64", "rgb30",
            "rgb10", "y210", "y212", "y216", "f16", "f32",
        ]
        .iter()
        .any(|pattern| format.contains(pattern))
}

#[test]
fn enhanced_output_rejects_hdr_and_high_bit_depth_sources() {
    assert!(supported_sdr("bt.1886", None, "yuv420p", None));
    assert!(supported_sdr("srgb", None, "nv12", Some(8)));
    for format in ["yuv420p10le", "p010", "gbrp12le", "p016le"] {
        assert!(!supported_sdr("bt.1886", None, format, None));
    }
    assert!(!supported_sdr("srgb", Some("pq"), "d3d11", Some(8)));
    assert!(!supported_sdr("hlg", None, "nv12", None));
    assert!(!supported_sdr("srgb", None, "d3d11", Some(10)));
}
