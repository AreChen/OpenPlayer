//! Linux draws no frame around a window with client decorations, so the player must offer the
//! edges that resize it: invisible strips along each side and at each corner, over everything else.

use gpui::{
    AnyElement, CursorStyle, Decorations, MouseButton, ResizeEdge, Window, deferred, div,
    prelude::*, px,
};

/// How far in from the window's edge a press resizes it.
const REACH: f32 = 6.;
/// How far along each side a corner reaches.
const CORNER: f32 = 14.;

/// The resize strips, or none when the window can't be resized from its edges.
pub(super) fn edges(window: &Window) -> Option<AnyElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return None;
    };
    if window.is_maximized() || window.is_fullscreen() || tiling.is_tiled() {
        return None;
    }
    let (reach, corner) = (px(REACH), px(CORNER));
    let strip = |edge: ResizeEdge| {
        div()
            .id(("resize-edge", edge as usize))
            .absolute()
            .cursor(cursor(edge))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
    };
    let frame = div()
        .absolute()
        .inset_0()
        .child(strip(ResizeEdge::Top).top_0().left_0().right_0().h(reach))
        .child(
            strip(ResizeEdge::Bottom)
                .bottom_0()
                .left_0()
                .right_0()
                .h(reach),
        )
        .child(strip(ResizeEdge::Left).top_0().bottom_0().left_0().w(reach))
        .child(
            strip(ResizeEdge::Right)
                .top_0()
                .bottom_0()
                .right_0()
                .w(reach),
        )
        .child(strip(ResizeEdge::TopLeft).top_0().left_0().size(corner))
        .child(strip(ResizeEdge::TopRight).top_0().right_0().size(corner))
        .child(
            strip(ResizeEdge::BottomLeft)
                .bottom_0()
                .left_0()
                .size(corner),
        )
        .child(
            strip(ResizeEdge::BottomRight)
                .bottom_0()
                .right_0()
                .size(corner),
        );
    // Above the player's overlays, which draw at priority 1.
    Some(deferred(frame).priority(2).into_any_element())
}

fn cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}
