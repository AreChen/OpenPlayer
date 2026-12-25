//! Shared colour editor for Appearance, Theme Designer and API 2/3 native controls.
use crate::player::{
    player_view::PlayerView,
    widgets::{item_id, text_button},
};
use gpui::{
    Background, Bounds, ClipboardItem, Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Rgba, Stateful, Window, canvas, div, linear_color_stop as stop,
    linear_gradient, prelude::*, px, relative, rgb, rgba,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy, Debug)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
    a: f32,
}
impl Hsv {
    fn from_color(c: Rgba) -> Self {
        let v = c.r.max(c.g).max(c.b);
        let d = v - c.r.min(c.g).min(c.b);
        let sector = if d == 0. {
            0.
        } else if v == c.r {
            (c.g - c.b) / d
        } else if v == c.g {
            2. + (c.b - c.r) / d
        } else {
            4. + (c.r - c.g) / d
        };
        Self {
            h: sector.rem_euclid(6.) / 6.,
            s: if v == 0. { 0. } else { d / v },
            v,
            a: c.a,
        }
    }
    fn color(self) -> Rgba {
        let channel = |n: f32| {
            let k = (n + self.h * 6.) % 6.;
            self.v * (1. - self.s * k.min(4. - k).clamp(0., 1.))
        };
        Rgba {
            r: channel(5.),
            g: channel(3.),
            b: channel(1.),
            a: self.a,
        }
    }
    fn at(self, axis: u8, x: f32, y: f32) -> Self {
        let x = x.clamp(0., 1.);
        match axis {
            0 => Self {
                s: x,
                v: (1. - y).clamp(0., 1.),
                ..self
            },
            1 => Self { h: x, ..self },
            _ => Self { a: x, ..self },
        }
    }
}
pub(in crate::player) fn exact(s: &str) -> Option<Rgba> {
    let lower = s.trim().to_ascii_lowercase();
    let (mode, data) = lower.split_once('(')?;
    let fields = data
        .strip_suffix(')')?
        .split(',')
        .map(|s| s.trim().trim_end_matches('%').parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [a, b, c] = fields.as_slice() else {
        return None;
    };
    let range = |v: &f32, m: f32| (0.0..=m).contains(v);
    match mode {
        "rgb" if fields.iter().all(|n| range(n, 255.)) => Some(Rgba {
            r: a / 255.,
            g: b / 255.,
            b: c / 255.,
            a: 1.,
        }),
        "hsv" if range(a, 360.) && range(b, 100.) && range(c, 100.) => Some(
            Hsv {
                h: a / 360.,
                s: b / 100.,
                v: c / 100.,
                a: 1.,
            }
            .color(),
        ),
        _ => None,
    }
}

fn packed(c: Rgba) -> u32 {
    u32::from_be_bytes([c.r, c.g, c.b, c.a].map(|x| (x.clamp(0., 1.) * 255.).round() as u8))
}
pub(in crate::player) fn hex(c: Rgba, alpha: bool) -> String {
    let n = packed(c);
    if alpha {
        format!("#{n:08X}")
    } else {
        format!("#{:06X}", n >> 8)
    }
}

thread_local! {static MEMORY:RefCell<Memory>=RefCell::default();}
#[derive(Clone, Default)]
struct Memory {
    active: Option<(String, u8, Hsv)>,
    last: Option<(String, Hsv)>,
    recent: Vec<u32>,
}
impl Memory {
    fn remember(&mut self, id: &str, value: Hsv) {
        self.last = Some((id.to_owned(), value));
        let rgb = packed(value.color());
        self.recent.retain(|v| *v != rgb);
        self.recent.insert(0, rgb);
        self.recent.truncate(9);
    }
}

type Handler = Rc<dyn Fn(&mut PlayerView, Rgba, bool, &mut Context<PlayerView>)>;
fn gradient(angle: f32, a: Rgba, b: Rgba) -> Background {
    linear_gradient(angle, stop(a, 0.), stop(b, 1.))
}
fn hue(h: f32) -> Rgba {
    Hsv {
        h,
        s: 1.,
        v: 1.,
        a: 1.,
    }
    .color()
}

fn track(
    id: &str,
    axis: u8,
    base: Hsv,
    callback: Handler,
    cx: &Context<PlayerView>,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measured = bounds.clone();
    let id = id.to_owned();
    let key = item_id(&format!("color-track-{axis}"), &id);
    let apply = move |v: &mut PlayerView,
                      pos: Point<Pixels>,
                      start: bool,
                      end: bool,
                      cx: &mut Context<PlayerView>| {
        let mut memory = MEMORY.with_borrow(Clone::clone);
        if !start && !matches!(&memory.active,Some((i,a,_)) if i==&id&&*a==axis) {
            return;
        }
        let rect: Bounds<Pixels> = bounds.get();
        let x = f32::from(pos.x - rect.origin.x) / f32::from(rect.size.width).max(1.);
        let y = f32::from(pos.y - rect.origin.y) / f32::from(rect.size.height).max(1.);
        let next = base.at(axis, x, y);
        if end {
            memory.active = None;
            memory.remember(&id, next);
        } else {
            memory.active = Some((id.clone(), axis, next));
        }
        MEMORY.replace(memory);
        callback(v, next.color(), end, cx);
        cx.stop_propagation();
        cx.notify();
    };
    let down = apply.clone();
    let up = apply.clone();
    let finish =
        move |v: &mut PlayerView,
              e: &MouseUpEvent,
              _: &mut Window,
              cx: &mut Context<PlayerView>| up(v, e.position, false, true, cx);
    let mut line = div()
        .id(key)
        .relative()
        .w_full()
        .flex_none()
        .cursor_pointer()
        .rounded_md()
        .overflow_hidden();
    let x = match axis {
        0 => {
            line = line
                .h(px(116.))
                .bg(gradient(90., rgb(0xffffff), hue(base.h)))
                .child(div().size_full().bg(gradient(180., rgba(0), rgb(0))));
            base.s
        }
        1 => {
            line = line.h(px(16.)).flex().children((0..6).map(|step| {
                div().flex_1().h_full().bg(gradient(
                    90.,
                    hue(step as f32 / 6.),
                    hue((step + 1) as f32 / 6.),
                ))
            }));
            base.h
        }
        _ => {
            line = line.h(px(16.)).bg(gradient(
                90.,
                Rgba {
                    a: 0.,
                    ..base.color()
                },
                Rgba {
                    a: 1.,
                    ..base.color()
                },
            ));
            base.a
        }
    };
    line.child(
        div()
            .absolute()
            .size(px(13.))
            .rounded_full()
            .border_2()
            .border_color(rgb(0xffffff))
            .shadow_sm()
            .left(relative(x.clamp(0.015, 0.985)))
            .top(relative(if axis == 0 {
                (1. - base.v).clamp(0.05, 0.95)
            } else {
                0.5
            }))
            .ml(px(-6.5))
            .mt(px(-6.5)),
    )
    .child(
        canvas(move |rect, _, _| measured.set(rect), |_, _, _, _| {})
            .absolute()
            .inset_0()
            .size_full(),
    )
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |v, e: &MouseDownEvent, _, cx| down(v, e.position, true, false, cx)),
    )
    .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
        if e.dragging() {
            apply(v, e.position, false, false, cx)
        }
    }))
    .on_mouse_up(MouseButton::Left, cx.listener(finish.clone()))
    .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
}

impl PlayerView {
    pub(in crate::player) fn color_picker(
        id: &str,
        current: Rgba,
        alpha: bool,
        expanded: bool,
        p: super::Palette,
        cx: &Context<Self>,
        on_change: impl Fn(&mut Self, Rgba, bool, &mut Context<Self>) + 'static,
    ) -> Div {
        let callback: Handler = Rc::new(on_change);
        let memory = MEMORY.with_borrow(Clone::clone);
        let base = memory
            .active
            .as_ref()
            .filter(|(i, _, _)| i == id)
            .map(|(_, _, h)| *h)
            .or_else(|| {
                memory
                    .last
                    .as_ref()
                    .filter(|(i, h)| i == id && packed(h.color()) == packed(current))
                    .map(|(_, h)| *h)
            })
            .unwrap_or_else(|| Hsv::from_color(current));
        let c = base.color();
        let code = hex(c, alpha);
        let n = packed(c);
        let mut editor = div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w_0()
            .flex_none()
            .child(track(id, 0, base, callback.clone(), cx))
            .child(track(id, 1, base, callback.clone(), cx))
            .when(alpha, |d| d.child(track(id, 2, base, callback.clone(), cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .rounded_md()
                            .overflow_hidden()
                            .border_1()
                            .border_color(p.line)
                            .children(
                                [current, c].map(|color| div().w(px(28.)).h(px(26.)).bg(color)),
                            ),
                    )
                    .child(
                        text_button(item_id("copy-color", id), code.clone(), p, false)
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code.clone()))
                            }),
                    )
                    .when(expanded, |d| {
                        d.child(div().text_xs().text_color(p.muted).child(format!(
                            "RGB  {}  {}  {}     HSV  {:.0}°  {:.0}%  {:.0}%",
                            n >> 24,
                            (n >> 16) & 255,
                            (n >> 8) & 255,
                            base.h * 360.,
                            base.s * 100.,
                            base.v * 100.
                        )))
                    }),
            );
        if expanded {
            let tile = |index: usize, color: Rgba| {
                let callback = callback.clone();
                let key = id.to_owned();
                div()
                    .id(item_id("swatch", &format!("{id}-{index}")))
                    .min_w(px(12.))
                    .flex_1()
                    .h(px(21.))
                    .rounded(px(4.))
                    .bg(color)
                    .cursor_pointer()
                    .border_1()
                    .border_color(if packed(color) == n { p.text } else { p.line })
                    .hover(move |s| s.border_color(p.text))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        MEMORY.with_borrow_mut(|m| m.remember(&key, Hsv::from_color(color)));
                        callback(v, color, true, cx);
                        cx.notify();
                    }))
            };
            let mut ramp = div().flex().flex_col().gap_1();
            for (row, (s, v)) in [
                (0.24, 1.),
                (0.48, 1.),
                (0.72, 0.96),
                (0.82, 0.76),
                (0.86, 0.52),
            ]
            .into_iter()
            .enumerate()
            {
                ramp = ramp.child(
                    div().flex().gap_1().children(
                        [0., 24., 44., 145., 176., 210., 248., 280., 328.]
                            .into_iter()
                            .enumerate()
                            .map(|(i, h)| {
                                tile(
                                    row * 9 + i,
                                    Hsv {
                                        h: h / 360.,
                                        s,
                                        v,
                                        a: 1.,
                                    }
                                    .color(),
                                )
                            }),
                    ),
                );
            }
            editor = editor.child(ramp);
            if !memory.recent.is_empty() {
                editor = editor.child(
                    div().flex().gap_1().max_w(px(320.)).children(
                        memory
                            .recent
                            .iter()
                            .enumerate()
                            .map(|(i, &v)| tile(i + 50, rgba(if alpha { v } else { v | 255 }))),
                    ),
                );
            }
        }
        editor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors_roundtrip() {
        let accent = gpui::rgb(0x66d9eb);
        assert_eq!(hex(Hsv::from_color(accent).color(), true), "#66D9EBFF");
        for n in [
            0x000000ff, 0x808080ff, 0xff0000ff, 0xcaa05dff, 0x11f39a66, 0xffff00ff, 0x0000ffff,
        ] {
            let c = Hsv::from_color(rgba(n)).color();
            assert_eq!(packed(c), n);
        }
        assert_eq!(
            hex(exact("hsv(120, 100%, 100%)").unwrap(), false),
            "#00FF00"
        );
        assert_eq!(hex(exact("rgb(255, 0, 127)").unwrap(), false), "#FF007F");
        assert!(exact("rgb(256,0,0)").is_none());
    }
}
