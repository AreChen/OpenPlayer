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

/// Use the same geometry for the window background, deferred video and secondary views.
const RADIUS: f32 = 12.;

fn floating(window: &Window) -> bool {
    use_client_frame(
        window.window_decorations(),
        window.is_maximized(),
        window.is_fullscreen(),
    )
}

fn use_client_frame(decorations: Decorations, maximized: bool, fullscreen: bool) -> bool {
    matches!(decorations, Decorations::Client { tiling } if !tiling.is_tiled())
        && !maximized
        && !fullscreen
}

pub(super) fn surface<T: gpui::Styled>(view: T, window: &Window) -> T {
    if floating(window) {
        view.rounded(px(RADIUS)).overflow_hidden()
    } else {
        view
    }
}

pub(super) fn frame<T: gpui::ParentElement + gpui::Styled>(root: T, window: &Window) -> T {
    if floating(window) {
        root.rounded(px(RADIUS)).overflow_hidden().child(edges())
    } else {
        root
    }
}

fn edges() -> AnyElement {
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
    deferred(frame).priority(2).into_any_element()
}

fn cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

#[test]
fn only_floating_client_windows_get_curves_and_resize_targets() {
    let normal = Decorations::Client {
        tiling: Default::default(),
    };
    let tiled = Decorations::Client {
        tiling: gpui::Tiling {
            left: true,
            ..Default::default()
        },
    };
    assert!(use_client_frame(normal, false, false));
    assert!(!use_client_frame(Decorations::Server, false, false));
    assert!(!use_client_frame(normal, true, false));
    assert!(!use_client_frame(normal, false, true));
    assert!(!use_client_frame(tiled, false, false));
}
