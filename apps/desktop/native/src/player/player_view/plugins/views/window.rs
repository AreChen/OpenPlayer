//! A separate OS window presents the same validated session as an inline panel.
//! Weak ownership keeps a late close callback from reviving a player or closing a newer view.
use super::*;
use gpui::{
    Bounds, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions, div, px, size,
};
use openplayer_plugin_sdk::Placement;

struct GuestWindow {
    owner: WeakEntity<PlayerView>,
    identity: Arc<()>,
}

impl PlayerView {
    pub(in crate::player::player_view) fn has_inline_guest(&self) -> bool {
        self.plugins
            .view
            .as_ref()
            .is_some_and(|v| v.spec.placement != Placement::Window)
    }
    pub(super) fn matches_guest(&self, identity: &Arc<()>) -> bool {
        self.plugins
            .view
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(&v.identity, identity))
    }
    pub(super) fn open_guest_window(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self
            .plugins
            .view
            .as_ref()
            .filter(|v| v.spec.placement == Placement::Window)
        else {
            return;
        };
        let owner = cx.weak_entity();
        let identity = session.identity.clone();
        let ticket = identity.clone();
        let bounds = Bounds::centered(None, size(px(432.), px(520.)), cx);
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(300.), px(220.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(session.title.clone().into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                if let Some(parent) = owner.upgrade() {
                    return cx.new(|cx| {
                        cx.on_release(|root: &mut GuestWindow, cx| {
                            let _ = root.owner.update(cx, |player, cx| {
                                if player.matches_guest(&root.identity) {
                                    player.plugins.view = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                        GuestWindow { owner, identity }
                    });
                }
                window.remove_window();
                cx.new(|_| GuestWindow { owner, identity })
            },
        );
        cx.spawn(async move |player, cx| {
            if let Err(error) = task.await {
                let _ = player.update(cx, |player, cx| {
                    if player.matches_guest(&ticket) {
                        let view = player.plugins.view.as_mut().unwrap();
                        view.spec.placement = Placement::Panel;
                        view.notice = Some(error.to_string());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}
impl Render for GuestWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self
            .owner
            .update(cx, |player, cx| {
                if !player.matches_guest(&self.identity) {
                    return None;
                }
                player.guest_panel(Duration::ZERO, true, window, cx)
            })
            .ok()
            .flatten();
        if body.is_none() {
            window.remove_window();
        }
        div().size_full().children(body)
    }
}
