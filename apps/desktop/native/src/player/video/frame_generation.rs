use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use gpui::{Bounds, DevicePixels, Window};
use libmpv2_sys as sys;
use openplayer_plugin_sdk::FrameGenerationFactor;
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};
use windows_sys::Win32::{
    Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
        MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
    },
    Storage::FileSystem::FILE_SHARE_READ,
};

use super::{
    VideoRenderer,
    adapters::{ComputeGpuPreferences, ComputeGpuUnavailable, resolve_effect_adapters},
    device_bounds, mpv_result,
    nr::{NeuralRenderingParameters, VerifiedNrRuntime},
    render_param,
    source_pacing::SourcePacing,
    xefg::{FrameGenerationResolution, XeFgSurface},
};

const CUDA_RUNTIME: [(&str, u64, &str); 2] = [
    (
        "libxess_fg.dll",
        6_684_160,
        "2ae29529f926036708e5908dc5a902f4db05578ae860c4958e39600659a8e415",
    ),
    (
        "libxell.dll",
        415_368,
        "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
    ),
];

pub(in crate::player) struct VerifiedXeFg {
    pub(super) directory: PathBuf,
    // Retain a read-only lease on both verified files through DLL load and playback.
    _libraries: [File; 2],
}

impl VerifiedXeFg {
    pub(in crate::player) fn open(directory: &Path) -> Result<Self> {
        let directory = directory
            .canonicalize()
            .context("CUDA XeMFG runtime folder is missing")?;
        let [fg, latency] = CUDA_RUNTIME;
        let libraries = [
            verify_library(&directory, fg)?,
            verify_library(&directory, latency)?,
        ];
        Ok(Self {
            directory,
            _libraries: libraries,
        })
    }
}

pub(super) fn verify_library(
    directory: &Path,
    (name, bytes, sha256): (&str, u64, &str),
) -> Result<File> {
    let path = directory.join(name);
    ensure!(
        path.canonicalize().as_deref().ok() == Some(path.as_path()),
        "{name} is missing or is a link"
    );
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .with_context(|| format!("Open {name}"))?;
    ensure!(
        file.metadata()?.len() == bytes,
        "{name} has an unexpected size"
    );
    let mut digest = Sha256::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("Read {name}"))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    ensure!(
        hex::encode(digest.finalize()) == sha256,
        "{name} does not match the supported runtime"
    );
    Ok(file)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player) enum VideoEffect {
    FrameGeneration,
    NeuralRendering,
}

impl VideoEffect {
    pub(in crate::player) fn runtime_folder(self) -> &'static str {
        match self {
            Self::FrameGeneration => "xefg",
            Self::NeuralRendering => "dlssnr",
        }
    }

    pub(in crate::player) fn failed(error: &anyhow::Error) -> Option<Self> {
        error
            .downcast_ref::<ComputeGpuUnavailable>()
            .map(|error| error.0)
            .or_else(|| {
                error
                    .is::<super::xefg::NeuralRenderingFailed>()
                    .then_some(Self::NeuralRendering)
            })
    }

    pub(in crate::player) fn queue_stalled(error: &anyhow::Error) -> bool {
        error.is::<super::xefg::EnhancementQueueStalled>()
    }
}

#[derive(Clone, Default)]
pub(in crate::player) struct EnhancementConfig {
    pub frame_generation: Option<(Arc<VerifiedXeFg>, FrameGenerationFactor)>,
    pub frame_generation_resolution: FrameGenerationResolution,
    pub neural_rendering: Option<Arc<VerifiedNrRuntime>>,
    pub gpus: ComputeGpuPreferences,
}

impl EnhancementConfig {
    pub(super) fn frame_generation(&self) -> Option<(&VerifiedXeFg, FrameGenerationFactor)> {
        self.frame_generation
            .as_ref()
            .map(|(runtime, factor)| (runtime.as_ref(), *factor))
    }

    pub(super) fn neural_rendering(&self) -> Option<&Arc<VerifiedNrRuntime>> {
        self.neural_rendering.as_ref()
    }

    pub(in crate::player) fn contains(&self, effect: VideoEffect) -> bool {
        match effect {
            VideoEffect::FrameGeneration => self.frame_generation.is_some(),
            VideoEffect::NeuralRendering => self.neural_rendering.is_some(),
        }
    }
}

impl EnhancementConfig {
    pub(in crate::player) fn same_runtimes(&self, other: &Self) -> bool {
        if self.gpus != other.gpus {
            return false;
        }
        let frame_generation = match (&self.frame_generation, &other.frame_generation) {
            (Some((left, _)), Some((right, _))) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        };
        frame_generation
            && match (&self.neural_rendering, &other.neural_rendering) {
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(in crate::player) struct EnhancementPlayback {
    pub advancing: bool,
    pub generation: u64,
    // Inverting a rounded frame interval can make an equal NR cap appear lower.
    pub source_fps: f32,
    pub multiplier: Option<FrameGenerationFactor>,
    pub frame_generation_resolution: FrameGenerationResolution,
    pub neural_rendering: NeuralRenderingParameters,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player) enum FrameGenerationActivity {
    WarmingUp,
    Generating,
    SourceOnly,
}

#[derive(Clone, Copy)]
pub(in crate::player) enum EnhancementFrame {
    FrameGeneration {
        activity: FrameGenerationActivity,
        input_fps: f32,
        target_fps: f32,
        refresh_hz: Option<u32>,
    },
    NeuralRendering {
        original: bool,
    },
}

pub(in crate::player) struct EnhancementFrames {
    pub frame_generation: Option<EnhancementFrame>,
    pub neural_rendering: Option<EnhancementFrame>,
}

fn generation_frame(
    input_fps: f32,
    factor: FrameGenerationFactor,
    refresh_hz: Option<u32>,
    activity: FrameGenerationActivity,
) -> EnhancementFrame {
    EnhancementFrame::FrameGeneration {
        activity,
        input_fps,
        target_fps: input_fps * factor.multiplier() as f32,
        refresh_hz,
    }
}

pub(in crate::player) struct EnhancementSession {
    surface: XeFgSurface,
    config: EnhancementConfig,
    bounds: Bounds<DevicePixels>,
    generation: Option<u64>,
    timeline_interrupted: bool,
    retry_frame: bool,
    pacing: SourcePacing,
    last_generated: Option<Instant>,
    last_drawn_multiplier: Option<FrameGenerationFactor>,
    last_rendered_controls: Option<NeuralRenderingParameters>,
    monitor_refresh: Option<(Instant, Option<u32>)>,
    source_frames: u64,
    additional_frames: u64,
}

pub(in crate::player) struct EnhancementInitialization {
    device: ID3D11Device,
    immediate: ID3D11DeviceContext,
    hwnd: isize,
    bounds: Bounds<DevicePixels>,
}

impl EnhancementInitialization {
    pub(in crate::player) fn build(&self, config: EnhancementConfig) -> Result<EnhancementSession> {
        let size = self.bounds.size;
        let adapters = resolve_effect_adapters(
            &self.device,
            config.gpus,
            config.frame_generation.is_some(),
            config.neural_rendering.is_some(),
        )?;
        let surface = XeFgSurface::new(
            HWND(self.hwnd as *mut _),
            &self.device,
            &self.immediate,
            &config,
            [size.width.0 as u32, size.height.0 as u32],
            adapters,
        )
        .context("initialize enhanced video presentation")?;
        Ok(EnhancementSession {
            surface,
            config,
            bounds: self.bounds,
            generation: None,
            timeline_interrupted: false,
            retry_frame: false,
            pacing: SourcePacing::default(),
            last_generated: None,
            last_drawn_multiplier: None,
            last_rendered_controls: None,
            monitor_refresh: None,
            source_frames: 0,
            additional_frames: 0,
        })
    }
}

impl EnhancementSession {
    fn monitor_refresh(&mut self, window: &Window) -> Option<u32> {
        let now = Instant::now();
        match self.monitor_refresh {
            Some((last, rate)) if now.duration_since(last) < Duration::from_millis(500) => rate,
            _ => {
                let rate = super::super::hwnd(window)
                    .ok()
                    .and_then(|hwnd| monitor_refresh_hz(HWND(hwnd as *mut _)));
                self.monitor_refresh = Some((now, rate));
                rate
            }
        }
    }

    fn frame_activity(&self, now: Instant, source_only: bool) -> FrameGenerationActivity {
        if self
            .last_generated
            .is_some_and(|last| now.saturating_duration_since(last) <= Duration::from_millis(500))
        {
            FrameGenerationActivity::Generating
        } else if source_only {
            FrameGenerationActivity::SourceOnly
        } else {
            FrameGenerationActivity::WarmingUp
        }
    }

    fn frame_report(
        &mut self,
        window: &Window,
        factor: Option<FrameGenerationFactor>,
        input_fps: f32,
        activity: FrameGenerationActivity,
    ) -> EnhancementFrames {
        EnhancementFrames {
            frame_generation: factor.map(|factor| {
                generation_frame(input_fps, factor, self.monitor_refresh(window), activity)
            }),
            neural_rendering: self.last_rendered_controls.map(|controls| {
                EnhancementFrame::NeuralRendering {
                    original: controls.strength == 0,
                }
            }),
        }
    }
}

fn monitor_refresh_hz(hwnd: HWND) -> Option<u32> {
    let monitor = unsafe { MonitorFromWindow(hwnd.0, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } == 0 {
        return None;
    }
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    (unsafe { EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0
        && mode.dmDisplayFrequency > 1)
        .then_some(mode.dmDisplayFrequency)
}

impl Drop for EnhancementSession {
    fn drop(&mut self) {
        if self.config.frame_generation.is_some() {
            eprintln!(
                "XeMFG session ended: {} source frames, {} additional frames queued",
                self.source_frames, self.additional_frames
            );
        }
    }
}

impl VideoRenderer {
    pub(in crate::player) fn uses_enhancement(&self, config: &EnhancementConfig) -> bool {
        self.enhancement
            .as_ref()
            .is_some_and(|session| session.config.same_runtimes(config))
    }

    pub(in crate::player) fn hold_enhancement_frame(&mut self) -> Result<()> {
        let flags = unsafe { sys::mpv_render_context_update(self.render.raw.as_ptr()) };
        if flags & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME) != 0 {
            self.render.skip_frame()?;
        }
        if let Some(session) = &mut self.enhancement {
            session.timeline_interrupted = true;
        }
        Ok(())
    }

    pub(in crate::player) fn prepare_enhancement(
        &self,
        window: &Window,
    ) -> Result<EnhancementInitialization> {
        let bounds = device_bounds(window);
        ensure!(
            bounds.size.width.0 > 0 && bounds.size.height.0 > 0,
            "The video viewport is empty"
        );
        Ok(EnhancementInitialization {
            device: self.device.clone(),
            immediate: self.immediate.clone(),
            hwnd: super::super::hwnd(window)? as isize,
            bounds,
        })
    }

    pub(in crate::player) fn attach_enhancement(
        &mut self,
        window: &Window,
        session: EnhancementSession,
    ) -> Result<()> {
        let normal = self.surface.as_ref().context("Missing video surface")?;
        normal
            .show(window, session.surface.composition_chain())
            .context("show enhanced video surface")?;
        if let Some((_, factor)) = session.config.frame_generation() {
            eprintln!("CUDA XeMFG {}× enabled", factor.multiplier());
        }
        if session.config.neural_rendering().is_some() {
            eprintln!("DLSS NR enabled");
        }
        self.enhancement = Some(session);
        Ok(())
    }

    pub(in crate::player) fn stop_enhancement(&mut self, window: &Window) -> Result<()> {
        if self.enhancement.is_none() {
            return Ok(());
        }
        let normal = self.surface.as_ref().context("Missing video surface")?;
        normal
            .show(window, &normal.swap_chain)
            .context("restore standard video surface")?;
        self.enhancement = None;
        self.redraw = true;
        Ok(())
    }

    pub(in crate::player) fn draw_enhancement(
        &mut self,
        window: &mut Window,
        playback: EnhancementPlayback,
    ) -> Result<Option<EnhancementFrames>> {
        ensure!(
            playback.source_fps.is_finite() && playback.source_fps > 0.,
            "Video enhancement requires a known source cadence"
        );
        let generation = self
            .enhancement
            .as_mut()
            .context("Video enhancement is not active")?;
        let bounds = device_bounds(window);
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            generation.generation = None;
            return Ok(None);
        }
        let resolution = playback.frame_generation_resolution;
        let resized = bounds != generation.bounds
            || resolution != generation.config.frame_generation_resolution;
        if resized {
            unsafe {
                self.immediate.ClearState();
                self.immediate.Flush();
            }
            let viewport = [bounds.size.width.0 as u32, bounds.size.height.0 as u32];
            if !generation.surface.resize(viewport, resolution)? {
                window.request_animation_frame();
                return Ok(None);
            }
            self.surface
                .as_ref()
                .context("Missing video surface")?
                .portal
                .platform_surface()?
                .set_bounds(bounds)?;
            generation.bounds = bounds;
            generation.config.frame_generation_resolution = resolution;
            generation.timeline_interrupted = true;
        }
        let factor = playback.multiplier;
        let controls = playback.neural_rendering;
        let nr_active = generation.config.neural_rendering().is_some();
        let source_fps = playback.source_fps;
        let input_fps = if nr_active {
            controls.input_fps(source_fps)
        } else {
            source_fps
        };
        let nr_rate_changed = nr_active
            && generation
                .last_rendered_controls
                .is_some_and(|last| last.input_fps(source_fps) != input_fps);
        let generation_rate_changed = factor.is_some() && nr_rate_changed;
        let timeline_changed =
            generation.timeline_interrupted || generation.generation != Some(playback.generation);
        let generation_discontinuity = timeline_changed || generation_rate_changed;
        // Complete output generated at the previous cadence before changing vendor timing.
        if generation_discontinuity
            && generation.generation.is_some()
            && !generation.surface.timeline_discontinuity_ready()?
        {
            window.request_animation_frame();
            return Ok(None);
        }
        let raw = self.render.raw.as_ptr();
        if generation_discontinuity || nr_rate_changed || factor != generation.last_drawn_multiplier
        {
            generation.retry_frame |= generation.pacing.retrying();
            generation.pacing = SourcePacing::default();
        }
        if let Some(factor) = factor
            && !generation.surface.set_multiplier(factor)?
        {
            window.request_animation_frame();
            return Ok(None);
        }
        let updated = unsafe { sys::mpv_render_context_update(raw) }
            & u64::from(sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME)
            != 0;
        let reset = generation_discontinuity;
        let controls_pending = nr_active && generation.last_rendered_controls != Some(controls);
        if !updated
            && !reset
            && !generation.retry_frame
            && !generation.pacing.retrying()
            && (playback.advancing || !controls_pending)
        {
            return Ok(None);
        }

        let mut info = sys::mpv_render_frame_info {
            flags: 0,
            target_time: 0,
        };
        mpv_result(unsafe {
            sys::mpv_render_context_get_info(
                raw,
                render_param(
                    sys::mpv_render_param_type_MPV_RENDER_PARAM_NEXT_FRAME_INFO,
                    &mut info,
                ),
            )
        })?;
        let present = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_PRESENT);
        let redraw = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REDRAW);
        let repeat = u64::from(sys::mpv_render_frame_info_flag_MPV_RENDER_FRAME_INFO_REPEAT);
        let redraw_or_repeat = redraw | repeat;
        let new_frame = info.flags & (present | redraw_or_repeat) == present;
        let now = Instant::now();
        let frame_ms = 1000. / input_fps;
        let interval = Duration::from_secs_f32((frame_ms / 1000.).clamp(0.001, 10.));
        let limit = (nr_active && input_fps < source_fps).then_some(interval);
        let factor_changed = factor != generation.last_drawn_multiplier;
        if reset || factor_changed {
            generation.last_generated = None;
        }
        let retrying = generation.pacing.retrying();
        let disposable_update =
            playback.advancing && (updated || retrying) && !reset && !generation.retry_frame;
        if disposable_update
            && !retrying
            && (info.flags & repeat != 0 || (limit.is_some() && !generation.pacing.due(now)))
        {
            // Keep displaying the last enhanced frame. Consume the update before libmpv
            // draws RGBA or NR evaluates, and preserve audio and media timing.
            self.render.skip_frame()?;
            return Ok(None);
        }
        if !generation.surface.prepare()? {
            generation.pacing.blocked();
            if generation.pacing.defer_once(
                now,
                disposable_update && factor.is_some() && nr_active && new_frame && !factor_changed,
            ) {
                // A short presentation backlog often clears before the next source frame.
                // Return to GPUI instead of waiting on the GPU or discarding the frame.
                window.request_animation_frame();
            } else if disposable_update {
                self.render.skip_frame()?;
            } else {
                generation.retry_frame = true;
                window.request_animation_frame();
            }
            let activity = generation.frame_activity(now, true);
            return Ok(Some(
                generation.frame_report(window, factor, input_fps, activity),
            ));
        }
        let late = generation.pacing.missed_deadline(now, interval)
            || (factor.is_some()
                && new_frame
                && self.render.frame_lateness(info.target_time) > interval.saturating_mul(2));
        let controls_changed = generation.surface.set_nr_controls(controls);
        let generate = factor.is_some() && playback.advancing && new_frame && !late && !reset;
        let process = reset
            || retrying
            || new_frame
            || info.flags & redraw != 0
            || controls_changed
            || generation.retry_frame;
        self.render.draw(generation.surface.input_texture())?;
        let status = generation.surface.present(
            frame_ms,
            reset || factor_changed || controls_changed || late,
            generate,
            process,
        )?;
        unsafe { sys::mpv_render_context_report_swap(raw) };
        if generate {
            ensure!(
                status.frame_generation_result >= 0,
                "XeMFG returned interpolation error {}",
                status.frame_generation_result
            );
            if status.generation_enabled && status.frames_presented > 1 {
                generation.additional_frames +=
                    u64::from(status.frames_presented.saturating_sub(1));
                generation.last_generated = Some(now);
            }
        }
        if process {
            generation.pacing.presented(now, limit);
        }
        generation.generation = Some(playback.generation);
        generation.timeline_interrupted = false;
        generation.retry_frame = false;
        generation.source_frames += u64::from(new_frame);
        generation.last_rendered_controls = nr_active.then_some(controls);
        generation.last_drawn_multiplier = factor;
        let activity = generation.frame_activity(now, late || generate);
        Ok(Some(
            generation.frame_report(window, factor, input_fps, activity),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_interpolation_targets_from_the_source_rate() {
        for (factor, fps) in [
            (FrameGenerationFactor::X2, 60.),
            (FrameGenerationFactor::X4, 120.),
            (FrameGenerationFactor::X6, 180.),
        ] {
            let frame =
                generation_frame(30., factor, Some(60), FrameGenerationActivity::Generating);
            assert!(
                matches!(frame, EnhancementFrame::FrameGeneration { input_fps, target_fps, refresh_hz: Some(60), .. }
                if (input_fps - 30.).abs() < 0.01 && (target_fps - fps).abs() < 0.01)
            );
        }
    }

    #[test]
    fn caps_nr_before_interpolation_without_capping_frame_generation_on_its_own() {
        let limit = NeuralRenderingParameters::default();
        let frame = generation_frame(
            limit.input_fps(30.),
            FrameGenerationFactor::X4,
            Some(60),
            FrameGenerationActivity::Generating,
        );
        assert!(matches!(
            frame,
            EnhancementFrame::FrameGeneration {
                input_fps: 15.,
                target_fps: 60.,
                ..
            }
        ));
        assert_eq!(limit.input_fps(10.), 10.);
        assert_eq!(
            NeuralRenderingParameters {
                max_fps: 0,
                ..limit
            }
            .input_fps(30.),
            30.
        );
    }

    #[test]
    fn rate_limit_maintains_fractional_cadence_and_recovers_after_pressure() {
        let start = Instant::now();
        let interval = Duration::from_millis(50);
        let mut pacing = SourcePacing::default();
        let admitted = (0..240)
            .filter(|i| {
                let now = start + Duration::from_secs_f64(f64::from(*i) / 24.);
                if !pacing.due(now) {
                    return false;
                }
                pacing.presented(now, Some(interval));
                true
            })
            .count();
        assert_eq!(admitted, 200);
        let delayed = start + Duration::from_secs(11);
        pacing.blocked();
        assert!(pacing.missed_deadline(delayed, interval));
        assert!(pacing.due(delayed));
        pacing.presented(delayed, Some(interval));
        assert!(!pacing.missed_deadline(delayed + interval, interval));
        assert!(!pacing.due(delayed + interval / 2));
    }

    #[test]
    fn runtime_verification_rejects_an_equal_length_replacement() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = temp.path().canonicalize()?;
        let path = directory.join("sample.dll");
        std::fs::write(&path, b"trusted")?;
        let digest = hex::encode(Sha256::digest(b"trusted"));
        let lease = verify_library(&directory, ("sample.dll", 7, &digest))?;
        assert!(std::fs::write(&path, b"changed").is_err());
        drop(lease);
        std::fs::write(&path, b"changed")?;
        assert!(verify_library(&directory, ("sample.dll", 7, &digest)).is_err());
        Ok(())
    }
}
