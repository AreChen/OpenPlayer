//! Opt-in Windows integration checks for real pointer events and D3D11 playback.
use super::*;

pub(in crate::player::player_view) async fn run(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use gpui::{MouseMoveEvent, PlatformInput};
    let executor = cx.background_executor().clone();
    let wait = |ms| executor.timer(Duration::from_millis(ms));
    let main = window.update(cx, |v, w, cx| {
        if v.ui.playing {
            v.playback(PlaybackCommand::TogglePlayback, cx);
        }
        // Keep the transport mounted on an inactive test window.
        v.seek_preview = Some(v.ui.position);
        v.activity(cx);
        cx.notify();
        w.window_handle()
    })?;
    wait(520).await;
    let pointer = |cx: &mut gpui::AsyncApp, position| {
        main.update(cx, |_, w, cx| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
        })
    };
    let (center, before) = window.update(cx, |v, w, _| {
        let size = w.viewport_size();
        let compact = v.playback_toolbar_layout(size.width).compact;
        (
            point(
                size.width / 2.,
                size.height - px(if compact { 71. } else { 89. }),
            ),
            v.ui.position,
        )
    })?;
    let entered = Instant::now();
    pointer(cx, center)?;
    while !window.update(cx, |v, _, _| {
        v.filmstrip
            .as_ref()
            .is_some_and(|s| s.draft.is_some() || !s.frames.is_empty())
    })? {
        anyhow::ensure!(
            entered.elapsed() < Duration::from_secs(3),
            "rail missed at {center:?}"
        );
        wait(6).await;
    }
    eprintln!("preview from pointer entry {:?}", entered.elapsed());
    let sweep = window.update(cx, |v, _, _| {
        (f32::from(v.filmstrip.as_ref().unwrap().track.size.width) * 0.25).min(225.)
    })?;
    for i in 0..14 {
        pointer(
            cx,
            point(
                center.x - px(sweep * (225. - i as f32 * 16.) / 225.),
                center.y,
            ),
        )?;
        wait(12).await;
    }
    let start = Instant::now();
    let (rail, above) = loop {
        if let Some(points) = window.update(cx, |v, _, _| {
            let strip = v.filmstrip.as_ref()?;
            assert!(!strip.expanded);
            strip.cached(strip.samples.ms[strip.samples.focus])?;
            Some((
                point(px(strip.anchor), center.y),
                point(px(strip.anchor), strip.track.top() - px(25.)),
            ))
        })? {
            break points;
        }
        anyhow::ensure!(
            window.update(cx, |v, _, _| v.filmstrip.is_some())?,
            "hover dismissed during sweep"
        );
        anyhow::ensure!(start.elapsed() < Duration::from_secs(4), "missing center");
        wait(6).await;
    };
    eprintln!("preview after sweep exact center {:?}", start.elapsed());
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(125) {
        if window.update(cx, |v, _, _| {
            let s = v.filmstrip.as_ref().unwrap();
            s.samples.ms.iter().all(|ms| s.cached(*ms).is_some())
        })? {
            eprintln!("preview sweep to complete strip {:?}", start.elapsed());
            break;
        }
        wait(6).await;
    }
    wait(125_u64.saturating_sub(settle.elapsed().as_millis() as u64)).await;
    let center_id = window.update(cx, |v, _, _| {
        let strip = v.filmstrip.as_ref().unwrap();
        assert!(!strip.expanded);
        assert!(strip.area.size.width <= px(130.));
        let ms = strip.samples.ms[strip.samples.focus];
        let ready = strip
            .samples
            .ms
            .iter()
            .filter(|&&t| t != ms && strip.cached(t).is_some())
            .count();
        eprintln!("preview preloaded {ready} neighbors before entry");
        assert!(ready > 0);
        strip.cached(ms).unwrap().clone()
    })?;
    pointer(cx, point(rail.x, above.y + px(21.)))?;
    window.update(cx, |v, _, _| {
        assert!(
            !v.filmstrip.as_ref().unwrap().expanded,
            "bridge expanded the strip"
        );
    })?;
    let expanded = Instant::now();
    pointer(cx, above)?;
    let mut first = None;
    loop {
        let count = window.update(cx, |v, _, _| {
            let strip = v.filmstrip.as_ref().unwrap();
            assert!(strip.expanded, "pointer missed central preview");
            assert!(Arc::ptr_eq(
                strip.cached(strip.samples.ms[strip.samples.focus]).unwrap(),
                &center_id
            ));
            strip
                .samples
                .ms
                .iter()
                .filter(|ms| strip.cached(**ms).is_some())
                .count()
        })?;
        if count > 1 {
            first.get_or_insert(expanded.elapsed());
        }
        if count == COUNT {
            break;
        }
        anyhow::ensure!(
            expanded.elapsed() < Duration::from_secs(5),
            "missing neighbors"
        );
        wait(6).await;
    }
    eprintln!(
        "preview expansion first neighbor {first:?}, all {:?}",
        expanded.elapsed()
    );
    let thumbnails = window.update(cx, |v, _, _| {
        let s = v.filmstrip.as_ref().unwrap();
        if v.ui.video_aspect_ratio.is_some_and(|ratio| ratio < 0.8) {
            // Portrait cards have a softly filled margin, constant across
            // each edge row, with the actual video in the center.
            for ms in s.samples.ms {
                let pixels = s.cached(ms).unwrap().as_bytes(0).unwrap();
                let row = &pixels[72 * 256 * 4..][..256 * 4];
                assert_eq!(&row[..4], &row[4 * 55..4 * 56]);
                assert!(row[..3].iter().all(|c| *c >= 6));
            }
        }
        s.samples.ms.map(|t| s.cached(t).unwrap().clone())
    })?;
    pointer(cx, rail)?;
    wait(60).await;
    window.update(cx, |v, _, _| {
        let strip = v.filmstrip.as_ref().unwrap();
        assert!(!strip.expanded);
        assert!(strip.area.size.width <= px(130.));
    })?;
    pointer(cx, above)?;
    wait(145).await;
    let side = window.update(cx, |v, _, _| {
        let strip = v.filmstrip.as_ref().unwrap();
        assert!(strip.expanded);
        for (t, image) in strip.samples.ms.iter().zip(&thumbnails) {
            assert!(Arc::ptr_eq(strip.cached(*t).unwrap(), image));
        }
        point(strip.area.right() - px(23.), strip.area.bottom() - px(48.))
    })?;
    let first_tile = window.update(cx, |v, _, _| {
        let s = v.filmstrip.as_ref().unwrap();
        point(s.area.left() + px(24.), s.area.bottom() - px(22.))
    })?;
    pointer(cx, first_tile)?;
    wait(155).await;
    let second_tile = window.update(cx, |v, _, _| {
        let s = v.filmstrip.as_ref().unwrap();
        assert_eq!(s.selected, 0);
        assert!(s.widths[0] > 120.);
        point(
            s.area.left() + px(s.widths[0] + GAP + s.widths[1] * 0.50),
            first_tile.y,
        )
    })?;
    let entered_tile = Instant::now();
    pointer(cx, second_tile)?;
    for pause in [16, 32, 105] {
        wait(pause).await;
        window.update(cx, |v, _, _| {
            let s = v.filmstrip.as_ref().unwrap();
            eprintln!(
                "preview second tile {:?} selected={} widths={:?}",
                entered_tile.elapsed(),
                s.selected,
                s.widths
            );
        })?;
    }
    window.update(cx, |v, _, _| {
        let s = v.filmstrip.as_ref().unwrap();
        assert_eq!(s.selected, 1);
        assert!(s.widths[1] > 120. && s.widths[0] < 80.);
    })?;
    pointer(cx, side)?;
    wait(165).await;
    let target = window.update(cx, |v, _, _| {
        let strip = v.filmstrip.as_ref().unwrap();
        assert_eq!(strip.selected, 4);
        assert!((v.ui.position - before).abs() < 0.15);
        strip.samples.ms[4] as f64 / 1000.
    })?;
    main.update(cx, |_, w, cx| {
        w.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: side,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })?;
    wait(700).await;
    window.update(cx, |v, _, _| {
        assert!(v.filmstrip.is_none());
        assert!(
            (v.ui.position - target).abs() < 0.2,
            "expected {target}, got {}",
            v.ui.position
        );
    })?;
    // Exercise expansion before the center has settled, while the actual
    // playback core is running at a different timestamp.
    if window.update(cx, |v, _, cx| {
        if v.ui.duration < 10. {
            return false;
        }
        v.playback(PlaybackCommand::SeekTo(0.), cx);
        if !v.ui.playing {
            v.playback(PlaybackCommand::TogglePlayback, cx);
        }
        v.seek_preview = Some(0.);
        v.activity(cx);
        true
    })? {
        wait(500).await;
        let base = window.update(cx, |v, _, _| v.ui.position)?;
        let live = Instant::now();
        pointer(cx, center)?;
        wait(42).await;
        let above = window.update(cx, |v, _, _| {
            let s = v.filmstrip.as_ref().unwrap();
            point(center.x, s.track.top() - px(25.))
        })?;
        pointer(cx, point(center.x, center.y - px(4.)))?;
        window.update(cx, |v, _, _| {
            let strip = v.filmstrip.as_ref().unwrap();
            assert!(strip.positions.borrow().1 && !strip.expanded);
        })?;
        let quick = Instant::now();
        pointer(cx, above)?;
        wait(30).await;
        let early = window.update(cx, |v, _, _| {
            let s = v.filmstrip.as_ref().unwrap();
            assert!(s.expanded);
            point(s.area.right() - px(23.), s.area.bottom() - px(26.))
        })?;
        pointer(cx, early)?;
        let mut first_live = None;
        while quick.elapsed() < Duration::from_millis(1100) {
            let n = window.update(cx, |v, _, _| {
                let s = v.filmstrip.as_ref().unwrap();
                s.samples
                    .ms
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| *i != s.samples.focus && s.cached(**t).is_some())
                    .count()
            })?;
            if n > 0 {
                first_live.get_or_insert(quick.elapsed());
            }
            if n == COUNT - 1 {
                eprintln!(
                    "preview quick expansion first {first_live:?}, all {:?}",
                    quick.elapsed()
                );
                break;
            }
            wait(6).await;
        }
        wait(1100_u64.saturating_sub(quick.elapsed().as_millis() as u64)).await;
        window.update(cx, |v, _, _| {
            let s = v.filmstrip.as_ref().unwrap();
            assert!(s.expanded);
            eprintln!(
                "preview parked before decode selected={} widths={:?}",
                s.selected, s.widths
            );
            assert_eq!(s.selected, 4);
            assert!(s.widths[4] > 120.);
            let advance = v.ui.position - base;
            eprintln!(
                "preview playing wall {:?}, playback {advance:.3}s, {} frames",
                live.elapsed(),
                s.frames.len()
            );
            assert!(
                v.ui.playing
                    && advance > 0.
                    && (advance - live.elapsed().as_secs_f64()).abs() < 0.45
            );
        })?;
        window.update(cx, |v, _, cx| {
            v.send("timelinePreview", serde_json::json!(false), cx);
            assert!(!v.ui.timeline_preview && v.filmstrip.is_none());
        })?;
        pointer(cx, center)?;
        wait(120).await;
        window.update(cx, |v, _, _| assert!(v.filmstrip.is_none()))?;
        window.update(cx, |v, _, cx| {
            v.send("timelinePreview", serde_json::json!(true), cx);
            assert!(v.ui.timeline_preview);
        })?;
        pointer(cx, point(center.x + px(2.), center.y))?;
        window.update(cx, |v, _, _| assert!(v.filmstrip.is_some()))?;
        pointer(cx, point(center.x, px(30.)))?;
        window.update(cx, |v, _, _| assert!(v.filmstrip.is_none()))?;
    }
    Ok(())
}
