use super::VideoRenderer;
use super::{Content, metrics};
use crate::player::isolation::effects::Surface as EnhancementSurface;
use anyhow::{Context, Result, ensure};
use gpui::{Bounds, DevicePixels, Window};
use openplayer_plugin_sdk::FrameGenerationFactor;
use openplayer_video_effects::{
    EnhancementConfig, FrameGenerationResolution, NeuralRenderingParameters, SourcePacing,
};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};

pub(in crate::player) struct EnhancementPlayback {
    pub options: [openplayer_plugin_sdk::native::Settings; 2],
    pub advancing: bool,
    pub capture_clock: Option<std::sync::Arc<openplayer_backend_mpv::Mpv>>,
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
    surface: EnhancementSurface,
    config: EnhancementConfig,
    bounds: Bounds<DevicePixels>,
    generation: Option<u64>,
    timeline_interrupted: bool,
    retry_frame: bool,
    snapshot_requested: bool,
    pacing: SourcePacing,
    last_generated: Option<Instant>,
    applied: [openplayer_plugin_sdk::native::Settings; 2],
    last_drawn_multiplier: Option<FrameGenerationFactor>,
    last_rendered_controls: Option<NeuralRenderingParameters>,
    monitor_refresh: Option<(Instant, Option<u32>)>,
    warmed: bool,
    show_after_present: bool,
    profiling: bool,
    source_frames: u64,
    additional_frames: u64,
}

pub(in crate::player) struct EnhancementInitialization {
    device: ID3D11Device,

    bounds: Bounds<DevicePixels>,
}

impl EnhancementInitialization {
    pub(in crate::player) fn build(&self, config: EnhancementConfig) -> Result<EnhancementSession> {
        let size = self.bounds.size;
        let surface = EnhancementSurface::new(
            &self.device,
            &config,
            [size.width.0 as u32, size.height.0 as u32],
        )
        .context("initialize enhanced video presentation")?;
        let warmed = config
            .frame_generation()
            .is_some_and(|(runtime, _)| runtime.sequence);
        Ok(EnhancementSession {
            surface,
            config,
            bounds: self.bounds,
            generation: None,
            timeline_interrupted: false,
            retry_frame: false,
            snapshot_requested: false,
            pacing: SourcePacing::default(),
            last_generated: None,
            applied: Default::default(),
            last_drawn_multiplier: None,
            last_rendered_controls: None,
            monitor_refresh: None,
            warmed,
            show_after_present: false,
            profiling: false,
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
                "Frame generation session ended: {} source frames, {} additional frames queued",
                self.source_frames, self.additional_frames
            );
        }
    }
}

pub(super) struct Warmup {
    config: EnhancementConfig,
    started: Instant,
    result: std::sync::mpsc::Receiver<Result<EnhancementSession>>,
}

impl VideoRenderer {
    pub(in crate::player) fn capture_enhanced(
        &mut self,
        once: bool,
        max_fps: Option<u32>,
        paused: bool,
    ) -> Result<crate::player::capture::OutputStream> {
        let session = self
            .enhancement
            .as_mut()
            .context("No enhanced video output")?;
        let stream = session.surface.capture_output(once, max_fps)?;
        // Force a redraw for a paused screenshot while retaining cached NR output.
        session.snapshot_requested |= once && paused;
        Ok(stream)
    }

    #[cfg(test)]
    pub(in crate::player) fn subtitle_pixels(&self) -> Result<(usize, usize)> {
        let session = self
            .enhancement
            .as_ref()
            .context("Missing active session")?;
        let layer = self.subtitles.as_ref().context("No subtitle surface")?;
        Ok((
            session.surface.inspect(|texture| {
                super::captions::count_bright(&self.device, &self.immediate, texture)
            })?,
            layer.ink.context("No subtitle frame")?,
        ))
    }

    #[cfg(test)]
    pub(in crate::player) fn bench_effect_counts(&self) -> Option<(bool, bool, u64, u64)> {
        let e = self.enhancement.as_ref()?;
        Some((
            e.config.neural_rendering.is_some(),
            e.config.frame_generation.is_some(),
            e.source_frames,
            e.additional_frames,
        ))
    }

    // The first CUDA tag can stall for hundreds of milliseconds.
    // Give the worker exclusive ownership of the real session and source
    // fence. No D3D11 immediate-context or GPUI calls are made there.
    fn warm_first_pair(&mut self, window: &mut Window, frame_ms: f32) -> Result<()> {
        self.redraw = true;
        let mut session = self.enhancement.take().context("Missing GPU session")?;
        let config = session.config.clone();
        let (sender, result) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("xefg-first-pair".into())
            .spawn(move || {
                let work = (|| {
                    let status = session.surface.present(frame_ms, true, true, true)?;
                    ensure!(
                        status.frame_generation_result >= 0,
                        "Interpolation warmup failed ({})",
                        status.frame_generation_result
                    );
                    session.warmed = true;
                    session.timeline_interrupted = true;
                    session.show_after_present = true;
                    Ok(session)
                })();
                let _ = sender.send(work);
            })
            .context("start Interpolation warmup")?;
        self.warming = Some(Warmup {
            config,
            started: Instant::now(),
            result,
        });
        self.draw(window)?;
        self.retry_requested = true;
        Ok(())
    }

    pub(in crate::player) fn uses_enhancement(&self, config: &EnhancementConfig) -> bool {
        self.enhancement
            .as_ref()
            .is_some_and(|session| session.config.same_runtimes(config))
            || self
                .warming
                .as_ref()
                .is_some_and(|job| job.config.same_runtimes(config))
    }

    pub(in crate::player) fn hold_enhancement_frame(&mut self) -> Result<()> {
        if self.render.updated() {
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
        let bounds = self.output_bounds(window);
        ensure!(
            bounds.size.width.0 > 0 && bounds.size.height.0 > 0,
            "The video viewport is empty"
        );
        Ok(EnhancementInitialization {
            device: self.device.clone(),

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
            .show(window, Content::Enhanced(session.surface.content()?))
            .context("show enhanced video surface")?;
        if let Some((_, factor)) = session.config.frame_generation() {
            eprintln!("Frame generation {}× enabled", factor.multiplier());
        }
        if session.config.neural_rendering().is_some() {
            eprintln!("DLSS NR enabled");
        }
        self.enhancement = Some(session);
        Ok(())
    }

    pub(in crate::player) fn stop_enhancement(&mut self, window: &Window) -> Result<()> {
        // Dropping the receiver discards a late completion after disable,
        // media teardown or device change. The worker retains all resources.
        self.warming = None;
        if self.enhancement.is_none() {
            return Ok(());
        }
        let normal = self.surface.as_ref().context("Missing video surface")?;
        normal
            .show(window, Content::Local(normal.swap_chain.clone()))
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
        if let Some(job) = &self.warming {
            match job.result.try_recv() {
                Ok(result) => {
                    self.warming = None;
                    self.enhancement = Some(result?);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ensure!(
                        job.started.elapsed() < Duration::from_secs(8),
                        "Interpolation warmup timed out"
                    );
                    self.draw(window)?;
                    self.retry_requested = true;
                    return Ok(None);
                }
                Err(_) => anyhow::bail!("Interpolation warmup worker exited"),
            }
        }
        let bounds = self.output_bounds(window);
        let generation = self
            .enhancement
            .as_mut()
            .context("Video enhancement is not active")?;
        if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
            generation.generation = None;
            return Ok(None);
        }
        if generation.profiling != self.metrics.is_some() {
            generation.profiling = self.metrics.is_some();
            generation.surface.profile(generation.profiling);
        }
        let resolution = playback.frame_generation_resolution;
        let resized = generation.surface.resizing()
            || bounds.size != generation.bounds.size
            || resolution != generation.config.frame_generation_resolution;
        let primary = self.surface.as_mut().context("Missing video surface")?;
        primary.position(bounds)?;
        if resized {
            // The effects process owns this swap chain. The host's D3D11
            // immediate context holds no back buffers that need flushing.
            let viewport = [bounds.size.width.0 as u32, bounds.size.height.0 as u32];
            let scale_sequence = playback.advancing
                && resolution == generation.config.frame_generation_resolution
                && generation
                    .config
                    .frame_generation()
                    .is_some_and(|(p, _)| p.sequence);
            let Some(rebuilt) = generation
                .surface
                .resize(viewport, resolution, scale_sequence)?
            else {
                // Feature creation can take hundreds of milliseconds. Use the
                // existing decoder and normal swap chain in the meantime. draw
                // only changes the visible surface after a successful Present.
                if playback.advancing {
                    generation.show_after_present = true;
                    self.draw(window)?;
                }
                self.retry_requested = true;
                return Ok(None);
            };
            generation.config.frame_generation_resolution = resolution;
            if rebuilt {
                // Resize already drained the old presentation queue. Repaint
                // the current frame without another GPU discontinuity barrier.
                generation.generation = None;
                // The CUDA provider lazily prepares each new texture size on
                // its first generated pair, even with an existing session.
                generation.warmed = generation
                    .config
                    .frame_generation()
                    .is_none_or(|(runtime, _)| runtime.sequence);
            }
        }
        generation.bounds = bounds;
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
        // A sequence provider queues an output and presents it on its own
        // thread. Its first submission after reset isn't yet a visible frame.
        // Wait for that batch before reattaching, even when playback pauses.
        let sequence_transition = generation.show_after_present
            && generation
                .config
                .frame_generation()
                .is_some_and(|(runtime, _)| runtime.sequence);
        if sequence_transition && !generation_discontinuity {
            if !generation.surface.prepare()? {
                self.retry_requested = true;
                if playback.advancing {
                    self.draw(window)?;
                }
                return Ok(None);
            }
            primary.show(window, Content::Enhanced(generation.surface.content()?))?;
            generation.show_after_present = false;
        }
        // Complete output generated at the previous cadence before changing vendor timing.
        if generation_discontinuity
            && generation.generation.is_some()
            && !generation.surface.timeline_discontinuity_ready()?
        {
            self.retry_requested = true;
            return Ok(None);
        }
        if generation_discontinuity || nr_rate_changed || factor != generation.last_drawn_multiplier
        {
            generation.retry_frame |= generation.pacing.retrying();
            generation.pacing = SourcePacing::default();
        }
        if let Some(factor) = factor
            && !generation.surface.set_multiplier(factor)?
        {
            self.retry_requested = true;
            return Ok(None);
        }
        let mut timer = self.metrics.as_ref().map(|_| metrics::Frame::new());
        let updated = self.render.updated();
        let reset = generation_discontinuity;
        let changed = generation.applied != playback.options;
        let controls_pending =
            changed || (nr_active && generation.last_rendered_controls != Some(controls));
        if !updated
            && !generation.snapshot_requested
            && !reset
            && !generation.retry_frame
            && !generation.pacing.retrying()
            && (playback.advancing || !controls_pending)
        {
            return Ok(None);
        }

        let info = self.render.next_frame()?;
        if let Some(timer) = &mut timer {
            timer.updated();
        }
        let new_frame = info.new_frame;
        let now = Instant::now();
        let frame_ms = 1000. / input_fps;
        let interval = Duration::from_secs_f32((frame_ms / 1000.).clamp(0.001, 10.));
        let limit = (nr_active && input_fps < source_fps).then_some(interval);
        let factor_changed = factor != generation.last_drawn_multiplier;
        if reset || factor_changed {
            generation.last_generated = None;
        }
        let retrying = generation.pacing.retrying();
        if (retrying || generation.retry_frame)
            && let Some(m) = &mut self.metrics
        {
            m.retry();
        }
        let disposable_update =
            playback.advancing && (updated || retrying) && !reset && !generation.retry_frame;
        if disposable_update
            && !retrying
            && (info.repeat || (limit.is_some() && !generation.pacing.due(now)))
        {
            if info.repeat {
                self.submissions.repeated();
            }
            // Keep displaying the last enhanced frame. Consume the update before libmpv
            // draws RGBA or NR evaluates, and preserve audio and media timing.
            if let Some(m) = &mut self.metrics {
                if info.repeat {
                    m.repeated();
                } else {
                    m.skipped(true);
                }
            }
            self.render.skip_frame()?;
            return Ok(None);
        }
        if !generation.surface.prepare()? {
            if let Some(m) = &mut self.metrics {
                m.blocked(Instant::now());
            }
            generation.pacing.blocked();
            if generation.pacing.defer_once(
                now,
                disposable_update
                    && factor.is_some()
                    && new_frame
                    && !factor_changed
                    && (nr_active
                        || generation
                            .config
                            .frame_generation()
                            .is_some_and(|(provider, _)| provider.sequence)),
            ) {
                // A short presentation backlog often clears before the next source frame.
                // Return to GPUI instead of waiting on the GPU or discarding the frame.
                self.retry_requested = true;
            } else if disposable_update {
                if let Some(m) = &mut self.metrics {
                    m.skipped(false);
                }
                self.render.skip_frame()?;
            } else {
                generation.retry_frame = true;
                self.retry_requested = true;
            }
            let activity = generation.frame_activity(now, true);
            return Ok(Some(
                generation.frame_report(window, factor, input_fps, activity),
            ));
        }
        if let Some(timer) = &mut timer {
            timer.prepared();
        }
        let late = generation.pacing.missed_deadline(now, interval)
            || (factor.is_some()
                && new_frame
                && self.render.frame_lateness(info.target_time) > interval.saturating_mul(2));
        if changed {
            generation.surface.configure(playback.options)?;
            generation.applied = playback.options;
        }
        let controls_changed = generation.surface.set_nr_controls(controls)? || changed;
        let generate = factor.is_some() && playback.advancing && new_frame && !late && !reset;
        let process = reset
            || retrying
            || new_frame
            || info.redraw
            || controls_changed
            || generation.retry_frame;
        let reset_history = reset || factor_changed || controls_changed || late;
        if let Some(timer) = &mut timer {
            timer.drawing();
        }
        let drawn = generation
            .surface
            .stage_input(reset_history, process, &self.render)?;
        if drawn && let Some(timer) = &mut timer {
            timer.drawn();
        }
        if !drawn && updated {
            // A repeat still needs consuming. skip_frame reports its own swap.
            self.render.skip_frame()?;
        }
        // Warmup also submits a real frame to attached recording taps. Read
        // its media timestamp before handing the session to another thread.
        if let Some(mpv) = playback.capture_clock {
            generation
                .surface
                .capture_position(|| mpv.get_property::<f64>("time-pos").ok());
        }
        if generate && !generation.warmed {
            self.render.report_swap();
            self.warm_first_pair(window, frame_ms)?;
            return Ok(None);
        }
        generation.snapshot_requested = false;
        if let Some(timer) = &mut timer {
            timer.presenting();
        }
        let status = generation
            .surface
            .present(frame_ms, reset_history, generate, process)?;
        if new_frame && status.frames_presented > 0 {
            self.submissions.submitted();
            if generate && status.generation_enabled {
                self.submissions
                    .generated(status.frames_presented.saturating_sub(1));
            }
        } else if info.repeat {
            self.submissions.repeated();
        }
        if let (Some(metrics), Some(timer)) = (&mut self.metrics, timer) {
            let (gpu, shared, [width, height]) = generation.surface.timings();
            let mut submission = timer.finish(metrics::Mode {
                path: "enhanced",
                factor: factor.map_or(1, FrameGenerationFactor::multiplier),
                nr_limit: nr_active.then_some(u32::from(controls.max_fps)),
                width,
                height,
            });
            submission.gpu = gpu;
            submission.frame.shared = shared;
            let extra = if generate && status.generation_enabled {
                status.frames_presented.saturating_sub(1)
            } else {
                0
            };
            let (id, stats) = generation.surface.sample();
            metrics.submitted(
                (id, || stats),
                new_frame,
                // A history reset or cache miss also evaluates NR, even
                // when an ordinary rate-limited frame would reuse its result.
                nr_active && drawn,
                extra,
                late,
                submission,
            );
        }
        #[cfg(test)]
        if new_frame {
            if self.benchmark_frames {
                openplayer_renderer::Cadence::record_source_present();
            }
            if let Some(probe) = &mut self.probe_sources {
                probe.record_source_present(true);
            }
        }
        if drawn {
            self.render.report_swap();
        }
        if let Some(cadence) = &mut self.cadence {
            cadence.submitted_sample(generation.surface.sample());
        }
        // Keep the normal path visible through both the reset frame and
        // CUDA warmup so we don't flash back to NR for just one frame.
        let bridging = generation.show_after_present
            && !generation.warmed
            && factor.is_some()
            && playback.advancing;
        if sequence_transition && generation.show_after_present {
            self.retry_requested = true;
        } else if generation.show_after_present && !bridging {
            // Only switch back after drawing the current timeline. The warmup
            // pair may belong to an earlier seek, size or playback position.
            primary.show(window, Content::Enhanced(generation.surface.content()?))?;
            generation.show_after_present = false;
        }
        if generate {
            ensure!(
                status.frame_generation_result >= 0,
                "Provider returned interpolation error {}",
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
        let report = generation.frame_report(window, factor, input_fps, activity);
        if bridging {
            self.redraw = true;
            self.draw(window)?;
        }
        Ok(Some(report))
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
}
