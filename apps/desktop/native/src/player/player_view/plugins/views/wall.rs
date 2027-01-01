use super::{feed::Feed, *};
use crate::player::{
    theme::icon,
    widgets::{icon_button_box, tooltip},
};
use gpui::{Div, MouseButton, PathPromptOptions, Window, div, img, px, rgb};
use openplayer_plugin_sdk::{MAX_VIDEO_SESSIONS, SessionCommand as Cmd, VideoState as State};
use std::{sync::atomic::AtomicU32, time::Instant};
use tokio::sync::mpsc;

#[derive(Default)]
pub(super) struct Wall {
    pub(super) feeds: Vec<Feed>,
    columns: u8,
    gapless: bool,
    selected: Option<u32>,
    stride: usize,
    menu: Option<u32>,
    drag: Option<(u32, gpui::Point<gpui::Pixels>)>,
    #[cfg(windows)]
    moving_window: bool,
    tiles: Vec<(u32, gpui::Bounds<gpui::Pixels>)>,
    zoom: Option<u32>,
    stats: bool,
    subscribed: bool,
    last_event: Option<Instant>,
    wake: Option<mpsc::Sender<()>>,
    generation: u64,
}

impl Wall {
    fn index(&self, id: u32) -> Result<usize> {
        self.feeds
            .iter()
            .position(|f| f.id == id)
            .context("Session closed")
    }
    fn command(&mut self, cmd: Cmd) -> Result<()> {
        self.menu = None;
        match cmd {
            Cmd::Configure {
                columns,
                gapless,
                statistics,
                subscribe,
            } => {
                self.columns = columns;
                self.gapless = gapless;
                self.stats = statistics;
                self.subscribed = subscribe;
            }
            Cmd::Layout { columns } => self.columns = columns,
            Cmd::Statistics { visible } => self.stats = visible,
            Cmd::Subscribe { enabled } => self.subscribed = enabled,
            Cmd::Swap { first, second } => {
                let a = self.index(first)?;
                let b = self.index(second)?;
                self.feeds.swap(a, b);
            }
            Cmd::Focus { id } => {
                if let Some(i) = id {
                    self.index(i)?;
                }
                if id.is_some() {
                    self.selected = id;
                }
                for feed in &self.feeds {
                    feed.tx.send_modify(|s| s.audible = Some(feed.id) == id);
                }
            }
            Cmd::Zoom { id } => {
                if let Some(i) = id {
                    self.index(i)?;
                }
                self.zoom = id;
            }
            Cmd::Close { id } => {
                if let Some(i) = id {
                    self.index(i)?;
                }
                let removed = id.and_then(|key| self.index(key).ok());
                let transfer = removed.is_some_and(|i| self.feeds[i].tx.borrow().audible);
                self.feeds.retain(|f| id.is_some() && Some(f.id) != id);
                if self.feeds.is_empty() {
                    self.selected = None;
                    self.drag = None;
                } else if let Some(i) = removed
                    && (transfer || self.selected == id)
                {
                    let next = &self.feeds[i % self.feeds.len()];
                    self.selected = Some(next.id);
                    if transfer {
                        next.tx.send_modify(|s| s.audible = true);
                    }
                }
                if id.is_none() || id == self.zoom {
                    self.zoom = None;
                }
                if self.feeds.is_empty() {
                    self.wake = None;
                }
            }
            Cmd::Pause { id, paused } => {
                if let Some(i) = id {
                    self.index(i)?;
                }
                for feed in &self.feeds {
                    if id.is_none_or(|i| i == feed.id) {
                        feed.tx.send_modify(|s| s.paused = paused);
                    }
                }
            }
            Cmd::Seek { id, milliseconds } => {
                if let Some(i) = id {
                    self.index(i)?;
                }
                self.generation += 1;
                for feed in &self.feeds {
                    if !feed.network && id.is_none_or(|i| i == feed.id) {
                        feed.tx.send_modify(|s| {
                            s.seek = Some((self.generation, milliseconds));
                            s.seek_offset = 0;
                        });
                    }
                }
            }
            Cmd::Retry { id } => self.feeds[self.index(id)?].tx.send_modify(|s| {
                s.retry += 1;
                s.paused = false;
                s.seek = None;
                s.seek_offset = 0;
            }),
            Cmd::Add { .. } | Cmd::PickFiles => anyhow::bail!("Use source picker"),
        }
        Ok(())
    }
}

fn neighbor(i: usize, n: usize, cols: usize, key: &str) -> usize {
    match key {
        "left" => (i + n - 1) % n,
        "right" => (i + 1) % n,
        "up" if i >= cols => i - cols,
        "up" => i + (n - 1 - i) / cols * cols,
        _ if i + cols < n => i + cols,
        _ => i % cols,
    }
}
impl PlayerView {
    pub(in crate::player::player_view) fn wall_state(&self) -> Option<serde_json::Value> {
        let session = self
            .plugins
            .view
            .as_ref()
            .filter(|s| s.sessions_allowed && !s.wall.feeds.is_empty())?;
        let wall = &session.wall;
        let count = wall.feeds.len();
        let (columns, rows) = grid(count, wall.columns, wall.zoom.is_some(), 16. / 9.);
        let audio = wall.feeds.iter().position(|feed| feed.tx.borrow().audible);
        Some(serde_json::json!({"count":count,"columns":columns,"rows":rows,"audioIndex":audio}))
    }

    pub(in crate::player::player_view) fn control_wall(
        &mut self,
        plugin: &str,
        action: &str,
        sources: Option<(openplayer_plugin_sdk::View, Vec<String>)>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if let Some((spec, urls)) = sources {
            ensure!(
                index < urls.len() && urls.len() <= MAX_VIDEO_SESSIONS,
                "Invalid wall layout"
            );
            self.open_guest_view(plugin.into(), action.into(), spec, ViewEvent::Open, cx);
            ensure!(
                self.plugins
                    .view
                    .as_ref()
                    .is_some_and(|s| s.plugin == plugin && s.sessions_allowed),
                "Wall unavailable"
            );
            self.add_sources(urls, true, cx)?;
        }
        let session = self
            .plugins
            .view
            .as_ref()
            .filter(|s| s.plugin == plugin && s.sessions_allowed)
            .context("No active wall")?;
        let id = session
            .wall
            .feeds
            .get(index)
            .context("Invalid audio index")?
            .id;
        self.session_command(Cmd::Focus { id: Some(id) }, cx)
    }

    pub(in crate::player::player_view) fn drop_wall_files(
        &mut self,
        paths: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .plugins
            .view
            .as_ref()
            .is_some_and(|s| s.sessions_allowed)
        {
            return false;
        }
        let sources = paths
            .iter()
            .filter(|p| p.is_absolute())
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if let Err(e) = self.add_sources(sources, false, cx)
            && let Some(v) = &mut self.plugins.view
        {
            v.notice = Some(e.to_string());
        }
        cx.notify();
        true
    }

    // Keep the pressed point anchored in the client area. GPUI already owns
    // capture, so this also works when Windows declines a native move loop.
    #[cfg(windows)]
    pub(in crate::player::player_view) fn move_wall_window(
        &mut self,
        window: &Window,
        delta: gpui::Point<gpui::Pixels>,
        crossed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        use windows_sys::Win32::{
            Foundation::RECT,
            UI::WindowsAndMessaging::{
                GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
            },
        };
        let Some(s) = self
            .plugins
            .view
            .as_mut()
            .filter(|s| !s.wall.feeds.is_empty())
        else {
            return false;
        };
        if window.is_fullscreen() {
            self.drag_origin = None;
            return true;
        }
        // Let Windows handle restoring and dragging a maximized window.
        if window.is_maximized() {
            return false;
        }
        if !crossed && !s.wall.moving_window {
            return false;
        }
        let Ok(handle) = crate::player::hwnd(window) else {
            return false;
        };
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(handle as _, &mut rect) } == 0 {
            return false;
        }
        let scale = window.scale_factor();
        let dx = (f32::from(delta.x) * scale).round() as i32;
        let dy = (f32::from(delta.y) * scale).round() as i32;
        if dx == 0 && dy == 0 {
            return true;
        }
        s.wall.moving_window = true;
        // SetWindowPos synchronously re-enters the platform message handler.
        // Run it after releasing GPUI's borrow of the view and window.
        cx.spawn(async move |view, _| {
            if view.upgrade().is_some() {
                unsafe {
                    SetWindowPos(
                        handle as _,
                        std::ptr::null_mut(),
                        rect.left + dx,
                        rect.top + dy,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                    );
                }
            }
        })
        .detach();
        true
    }

    pub(in crate::player::player_view) fn finish_wall_drag(
        &mut self,
        pos: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.plugins.view.as_mut() else {
            return;
        };
        let wall = &mut session.wall;
        let Some((first, start)) = wall.drag.take() else {
            return;
        };
        let delta = pos - start;
        if f32::from(delta.x).hypot(f32::from(delta.y)) < 6. || wall.zoom.is_some() {
            return;
        }
        if let Some(&(second, _)) = wall.tiles.iter().find(|(_, bounds)| bounds.contains(&pos))
            && first != second
        {
            let _ = self.session_command(Cmd::Swap { first, second }, cx);
        }
        cx.notify();
    }

    pub(in crate::player::player_view) fn wall_playing(&self) -> bool {
        self.plugins
            .view
            .as_ref()
            .is_some_and(|session| session.wall.feeds.iter().any(Feed::playing))
    }

    pub(in crate::player::player_view) fn empty_wall(&self) -> bool {
        self.plugins
            .view
            .as_ref()
            .is_some_and(|s| s.sessions_allowed && s.wall.feeds.is_empty())
    }

    pub(in crate::player::player_view) fn wall_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        action: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.plugins.view.as_mut() else {
            return false;
        };
        let wall = &mut s.wall;
        let n = wall.feeds.len();
        if n == 0 {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            if wall.menu.take().is_none() && wall.zoom.take().is_none() {
                if window.is_fullscreen() {
                    self.toggle_fullscreen(window, cx);
                } else {
                    s.collapsed = !s.collapsed;
                    self.focus.focus(window, cx);
                }
            }
            cx.notify();
            return true;
        }
        let i = wall
            .zoom
            .or(wall.selected)
            .and_then(|id| wall.index(id).ok())
            .unwrap_or(0);
        let feed = &wall.feeds[i];
        let modifiers = event.keystroke.modifiers;
        let cmd = match action {
            Some("seekBackward" | "seekForward" | "volumeDown" | "volumeUp") => {
                match action {
                    Some("seekBackward") => feed.seek_by(-5),
                    Some("seekForward") => feed.seek_by(5),
                    Some("volumeDown") => feed.adjust_volume(-5),
                    _ => feed.adjust_volume(5),
                }
                if !self.ui.quiet_keyboard {
                    self.activity(cx);
                }
                cx.notify();
                return true;
            }
            Some("toggleFullscreen") => {
                if !event.is_held {
                    self.toggle_fullscreen(window, cx);
                }
                return true;
            }
            Some("togglePlayback") if !event.is_held => Cmd::Pause {
                id: Some(feed.id),
                paused: !feed.tx.borrow().paused,
            },
            _ if !event.is_held && modifiers.shift && matches!(key, "space" | " ") => Cmd::Pause {
                id: None,
                paused: wall.feeds.iter().any(|f| !f.tx.borrow().paused),
            },
            _ if modifiers.control && matches!(key, "left" | "right" | "up" | "down") => {
                let j = neighbor(i, n, wall.stride.max(1), key);
                let id = wall.feeds[j].id;
                if wall.zoom.is_some() {
                    wall.zoom = Some(id);
                }
                Cmd::Focus { id: Some(id) }
            }
            _ => return false,
        };
        let _ = self.session_command(cmd, cx);
        self.activity(cx);
        true
    }
    fn wall_volume(&mut self, id: u32, ev: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let y = match ev.delta {
            gpui::ScrollDelta::Pixels(d) => f32::from(d.y),
            gpui::ScrollDelta::Lines(d) | gpui::ScrollDelta::Pages(d) => d.y,
        };
        if y == 0. {
            return;
        }
        let Some(session) = &mut self.plugins.view else {
            return;
        };
        let wall = &mut session.wall;
        let Ok(i) = wall.index(id) else {
            return;
        };
        wall.feeds[i].adjust_volume(5 * y.signum() as i16);
        let _ = wall.command(Cmd::Focus { id: Some(id) });
        self.activity(cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn session_command(&mut self, cmd: Cmd, cx: &mut Context<Self>) -> Result<()> {
        let session = self.plugins.view.as_mut().context("Closed view")?;
        match cmd {
            Cmd::PickFiles => {
                let identity = session.identity.clone();
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: None,
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = paths.await {
                        let _ = this.update(cx, |this, cx| {
                            if this.matches_guest(&identity) {
                                let sources = paths
                                    .into_iter()
                                    .filter(|p| p.is_absolute())
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .collect();
                                if let Err(err) = this.add_sources(sources, false, cx)
                                    && let Some(s) = &mut this.plugins.view
                                {
                                    s.notice = Some(err.to_string());
                                }
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            Cmd::Add { urls } => self.add_sources(urls, true, cx)?,
            _ => {
                let publish = matches!(
                    cmd,
                    Cmd::Close { .. }
                        | Cmd::Subscribe { enabled: true }
                        | Cmd::Swap { .. }
                        | Cmd::Focus { .. }
                );
                session.wall.command(cmd)?;
                if publish && session.wall.subscribed {
                    session.wall.last_event = None;
                    self.send_session_snapshot(cx);
                }
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn add_sources(
        &mut self,
        sources: Vec<String>,
        network: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        if sources.is_empty() {
            return Ok(());
        }
        let session = self.plugins.view.as_mut().context("Closed view")?;
        let wall = &mut session.wall;
        ensure!(
            wall.feeds.len() + sources.len() <= MAX_VIDEO_SESSIONS,
            "{}",
            self.ui.label("plugins.tooManySources")
        );
        let first = wall.feeds.is_empty();
        let (tx, mut rx) = mpsc::channel(1);
        let sender = wall.wake.as_ref().unwrap_or(&tx);
        let mut pending = Vec::new();
        for source in sources {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            pending.push(Feed::start(
                id,
                source,
                network,
                first && pending.is_empty(),
                #[cfg(windows)]
                self.video_adapter,
                sender.clone(),
            )?);
        }
        if first {
            wall.selected = pending.first().map(|f| f.id);
        }
        wall.feeds.extend(pending);
        wall.last_event = None;
        wall.zoom = None;
        if first {
            wall.wake = Some(tx);
            let identity = session.identity.clone();
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_some() {
                    if this
                        .update(cx, |this, cx| {
                            if !this.matches_guest(&identity) {
                                return false;
                            }
                            let hidden = this.plugins.view.as_ref().is_some_and(|v| {
                                !v.wall.feeds.is_empty()
                                    && v.wall.feeds.iter().all(|f| f.tx.borrow().size == (0, 0))
                            });
                            if !hidden {
                                this.send_session_snapshot(cx);
                                cx.notify();
                            }
                            true
                        })
                        .ok()
                        != Some(true)
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(12))
                        .await;
                }
            })
            .detach();
            if self.ui.playing {
                self.playback(openplayer_core::PlaybackCommand::TogglePlayback, cx);
            }
        }
        cx.notify();
        Ok(())
    }

    pub(in crate::player::player_view) fn suspend_wall_surfaces(&self) {
        if let Some(view) = &self.plugins.view {
            for feed in &view.wall.feeds {
                feed.tx.send_modify(|s| s.size = (0, 0));
            }
        }
    }

    fn send_session_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.plugins.view.as_mut() else {
            return;
        };
        let wall = &mut session.wall;
        if !wall.subscribed
            || session.working
            || session.job.is_some()
            || wall
                .last_event
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        wall.last_event = Some(Instant::now());
        let sessions = wall.feeds.iter().map(Feed::snapshot).collect();
        self.guest_event(ViewEvent::Sessions { sessions }, cx);
    }

    pub(in crate::player::player_view) fn video_grid(
        &mut self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let session = self.plugins.view.as_ref();
        self.guest_frames.retain(|id, frame| {
            let keep = session.is_some_and(|s| {
                s.wall.feeds.iter().any(|f| {
                    #[cfg(windows)]
                    if f.id == *id && f.chain().is_some() {
                        return false;
                    }
                    f.id == *id
                })
            });
            if !keep {
                let _ = window.drop_image(frame.clone());
            }
            keep
        });
        #[cfg(windows)]
        {
            let wall = session.map(|s| &s.wall);
            if let Some(renderer) = &self.renderer
                && let Err(e) = renderer.show_primary(wall.is_none_or(|w| w.feeds.is_empty()))
            {
                eprintln!("Primary video visibility: {e:#}");
            }
            let detached = self.guest_surfaces.extract_if(.., |&id, _| {
                !wall.is_some_and(|w| {
                    w.zoom.is_none_or(|z| z == id)
                        && w.feeds.iter().any(|f| f.id == id && f.chain().is_some())
                })
            });
            for (_, surface) in detached {
                surface.remove(window);
            }
        }
        let idle = self.controls_idle();
        let background = self.plugin_panel_background(&self.plugins.view.as_ref()?.plugin);
        let session = self.plugins.view.as_mut()?;
        let fullscreen = window.is_fullscreen();
        let top = if fullscreen { 0. } else { 46. };
        let width_panel = session.sidebar_width(f32::from(window.viewport_size().width));
        let wall = &mut session.wall;
        let n = wall.feeds.len();
        if n == 0 {
            return None;
        }
        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        let margin = if fullscreen || session.collapsed || vw < 680. {
            0.
        } else {
            width_panel + 20.
        };
        let w = (vw - margin).max(80.);
        let h = (vh - top).max(48.);
        let (cols, rows) = grid(n, wall.columns, wall.zoom.is_some(), w / h);
        let width = w / cols as f32;
        let height = h / rows as f32;
        if wall.zoom.is_none() {
            wall.stride = cols;
        }
        let pad = if wall.gapless { 0. } else { 2. };
        wall.tiles.clear();
        let palette = self.palette;
        let mut grid = div()
            .absolute()
            .inset_0()
            .when(!cfg!(windows), |el| el.bg(rgb(0x080a0e)))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                    #[cfg(windows)]
                    if let Some(s) = &mut this.plugins.view {
                        s.wall.moving_window = false;
                    }
                    this.drag_origin = (!window.is_fullscreen()).then_some(e.position);
                    this.last_stage_click = None;
                    this.focus.focus(window, cx);
                    this.activity(cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    this.toggle_fullscreen(window, cx);
                    cx.stop_propagation();
                }),
            );
        for (index, feed) in wall.feeds.iter().enumerate() {
            let id = feed.id;
            let visible = wall.zoom.is_none_or(|z| z == id);
            let scale = window.scale_factor();
            let size = if visible && window.visibility().is_visible() {
                (
                    ((width - pad * 2.) * scale).round().max(1.) as u32,
                    ((height - pad * 2.) * scale).round().max(1.) as u32,
                )
            } else {
                (0, 0)
            };
            feed.tx.send_if_modified(|s| {
                if s.size == size {
                    return false;
                }
                s.size = size;
                true
            });
            if !visible {
                continue;
            }
            if let Some(frame) = feed.frame()
                && let Some(old) = self.guest_frames.insert(id, frame)
            {
                let _ = window.drop_image(old);
            }
            let snap = feed.snapshot();
            let zoom = if wall.zoom.is_some() { None } else { Some(id) };
            let i = if wall.zoom.is_some() { 0 } else { index };
            let x = width * (i % cols) as f32 + pad;
            let y = height * (i / cols) as f32 + pad;
            let rect = gpui::Bounds::new(
                gpui::point(px(x), px(top + y)),
                gpui::size(
                    px((width - pad * 2.).max(1.)),
                    px((height - pad * 2.).max(1.)),
                ),
            );
            wall.tiles.push((id, rect));
            #[cfg(windows)]
            let native = if let Some(chain) = feed.chain() {
                let bounds = rect.to_device_pixels(scale);
                match crate::player::video::ViewportSurface::mount(
                    window,
                    &mut self.guest_surfaces,
                    id,
                    chain,
                    bounds,
                ) {
                    Ok(()) => true,
                    Err(e) => {
                        eprintln!("Attach video viewport: {e:#}");
                        feed.tx.send_if_modified(|s| {
                            if s.software {
                                return false;
                            }
                            s.software = true;
                            s.retry += 1;
                            true
                        });
                        false
                    }
                }
            } else {
                false
            };
            #[cfg(not(windows))]
            let native = false;
            let mut tile = div()
                .id(("viewport", id as usize))
                .absolute()
                .left(px(x))
                .top(rect.origin.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .overflow_hidden()
                .rounded(px(if wall.gapless { 0. } else { 6. }))
                .when(!native, |el| el.bg(rgb(0x101419)))
                .when(
                    !wall.gapless || (!idle && wall.selected == Some(id)),
                    |el| el.border_1(),
                )
                .border_color(if wall.selected == Some(id) {
                    palette.accent
                } else {
                    palette.line
                })
                .cursor_pointer()
                .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                .on_scroll(cx.listener(move |this, ev, _, cx| this.wall_volume(id, ev, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.plugins.view {
                            s.wall.menu = (s.wall.menu != Some(id)).then_some(id);
                        }
                        this.activity(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                        if let Some(s) = &mut this.plugins.view {
                            // A normal drag bubbles to the window-move handler.
                            let swap = (e.modifiers.shift || window.is_fullscreen())
                                && s.wall.zoom.is_none();
                            s.wall.drag = swap.then_some((id, e.position));
                            s.wall.menu = None;
                            if swap {
                                this.drag_origin = None;
                                this.focus.focus(window, cx);
                                this.activity(cx);
                                cx.stop_propagation();
                            }
                        }
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    #[cfg(windows)]
                    if this
                        .plugins
                        .view
                        .as_ref()
                        .is_some_and(|s| s.wall.moving_window)
                    {
                        return;
                    }
                    let cmd = if event.click_count() > 1 {
                        Cmd::Zoom { id: zoom }
                    } else {
                        Cmd::Focus { id: Some(id) }
                    };
                    let _ = this.session_command(cmd, cx);
                }));
            if let Some(image) = self.guest_frames.get(&id) {
                tile = tile.child(img(image.clone()).absolute().inset_0().size_full());
            }
            let status = self.ui.label(match snap.state {
                State::Connecting => "plugins.feedConnecting",
                State::Playing => "plugins.feedPlaying",
                State::Paused => "plugins.feedPaused",
                State::Reconnecting => "plugins.feedReconnecting",
                State::Ended => "plugins.feedEnded",
                State::Failed => "plugins.feedFailed",
            });
            let hovered = rect.contains(&window.mouse_position());
            let menu = wall.menu == Some(id);
            let stats = feed.stats();
            let status = if matches!(snap.state, State::Failed | State::Reconnecting) {
                self.ui.label(if feed.network {
                    "plugins.feedOffline"
                } else if stats.decode_error {
                    "plugins.feedDecodeError"
                } else {
                    "plugins.feedUnsupported"
                })
            } else {
                status
            };
            if !idle || wall.stats || !matches!(snap.state, State::Playing) {
                let mut badge = div()
                    .absolute()
                    .top_1()
                    .left_1()
                    .max_w_full()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .text_size(px(11.))
                    .text_color(palette.text)
                    .bg(background)
                    .flex()
                    .flex_col()
                    .gap_1();
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(format!("{:02}   {status}", index + 1));
                if snap.audible {
                    line = line.child(icon("volume", palette.accent, 13.));
                    if let Some(vol) = feed.tx.borrow().volume {
                        line = line.child(format!("{vol}%"));
                    }
                }
                badge = badge.child(line);
                if wall.stats && snap.width > 0 {
                    badge = badge
                        .child(format!(
                            "{}×{}  ·  {} / {}",
                            snap.width,
                            snap.height,
                            stats.decoder,
                            if stats.gpu { "D3D11" } else { "SW" }
                        ))
                        .child(format!(
                            "{:.1} / {} fps  ·  {} {}",
                            stats.submitted,
                            snap.fps,
                            self.ui.label("plugins.drops"),
                            stats.drops
                        ));
                    if width > 235. {
                        badge = badge.child(format!(
                            "{:.1} Mb/s  ·  {:.1}s",
                            snap.bitrate as f64 / 1e6,
                            snap.buffered_ms as f64 / 1000.
                        ));
                    }
                }
                tile = tile.child(badge);
            }
            if !menu && (idle || !hovered) && !matches!(snap.state, State::Failed | State::Ended) {
                grid = grid.child(tile);
                continue;
            }
            let paused = feed.tx.borrow().paused;
            let mut controls = div()
                .absolute()
                .bottom_1()
                .right_1()
                .flex()
                .rounded(px(10.))
                .p_1()
                .bg(background)
                .when(menu, |el| {
                    el.flex_col().min_w(px(116.)).max_h(rect.size.height)
                })
                .when(!menu, |el| el.flex_wrap().max_w_full());
            let actions = [
                (
                    if snap.audible {
                        "plugins.muteFeed"
                    } else {
                        "plugins.listenFeed"
                    },
                    Cmd::Focus {
                        id: (!snap.audible).then_some(id),
                    },
                ),
                (
                    if paused {
                        "plugins.feedPlay"
                    } else {
                        "plugins.feedPause"
                    },
                    Cmd::Pause {
                        id: Some(id),
                        paused: !paused,
                    },
                ),
                ("plugins.retryFeed", Cmd::Retry { id }),
                (
                    if zoom.is_none() {
                        "plugins.restoreFeed"
                    } else {
                        "plugins.zoomFeed"
                    },
                    Cmd::Zoom { id: zoom },
                ),
                ("plugins.closeFeed", Cmd::Close { id: Some(id) }),
            ];
            for ((key, cmd), glyph) in actions.into_iter().zip([
                if snap.audible {
                    "volume"
                } else {
                    "volumeMuted"
                },
                if paused { "play" } else { "pause" },
                "restart",
                if zoom.is_none() {
                    "restore"
                } else {
                    "maximize"
                },
                "close",
            ]) {
                let label = self.ui.label(key);
                let button = icon_button_box((key, id as usize), palette, false)
                    .size(px(if width < 195. { 24. } else { 31. }))
                    .cursor_pointer()
                    .child(icon(
                        glyph,
                        if glyph == "close" {
                            palette.danger
                        } else {
                            palette.text
                        },
                        15.,
                    ))
                    .when(menu, |el| {
                        el.w_full()
                            .justify_start()
                            .px_2()
                            .gap_2()
                            .text_color(palette.text)
                            .text_size(px(12.))
                            .child(label.clone())
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let _ = this.session_command(cmd.clone(), cx);
                    }));
                controls = controls.child(if menu {
                    button
                } else {
                    tooltip(button, label, palette)
                });
            }
            tile = tile.child(controls);
            grid = grid.child(tile);
        }
        Some(grid)
    }
}

fn grid(n: usize, columns: u8, zoom: bool, aspect: f32) -> (usize, usize) {
    if zoom {
        return (1, 1);
    }
    let cols = if columns == 0 && matches!(n, 4 | 9 | 16) {
        n.isqrt()
    } else if columns > 0 {
        usize::from(columns).min(n)
    } else {
        (1..=n.min(4))
            .min_by_key(|&c| {
                let rows = n.div_ceil(c);
                let ratio = aspect * rows as f32 / c as f32;
                (((ratio / (16. / 9.)).ln().abs() + 0.28 * (rows * c - n) as f32) * 1000.) as usize
            })
            .unwrap_or(1)
    };
    (cols, n.div_ceil(cols))
}

#[test]
fn grid_preserves_all_sources() {
    for n in 1..=16 {
        let (w, h) = grid(n, 0, false, 16. / 9.);
        assert!(w * h >= n && w <= 4);
        if matches!(n, 1 | 4 | 9 | 16) {
            assert_eq!(w, h);
        }
        assert_eq!(grid(n, 4, true, 1.), (1, 1));
    }
}
#[cfg(all(test, windows))]
impl PlayerView {
    pub(super) fn check_wall_gestures(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let send =
            |this: &mut Self, key: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                this.keyboard(
                    &gpui::KeyDownEvent {
                        keystroke: gpui::Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    window,
                    cx,
                );
            };
        let wall = &self.plugins.view.as_ref().unwrap().wall;
        let first = wall.feeds[0].id;
        let second = wall.feeds[1].id;
        send(self, "down", w, cx);
        let wall = &self.plugins.view.as_ref().unwrap().wall;
        ensure!(
            wall.feeds[0].tx.borrow().volume == Some(95)
                && wall.feeds[0].snapshot().audible
                && wall.feeds[1].tx.borrow().volume.is_none(),
            "volume affected another view"
        );
        send(self, "up", w, cx);
        ensure!(
            self.plugins.view.as_ref().unwrap().wall.feeds[0]
                .tx
                .borrow()
                .volume
                == Some(100),
            "volume up"
        );
        send(self, "ctrl-right", w, cx);
        ensure!(
            self.plugins.view.as_ref().unwrap().wall.feeds[1]
                .snapshot()
                .audible,
            "Ctrl+Right audio focus"
        );
        send(self, "space", w, cx);
        ensure!(
            self.plugins.view.as_ref().unwrap().wall.feeds[1]
                .tx
                .borrow()
                .paused,
            "space"
        );
        send(self, "shift-space", w, cx);
        ensure!(
            self.plugins
                .view
                .as_ref()
                .unwrap()
                .wall
                .feeds
                .iter()
                .all(|f| f.tx.borrow().paused),
            "pause group"
        );
        send(self, "shift-space", w, cx);
        self.session_command(Cmd::Zoom { id: Some(second) }, cx)?;
        send(self, "escape", w, cx);
        let s = self.plugins.view.as_mut().context("escape closed wall")?;
        ensure!(s.wall.zoom.is_none(), "restore");
        s.resizing = true;
        self.drag_sidebar(800., 1280., cx);
        self.finish_sidebar();
        let s = self.plugins.view.as_mut().unwrap();
        ensure!(
            s.width == 472.
                && self
                    .controller
                    .plugin_preference(&format!("sidebar:{}", s.plugin))
                    .as_deref()
                    == Some("472"),
            "width"
        );
        s.resizing = true;
        self.drag_sidebar(924., 1280., cx);
        self.finish_sidebar();
        let wall = &mut self.plugins.view.as_mut().unwrap().wall;
        let end = wall.tiles[1].1.center();
        wall.drag = Some((first, wall.tiles[0].1.center()));
        self.finish_wall_drag(end, cx);
        ensure!(
            self.plugins.view.as_ref().unwrap().wall.feeds[0].id == second,
            "drag swap"
        );
        self.session_command(Cmd::Close { id: Some(second) }, cx)?;
        ensure!(
            self.plugins.view.as_ref().unwrap().wall.feeds[0]
                .snapshot()
                .audible,
            "handoff"
        );
        self.session_command(Cmd::Focus { id: None }, cx)?;
        self.session_command(Cmd::Close { id: Some(first) }, cx)?;
        ensure!(
            self.plugins
                .view
                .as_ref()
                .unwrap()
                .wall
                .feeds
                .iter()
                .all(|f| !f.snapshot().audible),
            "explicit mute"
        );
        let id = self.plugins.view.as_ref().unwrap().wall.feeds[0].id;
        self.session_command(Cmd::Focus { id: Some(id) }, cx)?;
        eprintln!("CADENCE keyboard / drag / sidebar / audio handoff ok");
        Ok(())
    }
}
#[test]
fn directional_selection_respects_partial_rows() {
    assert_eq!(neighbor(1, 5, 3, "up"), 4);
    assert_eq!(neighbor(2, 5, 3, "down"), 2);
    assert_eq!(neighbor(4, 5, 3, "right"), 0);
    assert_eq!(neighbor(0, 5, 3, "left"), 4);
    for n in 1..=16 {
        for i in 0..n {
            for cols in 1..=4 {
                for dir in ["left", "right", "up", "down"] {
                    assert!(neighbor(i, n, cols, dir) < n);
                }
            }
        }
    }
}
