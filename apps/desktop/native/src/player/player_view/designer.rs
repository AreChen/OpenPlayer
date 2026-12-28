//! Native editor. The owner only borrows the preview, never the persistent settings.
mod library;
mod view;
use super::{
    PlayerView,
    quick_open::address::{AddressInput, input_field},
};
use crate::{
    player::{
        theme::{
            self, Palette,
            design::{self, Details},
            icon,
            picker::hex,
        },
        widgets::{disabled, item_id, text_button},
    },
    plugins::PluginRegistry,
};
use anyhow::Result;
use gpui::{
    AnyWindowHandle, Bounds, Context, Div, Entity, IntoElement, PathPromptOptions, Render,
    SharedString, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, size,
};
use openplayer_plugin_runtime::{catalog::LocalPackage, theme::ThemeBundle};
use openplayer_plugin_sdk::theme::{Appearance, COLORS, ThemeKind};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

type Input = Entity<AddressInput>;

pub(super) struct Session {
    window: Option<AnyWindowHandle>,
    token: Arc<()>,
    id: String,
    form: [Input; 5],
    code: Input,
    initial: Arc<ThemeBundle>,
    draft: Arc<ThemeBundle>,
    history: Vec<Arc<ThemeBundle>>,
    future: Vec<Arc<ThemeBundle>>,
    drag: Option<Arc<ThemeBundle>>,
    kind: ThemeKind,
    live: bool,
    busy: bool,
    tab: usize,
    scene: usize,
    key: String,
    slot: String,
    thumbnail: Option<Arc<gpui::RenderImage>>,
    thumbnail_task: Option<gpui::Task<()>>,
    original: bool,
    status: String,
    slots: Vec<String>,
    library: library::Library,
}
impl Session {
    fn details(&self, cx: &Context<PlayerView>) -> Details {
        let [name, version, author, description, license] = self
            .form
            .each_ref()
            .map(|f| f.read(cx).text().trim().to_string());
        Details {
            id: self.id.clone(),
            name,
            version,
            author,
            description,
            license,
        }
    }
    fn edit(&mut self, change: impl FnOnce(&mut ThemeBundle)) {
        let mut next = (*self.draft).clone();
        change(&mut next);
        self.push(Arc::new(next));
    }
    fn push(&mut self, next: Arc<ThemeBundle>) {
        self.history
            .push(self.drag.take().unwrap_or_else(|| self.draft.clone()));
        if self.history.len() > 40 {
            self.history.remove(0);
        }
        self.future.clear();
        self.draft = next;
    }
    fn sync(&mut self, cx: &mut Context<PlayerView>) {
        let p = design::palette(&self.draft);
        self.code = AddressInput::inline(hex(design::value(p, &self.key), true), cx);
    }
}
struct Editor {
    owner: WeakEntity<PlayerView>,
    token: Arc<()>,
}
impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self
            .owner
            .update(cx, |v, cx| {
                v.designer
                    .as_ref()
                    .filter(|s| Arc::ptr_eq(&s.token, &self.token))
                    .map(|s| s.render(v, window, cx))
            })
            .ok()
            .flatten();
        if body.is_none() {
            window.remove_window();
        }
        div().size_full().children(body)
    }
}

impl PlayerView {
    pub(super) fn open_designer(&mut self, cx: &mut Context<Self>) {
        if self.control.editing_theme() {
            return;
        }
        if let Some(s) = &self.designer {
            if let Some(w) = s.window {
                let _ = w.update(cx, |_, window, _| window.activate_window());
            }
            return;
        }
        self.end_trial(cx);
        let Some(base) = self.ui.choice.active(self.ui.system_light, &self.ui.themes) else {
            return;
        };
        let mut start = (*base.bundle).clone();
        start.theme.kind = ThemeKind::Complete;
        start.assets.remove("preview.webp");
        let mut slots = theme::keys();
        let attribution = |bundle: &mut ThemeBundle, id: &str, license: &str| {
            if let Some(m) = self.plugins.registry.as_ref().and_then(|r| r.plugin(id)) {
                design::credit(
                    bundle,
                    &format!("{} {} {}", id, m.version, m.author.as_deref().unwrap_or("")),
                    license,
                );
            }
        };
        attribution(&mut start, &base.id, &base.bundle.theme.license);
        if let Some(pack) = self
            .ui
            .themes
            .iter()
            .find(|t| self.ui.choice.icons.as_ref() == Some(&t.id))
        {
            design::merge_icons(&mut start, &pack.bundle);
            attribution(&mut start, &pack.id, &pack.bundle.theme.license);
            if let Some(notice) = pack.bundle.assets.get("LICENSE") {
                design::credit(&mut start, &pack.id, &String::from_utf8_lossy(notice));
            }
        }
        if let Some(accent) = &self.ui.accent_override {
            start.theme.colors.insert("accent".into(), accent.clone());
        }
        if self.ui.opacity_custom[0] {
            start.theme.controls.titlebar_opacity = Some(self.ui.titlebar_opacity as f32);
        }
        if self.ui.opacity_custom[1] {
            start.theme.controls.transport_opacity = Some(self.ui.transport_opacity as f32);
        }
        if self.ui.choice.panel_opacity.is_some() {
            start.theme.controls.panel_opacity = self.ui.choice.panel_opacity;
        }
        if let Some(reg) = &self.plugins.registry {
            for m in reg.plugins().filter(|m| reg.theme(&m.id).is_none()) {
                for key in ["icon", "toolbar"] {
                    slots.push(format!("plugin:{}:{key}", m.id));
                }
            }
        }
        slots.extend(start.theme.icons.keys().cloned());
        slots.retain(|k| !matches!(k.as_str(), "logo" | "appIcon" | "aboutLogo"));
        slots.sort();
        slots.dedup();
        slots.splice(
            0..0,
            ["logo".to_string(), "appIcon".into(), "aboutLogo".into()],
        );
        let suffix = format!(" · {}", self.ui.label("design.copy"));
        let meta = Details::personal(
            format!("{}{suffix}", base.name.trim_end_matches(&suffix)),
            start.theme.license.clone(),
        );
        let form = [
            meta.name,
            meta.version,
            meta.author,
            meta.description,
            meta.license,
        ]
        .map(|v| AddressInput::inline(v, cx));
        let token = Arc::new(());
        let initial = Arc::new(start);
        let code = AddressInput::inline(hex(self.palette.accent, true), cx);
        self.designer = Some(Session {
            token: token.clone(),
            id: meta.id,
            window: None,
            form,
            code,
            initial: initial.clone(),
            draft: initial,
            history: vec![],
            future: vec![],
            drag: None,
            kind: ThemeKind::Complete,
            live: false,
            busy: false,
            tab: 0,
            scene: 0,
            key: "accent".into(),
            slot: "logo".into(),
            thumbnail: None,
            thumbnail_task: None,
            original: true,
            status: String::new(),
            slots,
            library: library::Library::new(self, cx),
        });
        let owner = cx.weak_entity();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1112.), px(740.)),
                cx,
            ))),
            window_min_size: Some(size(px(720.), px(480.))),
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            // GNOME matches this to dev.openplayer.app.desktop for the dock icon and name.
            #[cfg(target_os = "linux")]
            app_id: Some("dev.openplayer.app".into()),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            #[cfg(not(windows))]
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            titlebar: Some(TitlebarOptions {
                appears_transparent: true,
                title: Some(self.ui.label("design.designer")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let task = cx.open_window(options, move |window, cx| {
            #[cfg(target_os = "macos")]
            window.set_native_titlebar_visibility(false);
            #[cfg(windows)]
            crate::player::window_corners::attach(window);
            if let Some(parent) = owner.upgrade() {
                let _ = owner.update(cx, |v, _| {
                    if let Some(s) = &mut v.designer {
                        s.window = Some(window.window_handle());
                    }
                });
                return cx.new(|cx| {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                    cx.on_release(|e: &mut Editor, cx| {
                        let _ = e.owner.update(cx, |v, cx| {
                            if v.designer
                                .as_ref()
                                .is_some_and(|s| Arc::ptr_eq(&s.token, &e.token))
                            {
                                if let Some(mut s) = v.designer.take() {
                                    s.library.clear(cx);
                                    if let Some(img) = s.thumbnail.take() {
                                        cx.drop_image(img, None);
                                    }
                                }
                                v.preview_design(cx);
                            }
                        });
                    })
                    .detach();
                    Editor { owner, token }
                });
            }
            window.remove_window();
            cx.new(|_| Editor { owner, token })
        });
        cx.spawn(async move |v, cx| {
            if let Err(err) = task.await {
                let _ = v.update(cx, |v, cx| {
                    v.designer = None;
                    v.video_error = Some(err.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn refresh_design_icon(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.designer.as_mut() else {
            return;
        };
        if let Some(old) = s.thumbnail.take() {
            cx.drop_image(old, None);
        }
        s.thumbnail_task = None;
        if s.tab != 2 || !s.draft.theme.icons.contains_key(&s.slot) {
            return;
        }
        let draft = s.draft.clone();
        let slot = s.slot.clone();
        let job = cx.background_executor().spawn(async move {
            let tint =
                (!draft.theme.multicolor.contains(&slot)).then(|| design::palette(&draft).accent);
            let image = draft.render(&slot, 144).ok()?;
            Some(Arc::new(gpui::RenderImage::new([image::Frame::new(
                theme::icons::paint(image, tint, true),
            )])))
        });
        s.thumbnail_task = Some(cx.spawn(async move |owner, cx| {
            let image = job.await;
            let _ = owner.update(cx, |v, cx| {
                if let Some(s) = &mut v.designer {
                    s.thumbnail = image;
                    cx.notify();
                }
            });
        }));
    }
    fn preview_design(&mut self, cx: &mut Context<Self>) {
        self.refresh_design_icon(cx);
        let preview = self
            .designer
            .as_ref()
            .filter(|d| d.live)
            .map(|d| d.draft.clone());
        if preview.is_some() || self.ui.preview_theme.is_some() {
            self.controller.preview_theme(preview);
            self.apply(self.controller.snapshot(), cx, true);
        }
        cx.notify();
    }

    fn design_action(&mut self, action: &str, arg: &str, cx: &mut Context<Self>) {
        let Some(s) = self.designer.as_mut() else {
            return;
        };
        if s.busy {
            return;
        }
        s.status.clear();
        let index = arg.parse::<usize>().unwrap_or_default();
        match action {
            "source" => {
                if let Some(pack) = self
                    .ui
                    .themes
                    .iter()
                    .find(|t| t.id == arg && !t.bundle.theme.icons.is_empty())
                    .cloned()
                {
                    self.choose_source(Some(pack), cx);
                } else if arg.is_empty() {
                    self.choose_source(None, cx);
                }
                return;
            }
            "tab" => s.tab = index,
            "scene" => s.scene = index,
            "pick" => {
                s.key = arg.into();
                s.tab = 0;
            }
            "slot" => {
                s.slot = arg.into();
                s.original = s.draft.theme.multicolor.contains(&s.slot)
                    || !s.draft.theme.icons.contains_key(&s.slot);
            }
            "kind" => {
                s.kind = [
                    ThemeKind::Complete,
                    ThemeKind::Colors,
                    ThemeKind::Icons,
                    ThemeKind::Mixed,
                ][index]
            }
            "undo" => {
                if let Some(old) = s.history.pop() {
                    s.future.push(std::mem::replace(&mut s.draft, old));
                }
            }
            "redo" => {
                if let Some(next) = s.future.pop() {
                    s.history.push(std::mem::replace(&mut s.draft, next));
                }
            }
            "reset" => s.push(s.initial.clone()),
            "live" => s.live = !s.live,
            "repair" => s.edit(design::repair),
            "light" | "dark" => s.edit(|b| {
                b.theme.appearance = if action == "light" {
                    Appearance::Light
                } else {
                    Appearance::Dark
                }
            }),
            "control" => s.edit(|b| view::adjust(b, arg)),
            "original" => {
                s.original = !s.original;
                let key = s.slot.clone();
                let keep = s.original;
                if s.draft.theme.icons.contains_key(&key) {
                    s.edit(|b| {
                        b.theme.multicolor.retain(|k| k != &key);
                        if keep {
                            b.theme.multicolor.push(key);
                        }
                    });
                }
            }
            "resetItem" => {
                let key = s.key.clone();
                let slot = s.slot.clone();
                let icons = s.tab == 2;
                s.edit(|b| {
                    if icons {
                        b.theme.icons.remove(&slot);
                        b.prune();
                    } else {
                        b.theme.colors.remove(&key);
                    }
                });
            }
            "apply" => {
                let raw = s.code.read(cx).text().trim();
                let Some(c) = theme::parse(raw).or_else(|| theme::picker::exact(raw)) else {
                    s.status = self
                        .ui
                        .label("settings.appearance.invalidAccent")
                        .to_string();
                    cx.notify();
                    return;
                };
                let key = s.key.clone();
                s.edit(|b| {
                    b.theme.colors.insert(key, hex(c, true));
                });
            }
            "import" => {
                self.pick_design_icon(None, cx);
                return;
            }
            "save" | "export" => {
                self.finish_design(action == "save", cx);
                return;
            }
            _ => return,
        }
        if matches!(action, "undo" | "redo" | "reset" | "resetItem") {
            s.original = !s.draft.theme.icons.contains_key(&s.slot)
                || s.draft.theme.multicolor.contains(&s.slot);
        }
        s.sync(cx);
        if matches!(action, "scene" | "tab" | "pick" | "slot" | "kind") {
            self.refresh_design_icon(cx);
            cx.notify();
        } else {
            self.preview_design(cx);
        }
    }
    fn pick_design_icon(&mut self, selection: Option<library::Selection>, cx: &mut Context<Self>) {
        let Some(s) = self.designer.as_mut() else {
            return;
        };
        let token = s.token.clone();
        let mut draft = (*s.draft).clone();
        let slot = s.slot.clone();
        let original = s.original;
        s.busy = true;
        let file = selection.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            })
        });
        cx.spawn(async move |owner, cx| {
            let paths = if let Some(f) = file {
                Some(f.await)
            } else {
                None
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    if let Some(choice) = selection {
                        choice.apply(&mut draft, &slot)?;
                        return Ok(Some(draft));
                    }
                    let Some(path) = paths
                        .expect("file picker or library")
                        .ok()
                        .transpose()?
                        .flatten()
                        .and_then(|v| v.into_iter().next())
                    else {
                        return Ok::<_, anyhow::Error>(None);
                    };
                    draft.import_icon(&slot, &path, original)?;
                    Ok(Some(draft))
                })
                .await;
            let _ = owner.update(cx, |v, cx| {
                let Some(s) = v
                    .designer
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.token, &token))
                else {
                    return;
                };
                s.busy = false;
                match result {
                    Ok(Some(d)) => {
                        s.status.clear();
                        s.original = d.theme.multicolor.contains(&s.slot);
                        s.push(Arc::new(d));
                    }
                    Ok(None) => {}
                    Err(e) => s.status = format!("{e:#}"),
                }
                v.preview_design(cx);
            });
        })
        .detach();
    }

    fn finish_design(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(s) = self.designer.as_mut() else {
            return;
        };
        let mut meta = s.details(cx);
        if let Err(err) = meta.manifest() {
            s.status = err.to_string();
            cx.notify();
            return;
        }
        if self.plugins.busy {
            s.status = self.ui.label("design.import").to_string();
            cx.notify();
            return;
        }
        let token = s.token.clone();
        let draft = s.draft.clone();
        let kind = s.kind;
        let root = self.controller.plugin_directory();
        let file = format!("{}-{}.opplugin", meta.id, meta.version);
        let choose = (!save).then(|| {
            cx.prompt_for_new_path(
                &dirs::download_dir().unwrap_or_else(std::env::temp_dir),
                Some(&file),
            )
        });
        s.busy = true;
        if save {
            self.plugins.busy = true;
        }
        cx.notify();
        cx.spawn(async move |owner, cx| {
            let path = if let Some(pick) = choose {
                pick.await.ok().and_then(|r| r.ok()).flatten()
            } else {
                None
            };
            let build = meta.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if !save {
                        let Some(mut path) = path else {
                            return Ok(None);
                        };
                        if path.extension().is_none() {
                            path.set_extension("opplugin");
                        }
                        design::package(&draft, &build, kind, &path)?;
                        Ok(Some((None, path)))
                    } else {
                        let (registry, key) = install(&root, &build, &draft, kind)?;
                        Ok::<_, anyhow::Error>(Some((Some((registry, key)), PathBuf::new())))
                    }
                })
                .await;
            let _ = owner.update(cx, move |v, cx| {
                if save {
                    v.plugins.busy = false;
                }
                let same = v
                    .designer
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.token, &token));
                let mut message = String::new();
                let success = matches!(result, Ok(Some(_)));
                match result {
                    Ok(Some((Some((registry, key)), _))) => {
                        v.controller.set_plugin_enabled(&key, true);
                        v.replace_plugin_registry(registry, cx);
                        if same {
                            if let Some(s) = v.designer.as_mut() {
                                s.live = false;
                            }
                            let mut choice = v.ui.choice.clone();
                            if kind == ThemeKind::Icons {
                                choice.icons = Some(meta.id.clone());
                            } else {
                                choice.selected = meta.id.clone();
                                if kind != ThemeKind::Colors {
                                    choice.icons = None;
                                }
                            }
                            v.send("themeChoice", json!(choice), cx);
                        }
                        message = v.ui.label("design.saved").to_string();
                    }
                    Ok(Some((None, path))) => message = path.display().to_string(),
                    Ok(None) => {}
                    Err(e) => message = format!("{e:#}"),
                }
                if same && let Some(s) = &mut v.designer {
                    s.busy = false;
                    s.status = message;
                    if success {
                        meta.increment();
                        s.form[1] = AddressInput::inline(meta.version, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn install(
    root: &std::path::Path,
    details: &Details,
    src: &ThemeBundle,
    kind: ThemeKind,
) -> Result<(PluginRegistry, String)> {
    anyhow::ensure!(
        details.id.starts_with("local.theme."),
        "Expected a personal copy"
    );
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("personal.opplugin");
    design::package(src, details, kind, &path)?;
    let local = LocalPackage::read(&path)?;
    let key = local.review()?;
    let registry = PluginRegistry::load(root);
    registry.check_local_update(local.manifest())?;
    registry.install_local(root, local)?;
    let loaded = PluginRegistry::load(root);
    anyhow::ensure!(
        loaded.approval_key(&details.id) == Some(&key),
        "Theme changed while installing"
    );
    Ok((loaded, key))
}
