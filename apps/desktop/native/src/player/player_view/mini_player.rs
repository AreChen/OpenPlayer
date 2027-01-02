use super::*;
use crate::player::widgets::{command, icon_button, slider};
use gpui::{Bounds, Size, point, size};

const BAR: f32 = 44.;
const INSET: f32 = 12.;

#[derive(Default)]
pub(super) struct MiniPlayer {
    folded: bool,
    origin: Option<Point<Pixels>>,
    drag: Option<Drag>,
}

struct Drag {
    start: Point<Pixels>,
    origin: Point<Pixels>,
    moved: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) preview: Option<Bounds<Pixels>>,
    bar: Bounds<Pixels>,
    can_expand: bool,
}

impl MiniPlayer {
    fn layout(&self, viewport: Size<Pixels>, fullscreen: bool) -> Layout {
        let top = px(if fullscreen { 0. } else { 46. });
        let margin = px(INSET);
        let bar_y = (viewport.height - px(BAR)).max(px(0.));
        let available = (bar_y - top - margin * 2.).max(px(0.));
        let width = (viewport.width * 0.28)
            .clamp(px(264.), px(400.))
            .min(viewport.width - margin * 2.)
            .min(available * (16. / 9.));
        let can_expand = width >= px(210.);
        let preview = (can_expand && !self.folded).then(|| {
            let height = width * (9. / 16.);
            let end = point(viewport.width - width - margin, bar_y - height - margin);
            let desired = self.origin.unwrap_or(end);
            let origin = point(
                desired.x.max(margin).min(end.x),
                desired.y.max(top + margin).min(end.y),
            );
            Bounds::new(origin, size(width, height))
        });
        let bar = match preview {
            Some(rect) => Bounds::new(rect.bottom_left(), size(rect.size.width, px(BAR))),
            None => Bounds::new(point(px(0.), bar_y), size(viewport.width, px(BAR))),
        };
        Layout {
            preview,
            bar,
            can_expand,
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    fn drag_to(&mut self, position: Point<Pixels>) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let delta = position - drag.start;
        drag.moved |= f32::from(delta.x).hypot(f32::from(delta.y)) >= 4.;
        if drag.moved {
            self.origin = Some(drag.origin + delta);
        }
        drag.moved
    }
}

impl PlayerView {
    pub(super) fn mini_layout(&self, window: &Window) -> Option<Layout> {
        (self.workspace_expanded()
            && self.ui.loaded
            && !self.ui.audio_only
            && self.ui.media.is_some())
        .then(|| {
            self.mini
                .layout(window.viewport_size(), window.is_fullscreen())
        })
    }

    pub(super) fn workspace_footer_height(&self, window: &Window) -> f32 {
        if self.ui.audio_only {
            return f32::from(crate::player::panels::panel_bottom(
                window.viewport_size().width,
                122.,
            ));
        }
        if self
            .mini_layout(window)
            .is_some_and(|l| l.preview.is_none())
        {
            BAR
        } else {
            0.
        }
    }

    pub(super) fn move_mini(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        if self.mini.drag.is_none() {
            return false;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.mini.cancel_drag();
        } else if self.mini.drag_to(event.position) {
            cx.notify();
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn finish_mini(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.mini.drag.is_none() {
            return false;
        }
        if !self.mini.drag_to(position) {
            self.hide_workspace();
        }
        self.mini.cancel_drag();
        cx.notify();
        true
    }

    pub(super) fn mini_player(&self, layout: Layout, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let mut layer = div().absolute().inset_0();
        if let Some(rect) = layout.preview {
            let preview = div()
                .id("mini-preview")
                .absolute()
                .left(rect.origin.x)
                .top(rect.origin.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .overflow_hidden()
                .occlude()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.focus.focus(window, cx);
                        this.mini.drag = Some(Drag {
                            start: event.position,
                            origin: rect.origin,
                            moved: false,
                        });
                        cx.stop_propagation();
                    }),
                );
            #[cfg(unix)]
            let preview = preview.children(
                self.renderer
                    .as_ref()
                    .and_then(VideoRenderer::frame)
                    .map(|frame| frame.element(false)),
            );
            layer = layer.child(
                preview.children(
                    self.service_caption(false)
                        .map(|d| d.bottom(px(4.)).text_size(px(12.))),
                ),
            );
        }

        let (position, current, total) = self.timeline();
        let (glyph, label) = if self.ui.playing {
            ("pause", "controls.pause")
        } else {
            ("play", "controls.play")
        };
        let button = |id: &'static str, glyph: &'static str, label: &'static str| {
            tooltip(
                icon_button(id, glyph, p, false)
                    .size(px(30.))
                    .cursor_pointer(),
                self.ui.label(label),
                p,
            )
        };
        let folded = layout.preview.is_none();
        let wide = layout.bar.size.width >= px(520.);
        let bar = div()
            .absolute()
            .left(layout.bar.origin.x)
            .top(layout.bar.origin.y)
            .w(layout.bar.size.width)
            .h(layout.bar.size.height)
            .flex()
            .items_center()
            .gap(px(6.))
            .px_2()
            .text_size(px(12.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line)
            .when(!folded, |el| el.rounded_b(px(10.)))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(command(
                button("mini-play", glyph, label),
                "togglePlayback",
                Value::Null,
                true,
                cx,
            ))
            .when_some(
                self.ui.media.as_ref().filter(|m| {
                    wide && (m.filename.is_none() || self.ui.audio_only || self.ui.show_filename)
                }),
                |el, media| {
                    el.child(
                        div()
                            .max_w(layout.bar.size.width * 0.28)
                            .truncate()
                            .child(media.name.clone()),
                    )
                },
            )
            .when(layout.bar.size.width >= px(250.), |el| {
                el.child(div().flex_none().text_color(p.muted).child(
                    if wide && self.ui.duration > 0. {
                        format!("{current} / {total}")
                    } else {
                        current
                    },
                ))
            })
            .child(slider("seek", position, self.ui.duration, p, cx))
            .when(layout.can_expand, |el| {
                let (glyph, label) = if folded {
                    ("preview", "plugins.showPreview")
                } else {
                    ("chevronDown", "plugins.hidePreview")
                };
                el.child(button("mini-fold", glyph, label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.mini.folded = !folded;
                        cx.notify();
                    },
                )))
            })
            .child(
                button("mini-return", "fullscreen", "plugins.returnToVideo").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.hide_workspace();
                        cx.notify();
                    },
                )),
            );
        layer.child(bar)
    }
}

/// Exercise the actual hit targets and DirectComposition portal in the
/// isolated workspace cadence fixture. Leave the workspace tucked away.
#[cfg(all(test, windows))]
pub(super) async fn probe_mini(
    window: gpui::WindowHandle<PlayerView>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<()> {
    use anyhow::{Context as _, Result, ensure};
    use gpui::{AsyncApp, PlatformInput, WindowHandle};

    async fn wait(
        window: WindowHandle<PlayerView>,
        cx: &mut AsyncApp,
        step: &str,
        ready: impl Fn(&PlayerView, Option<Layout>) -> bool,
    ) -> Result<()> {
        let start = Instant::now();
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let settled = window.update(cx, |view, w, _| {
                let layout = view.mini_layout(w);
                let Some(renderer) = &view.renderer else {
                    return false;
                };
                let target = layout.map(|l| l.preview.unwrap_or_default());
                let rect =
                    target.unwrap_or_else(|| Bounds::new(Point::default(), w.viewport_size()));
                let painted = renderer.preview_hidden()
                    || renderer.probe_output_bounds()
                        == Some(rect.to_device_pixels(w.scale_factor()));
                painted && renderer.viewport == target && ready(view, layout)
            })?;
            if settled {
                return Ok(());
            }
            ensure!(
                start.elapsed() < Duration::from_secs(6),
                "mini player failed at {step}"
            );
        }
    }

    let main = window.update(cx, |_, w, _| w.window_handle())?;
    let pointer = |cx: &mut AsyncApp, start, end| {
        main.update(cx, |_, w, cx| {
            let button = MouseButton::Left;
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: start,
                    button,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            if start != end {
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: end,
                        pressed_button: Some(button),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            }
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: end,
                    button,
                    click_count: 1,
                    modifiers: Default::default(),
                }),
                cx,
            );
        })
    };
    let visible = |layout: Option<Layout>| layout.and_then(|l| l.preview).is_some();
    wait(window, cx, "preview", |v, l| v.ui.advancing && visible(l)).await?;
    let (original, generation, preview) = window.update(cx, |v, w, _| {
        (
            v.controller.plugin_media().unwrap().0,
            v.controller.media_generation(),
            v.mini_layout(w).unwrap().preview.unwrap(),
        )
    })?;
    let start = preview.center();
    let end = start - point(px(56.), px(38.));
    pointer(cx, start, end)?;
    wait(window, cx, "drag", |_, l| {
        l.and_then(|l| l.preview)
            .is_some_and(|rect| rect.origin != preview.origin && rect.size == preview.size)
    })
    .await?;
    for (step, left, playing, expanded) in [
        ("pause", true, false, true),
        ("fold", false, false, false),
        ("resume", true, true, false),
        ("expand", false, true, true),
    ] {
        let bar = window.update(cx, |v, w, _| v.mini_layout(w).unwrap().bar)?;
        // Center of play (first control) or fold (penultimate control).
        let x = if left {
            bar.left() + px(24.)
        } else {
            bar.right() - px(60.)
        };
        let target = point(x, bar.center().y);
        pointer(cx, target, target)?;
        wait(window, cx, step, |v, l| {
            l.is_some()
                && visible(l) == expanded
                && v.ui.advancing == playing
                && v.ui.playing == playing
        })
        .await?;
    }
    pointer(cx, end, end)?;
    wait(window, cx, "return to video", |v, l| {
        l.is_none() && v.has_inline_guest() && !v.guest_blocks_player() && v.ui.advancing
    })
    .await?;
    window.update(cx, |v, _, _| -> Result<()> {
        let (current, _) = v.controller.plugin_media().context("player was released")?;
        ensure!(
            Arc::ptr_eq(&current, &original) && v.controller.media_generation() == generation,
            "preview changed the active player or reopened the media"
        );
        Ok(())
    })??;
    eprintln!("CADENCE workspace mini player restored the original session");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_is_bounded_after_resize_and_does_not_become_a_click_on_reversal() {
        let mut mini = MiniPlayer::default();
        let viewport = size(px(1280.), px(720.));
        let rect = mini.layout(viewport, false).preview.unwrap();
        let start = rect.center();
        mini.drag = Some(Drag {
            start,
            origin: rect.origin,
            moved: false,
        });
        assert!(!mini.drag_to(start + point(px(2.), px(2.))));
        assert!(mini.drag_to(point(px(-500.), px(-500.))));
        let moved = mini.layout(viewport, false).preview.unwrap();
        assert_eq!(moved.origin, point(px(INSET), px(46. + INSET)));
        assert_eq!(moved.size, rect.size);
        assert_eq!(
            mini.layout(viewport, true).preview.unwrap().origin.y,
            px(INSET)
        );
        assert!(mini.drag_to(start));
        mini.cancel_drag();
        let resized = mini.layout(size(px(480.), px(300.)), false);
        let video = resized.preview.unwrap();
        assert_eq!(video.bottom_left(), resized.bar.origin);
        assert_eq!(resized.bar.right(), px(480. - INSET));
        assert_eq!(resized.bar.bottom(), px(300. - INSET));
        assert_eq!(video.size.height, video.size.width * (9. / 16.));
    }

    #[test]
    fn temporary_height_limit_preserves_preview_preference() {
        let mut mini = MiniPlayer::default();
        let viewport = size(px(720.), px(480.));
        let compact = mini.layout(size(px(720.), px(200.)), false);
        assert!(compact.preview.is_none() && !compact.can_expand);
        assert_eq!(compact.bar.origin, point(px(0.), px(200. - BAR)));
        assert_eq!(compact.bar.size.width, px(720.));
        assert!(mini.layout(viewport, false).preview.is_some());
        mini.folded = true;
        let folded = mini.layout(viewport, true);
        assert!(folded.preview.is_none() && folded.can_expand);
        assert_eq!(folded.bar.size, size(viewport.width, px(BAR)));
    }
}
