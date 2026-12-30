//! Bound software scaling cost for high-rate UHD downscales without
//! reducing the output size. The main worker owns the local mpv instance.
use openplayer_backend_mpv::{Mpv, isolated::Change};

#[derive(Default)]
pub(super) struct PlaybackScaler {
    source: Option<(i64, i64)>,
    viewport: (u32, u32),
    downscaling: bool,
}

impl PlaybackScaler {
    pub(super) fn observe(&mut self, mpv: &Mpv, events: &[Change]) {
        // Only inspect the current track on reconfiguration, never per frame.
        let Some(event) = events.iter().rev().find(|e| {
            matches!(
                e,
                Change::Start | Change::End(_) | Change::Loaded | Change::Video | Change::Overflow
            )
        }) else {
            return;
        };
        self.source = match event {
            Change::Start | Change::End(_) => None,
            _ => Self::high_rate_source(mpv),
        };
        self.update(mpv);
    }

    fn high_rate_source(mpv: &Mpv) -> Option<(i64, i64)> {
        let w: i64 = mpv.get_property("video-out-params/w").ok()?;
        let h: i64 = mpv.get_property("video-out-params/h").ok()?;
        if w <= 0 || h <= 0 || w.checked_mul(h)? < 3840 * 2160 {
            return None;
        }
        (openplayer_backend_mpv::frame_rate(mpv)? >= 50.).then_some((w, h))
    }

    pub(super) fn resize(&mut self, mpv: &Mpv, size: (u32, u32)) {
        if size != self.viewport {
            self.viewport = size;
            self.update(mpv);
        }
    }

    fn update(&mut self, mpv: &Mpv) {
        let (w, h) = self.viewport;
        let downscale = self
            .source
            .is_some_and(|(sw, sh)| w > 0 && h > 0 && i64::from(w) < sw && i64::from(h) < sh);
        if downscale != self.downscaling {
            // Bicublin uses cubic luma and linear chroma. Leave sws-fast
            // (chroma precision and rounding) alone in both modes.
            let scaler = if downscale { "bicublin" } else { "lanczos" };
            if let Err(err) = mpv.set_property("sws-scaler", scaler) {
                eprintln!("OpenPlayer: cannot set software scaler {scaler}: {err}");
            } else {
                self.downscaling = downscale;
            }
        }
    }
}
