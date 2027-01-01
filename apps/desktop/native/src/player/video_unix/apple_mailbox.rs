use super::{Frame, Pixels, Size};
use std::time::{Duration, Instant};

// Absorb a pair of direct frames arriving on opposite sides of a missed
// display tick. Never wait to fill the pair or play out a backlog after a stall.
#[derive(Default)]
pub(super) struct Mailbox {
    latest: Option<(Frame, Instant)>,
    previous: Option<(Frame, Instant)>,
    last_direct: Option<(u64, Size)>,
    pub(super) overwritten: u64,
}

impl Mailbox {
    pub(super) fn before_render(&mut self) {
        // Release the extra lease before requesting another IOSurface. Keep
        // the newest frame even when the request yields no replacement.
        if self.previous.take().is_some() {
            self.overwritten = self.overwritten.saturating_add(1);
        }
    }

    pub(super) fn replace(&mut self, frame: Frame) {
        self.before_render();
        self.previous = match (&self.latest, &frame) {
            (Some((Ok((a, Pixels::Surface(_))), _)), Ok((b, Pixels::Surface(_)))) if a == b => {
                self.latest.take()
            }
            _ => None,
        };
        if self
            .latest
            .replace((frame, Instant::now()))
            .is_some_and(|(v, _)| v.is_ok())
        {
            self.overwritten = self.overwritten.saturating_add(1);
        }
    }

    pub(super) fn take_for(
        &mut self,
        size: Size,
        generation: Option<u64>,
    ) -> (Option<Frame>, bool) {
        // Pause, loading, seek, file switch and resize must start latest-only.
        // A paint with no matching frame cannot establish continuity.
        let current = generation.map(|id| (id, size));
        let continuous = current.is_some() && current == self.last_direct;
        if !continuous {
            self.last_direct = None;
        }
        // About 1.5 refresh periods at 60 Hz, a freshness cap, not a timer.
        const MAX_AGE: Duration = Duration::from_millis(26);
        if let Some((frame, at)) = self.previous.take()
            && continuous
            && matches!(&frame, Ok((rendered, _)) if *rendered == size)
        {
            if at.elapsed() < MAX_AGE {
                return (Some(frame), true);
            }
            // The newer frame superseded this one before pickup. Do not
            // count a discontinuity (seek, pause or resize) as an overwrite.
            self.overwritten = self.overwritten.saturating_add(1);
        }
        let Some((frame, _)) = self.latest.take() else {
            return (None, false);
        };
        self.last_direct = current
            .filter(|_| matches!(&frame, Ok((rendered, Pixels::Surface(_))) if *rendered == size));
        (Some(frame), false)
    }
}

#[test]
#[ignore = "requires Apple GPU and a generated OPENPLAYER_CLIP_SOURCE"]
fn direct_mailbox_preserves_only_fresh_matching_pairs() -> anyhow::Result<()> {
    use crate::player::isolation::{playback, software::SoftwareRenderer};
    let mpv = playback::start()?;
    let (mut renderer, _updates) = SoftwareRenderer::new(mpv.clone())?;
    mpv.set_property("mute", true)?;
    mpv.command("loadfile", &[&std::env::var("OPENPLAYER_CLIP_SOURCE")?])?;
    let size = (640, 360);
    let mut next = || -> anyhow::Result<_> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = mpv.wait_event(0.) {
                event?;
            }
            if let Some(Pixels::Surface(frame)) = renderer.draw_for_window(size.0, size.1)? {
                return Ok(frame);
            }
            anyhow::ensure!(Instant::now() < deadline, "no direct surface");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let (first, second) = (next()?, next()?);
    let pair = || {
        use crate::player::isolation::software::apple::Surface;
        let mut pair = Mailbox {
            last_direct: Some((1, size)),
            ..Mailbox::default()
        };
        pair.replace(Ok((size, Pixels::Surface(Surface(first.0.clone())))));
        pair.before_render();
        pair.replace(Ok((size, Pixels::Surface(Surface(second.0.clone())))));
        pair
    };
    let mut q = pair();
    for (expected, more) in [(&first, true), (&second, false)] {
        let (frame, pending) = q.take_for(size, Some(1));
        let Some(Ok((_, Pixels::Surface(actual)))) = frame else {
            anyhow::bail!("missing direct frame")
        };
        assert!(std::ptr::eq(&*actual.0, &*expected.0));
        assert_eq!(pending, more);
    }
    assert!(matches!(q.take_for(size, Some(1)), (None, false)));
    assert_eq!(q.overwritten, 0);
    for (viewport, generation) in [(size, None), (size, Some(2)), ((320, 180), Some(1))] {
        let mut q = pair();
        q.previous.as_mut().unwrap().1 -= Duration::from_secs(1);
        let (Some(Ok((_, Pixels::Surface(frame)))), false) = q.take_for(viewport, generation)
        else {
            anyhow::bail!("unexpected queued frame across a playback transition")
        };
        assert!(std::ptr::eq(&*frame.0, &*second.0));
        assert_eq!(q.overwritten, 0);
        assert!(matches!(q.take_for(size, Some(1)), (None, false)));
    }
    q = pair();
    q.previous.as_mut().unwrap().1 -= Duration::from_secs(1);
    assert!(matches!(q.take_for(size, Some(1)), (Some(Ok(_)), false)));
    assert_eq!(q.overwritten, 1);
    assert!(matches!(q.take_for(size, Some(1)), (None, false)));
    assert_eq!(q.overwritten, 1);
    q = pair();
    q.before_render();
    assert_eq!(q.overwritten, 1);
    assert!(matches!(q.take_for(size, Some(1)), (Some(Ok(_)), false)));
    q = pair();
    q.replace(Ok((size, Pixels::Memory(Vec::new()))));
    assert!(matches!(
        q.take_for(size, Some(1)),
        (Some(Ok((_, Pixels::Memory(_)))), false)
    ));
    q = pair();
    q.replace(Err(anyhow::anyhow!("render failed")));
    assert!(matches!(q.take_for(size, Some(1)), (Some(Err(_)), false)));
    Ok(())
}
