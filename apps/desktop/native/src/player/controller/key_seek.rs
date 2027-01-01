//! Input and timer glue for the common seek policy.
use super::{Controller, Duration, Instant, Result};
pub(super) use openplayer_core::key_seek::KeySeek;
pub(super) use openplayer_media::SeekMode as Mode;

impl Controller {
    pub(in crate::player) fn first_key_sample(&self) -> Option<Duration> {
        self.key_seek
            .and_then(|s| s.first_sample(self.ui.playing, Instant::now()))
    }

    pub(in crate::player) fn key_seek(&mut self, delta: f64, now: Instant) -> Result<bool> {
        if self.ui.audio_only || self.current.as_ref().is_none_or(|m| m.network) {
            self.seek(self.ui.position + delta)?;
            return Ok(false);
        }
        let (next, mode) = KeySeek::next(
            self.key_seek,
            self.ui.position,
            delta,
            self.ui.duration,
            now,
        );
        if self.seek_to(next.target(), mode)? {
            self.key_seek = Some(next);
        }
        Ok(self.key_seek_deadline().is_some())
    }

    pub(in crate::player) fn key_seek_deadline(&self) -> Option<Instant> {
        self.key_seek.and_then(KeySeek::deadline)
    }

    pub(in crate::player) fn finish_key_seek(&mut self) -> Result<()> {
        if let Some(seek) = self.key_seek.take().filter(|s| s.deadline().is_some())
            && self.seek_to(seek.target(), Mode::ContinueExact)?
        {
            self.key_seek = seek.settle(Instant::now());
        }
        Ok(())
    }
}
