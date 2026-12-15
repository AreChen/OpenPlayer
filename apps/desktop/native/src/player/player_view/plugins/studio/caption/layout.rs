//! Measure in libass' own coordinate system. The measuring layer is hidden;
//! the background path and the text are committed as a single visible update.
use super::{Mpv, SubtitleStyle};
use libmpv2_sys as sys;
use std::ffi::{CStr, CString};
pub(super) const MEASURE_LAYER: &str = "2304";

#[derive(Debug)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

fn measure(mpv: &Mpv, width: u32, data: &str) -> Option<Bounds> {
    let w = width.to_string();
    let args = [
        "osd-overlay",
        MEASURE_LAYER,
        "ass-events",
        data,
        &w,
        "720",
        "0",
        "yes",
        "yes",
    ];
    let args = args
        .map(CString::new)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let mut ptrs = args
        .iter()
        .map(|a| a.as_ptr())
        .chain([std::ptr::null()])
        .collect::<Vec<_>>();
    let mut node = std::mem::MaybeUninit::uninit();
    // SAFETY: all strings outlive this synchronous call. mpv initializes the
    // result on success. Only access the matching union arm and copy out doubles.
    unsafe {
        if sys::mpv_command_ret(mpv.ctx.as_ptr(), ptrs.as_mut_ptr(), node.as_mut_ptr()) < 0 {
            return None;
        }
        let mut node = node.assume_init();
        let mut b = Bounds {
            left: f64::NAN,
            top: f64::NAN,
            right: f64::NAN,
            bottom: f64::NAN,
        };
        if node.format == sys::mpv_format_MPV_FORMAT_NODE_MAP {
            let list = &*node.u.list;
            for i in 0..list.num as usize {
                let v = &*list.values.add(i);
                if v.format != sys::mpv_format_MPV_FORMAT_DOUBLE || !v.u.double_.is_finite() {
                    continue;
                }
                match CStr::from_ptr(*list.keys.add(i)).to_bytes() {
                    b"x0" => b.left = v.u.double_,
                    b"y0" => b.top = v.u.double_,
                    b"x1" => b.right = v.u.double_,
                    b"y1" => b.bottom = v.u.double_,
                    _ => {}
                }
            }
        }
        sys::mpv_free_node_contents(&mut node);
        (b.left < b.right && b.top < b.bottom).then_some(b)
    }
}

fn background(style: &SubtitleStyle, b: Bounds, width: u32) -> String {
    let pad = style.background_padding * style.scale;
    let x = (b.left - pad).max(0.);
    let y = (b.top - pad).max(0.);
    let w = ((b.right + pad).min(width as f64) - x).max(1.);
    let h = ((b.bottom + pad).min(720.) - y).max(1.);
    let r = (style.background_radius * style.scale).min(w.min(h) * 0.5);
    let t = r * (1. - 0.55228475);
    let (wr, hr, wt, ht) = (w - r, h - r, w - t, h - t);
    let c = &style.background_color;
    let bgr = format!("{}{}{}", &c[5..7], &c[3..5], &c[1..3]);
    let alpha = ((100. - style.background_opacity) * 2.55).round() as u8;
    format!(
        r"{{\an7\pos({x:.2},{y:.2})\bord0\shad0\1c&H{bgr}&\1a&H{alpha:02X}&\p1}}m {r:.2} 0 l {wr:.2} 0 b {wt:.2} 0 {w:.2} {t:.2} {w:.2} {r:.2} l {w:.2} {hr:.2} b {w:.2} {ht:.2} {wt:.2} {h:.2} {wr:.2} {h:.2} l {r:.2} {h:.2} b {t:.2} {h:.2} 0 {ht:.2} 0 {hr:.2} l 0 {r:.2} b 0 {t:.2} {t:.2} 0 {r:.2} 0{{\p0}}"
    )
}

pub(super) fn decorate(mpv: &Mpv, style: &SubtitleStyle, width: u32, text: &str) -> Option<String> {
    let mut data = text.to_owned();
    let count = text.matches(r"\N").count();
    if style.line_spacing != 0. && (1..32).contains(&count) {
        // Only split on host-generated line breaks. Literal backslashes
        // in untrusted text were escaped before the event was constructed.
        let (tags, body) = text.split_once('}')?;
        let (prefix, rest) = tags.split_once(',')?;
        let (base, suffix) = rest.split_once(')')?;
        let mut y = base.parse::<f64>().ok()?;
        let mut lines = Vec::with_capacity(count + 1);
        for line in body.rsplit(r"\N") {
            lines.push(format!("{prefix},{y:.2}){suffix}}}{line}"));
            if lines.len() == count + 1 {
                break;
            }
            // The returned ink box includes raster padding and outlines. Measure
            // the same text at opposite anchors so those offsets cancel out,
            // leaving libass' natural advance, including automatic wrapping.
            let centered = format!("{prefix},360){suffix}}}{line}");
            let bottom = measure(mpv, width, &centered);
            let top = measure(mpv, width, &centered.replacen(r"\an2", r"\an8", 1));
            let height = bottom
                .zip(top)
                .map(|(b, t)| t.top - b.top)
                .filter(|v| *v > 0.)
                .unwrap_or(style.font_size * style.scale);
            y -= (height + style.line_spacing * style.scale).max(1.);
        }
        lines.reverse();
        data = lines.join("\n");
    }
    if style.background
        && style.background_opacity > 0.
        && let Some(bounds) = measure(mpv, width, &data)
    {
        return Some(format!("{}\n{data}", background(style, bounds, width)));
    }
    Some(data)
}

#[test]
fn measured_box_and_line_gap() {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("config", false)?;
        init.set_option("vo", "null")
    })
    .unwrap();
    let style = SubtitleStyle {
        background: true,
        background_color: "#123456".into(),
        background_opacity: 80.,
        line_spacing: 4.5,
        ..Default::default()
    };
    let raw = super::event(&style, 1280, 34., "Hello", "World");
    let decorated = decorate(&mpv, &style, 1280, &raw).unwrap();
    assert!(decorated.contains(r"\1c&H563412&\1a&H33&\p1"));
    assert_eq!(decorated.lines().count(), 3);
    let mut lines = decorated.lines().skip(1);
    let top = measure(&mpv, 1280, lines.next().unwrap()).unwrap();
    let bottom = measure(&mpv, 1280, lines.next().unwrap()).unwrap();
    assert!(top.bottom < bottom.top);
    let tight = SubtitleStyle {
        line_spacing: -4.5,
        ..style
    };
    let tight_text = decorate(&mpv, &tight, 1280, &raw).unwrap();
    let tight_top = measure(&mpv, 1280, tight_text.lines().nth(1).unwrap()).unwrap();
    assert!(tight_top.bottom > top.bottom && tight_top.top < bottom.top);
}

#[test]
fn bilingual_spacing_tracks_natural_height() {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("config", false)?;
        init.set_option("vo", "null")
    })
    .unwrap();
    for scale in [1., 1.5] {
        let bounds = |spacing| {
            let style = SubtitleStyle {
                line_spacing: spacing,
                scale,
                outline: 1.25,
                ..Default::default()
            };
            let raw = super::event(&style, 1280, 134., "Bilingual captions", "双语字幕");
            let data = decorate(&mpv, &style, 1280, &raw).unwrap();
            measure(&mpv, 1280, &data).unwrap()
        };
        let natural = bounds(0.);
        for gap in [-0.1, -1.8, -8., 1.8, 8.] {
            let b = bounds(gap);
            let delta = natural.top - b.top;
            assert!(
                (delta - gap * scale).abs() <= 1.5,
                "requested {gap} at scale {scale}, moved {delta}"
            );
            assert!((b.bottom - natural.bottom).abs() <= 1.);
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn rendered_bilingual_lines() -> anyhow::Result<()> {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let mpv = Arc::new(Mpv::with_initializer(|init| {
        init.set_option("config", false)?;
        init.set_option("vo", "libmpv")?;
        init.set_option("pause", true)?;
        init.set_option("osd-level", 0i64)
    })?);
    let (mut renderer, _updates) = openplayer_renderer::SoftwareRenderer::new(mpv.clone())?;
    mpv.command("loadfile", &["av://lavfi:color=c=black:s=1280x720:d=3"])?;
    let mut caption = super::Caption::default();
    let mut render = || -> anyhow::Result<Vec<u8>> {
        let now = Instant::now();
        loop {
            if let Some(pixels) = renderer.draw(1280, 720)? {
                renderer.report_swap();
                if mpv.get_property::<i64>("osd-width").ok() == Some(1280) {
                    return Ok(pixels);
                }
            }
            anyhow::ensure!(now.elapsed() < Duration::from_secs(4), "No rendered image");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    render()?;
    let mut rows = vec![];
    for gap in [0., -1.8, -6., 6.] {
        let style = SubtitleStyle {
            line_spacing: gap,
            outline: 1.25,
            ..Default::default()
        };
        caption.show(&mpv, &style, 134., "Bilingual captions", "双语字幕");
        std::thread::sleep(Duration::from_millis(60));
        let pixels = render()?;
        let mut ink = pixels
            .as_chunks::<{ 1280 * 4 }>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|c| c[1] > 120)
                    .then_some(i)
            });
        let first = ink.next().unwrap();
        let last = ink.next_back().unwrap();
        eprintln!("spacing={gap} actual pixel rows {first}..{last}");
        rows.push((first, last));
    }
    assert!(rows[2].0 > rows[1].0 && rows[1].0 > rows[0].0 && rows[0].0 > rows[3].0);
    assert!(rows.iter().all(|row| row.1 == rows[0].1));
    Ok(())
}
