//! The MCP draft is scoped to one controllable desktop. No client-supplied code or destination overwrite.
use super::super::designer;
use super::*;
use crate::player::theme::{
    self,
    design::{self, Details},
};
use crate::plugins::PluginRegistry;
use anyhow::{Context as _, Result, ensure};
use gpui::Task;
use openplayer_control::Reply;
use openplayer_plugin_runtime::{catalog::LocalPackage, theme::ThemeBundle};
use openplayer_plugin_sdk::theme::{COLORS, ThemeKind};

#[derive(Clone)]
pub(super) struct Draft {
    data: ThemeBundle,
    info: Details,
    kind: ThemeKind,
    live: bool,
}
impl Draft {
    fn from_base(bundle: &ThemeBundle, id: &str, name: &str) -> Self {
        let mut data = bundle.clone();
        let kind = data.theme.kind;
        data.theme.kind = ThemeKind::Complete;
        data.assets.remove("preview.webp");
        design::credit(&mut data, id, &bundle.theme.license);
        let info = Details::personal(format!("{name} · Copy"), bundle.theme.license.clone());
        Self {
            data,
            info,
            kind,
            live: false,
        }
    }
    fn report(&self) -> Value {
        let p = design::palette(&self.data);
        json!({"details":self.info,"kind":self.kind,"theme":self.data.theme,"preview":self.live,
            "contrast":design::ratio(p.text,p.surface),"mutedContrast":design::ratio(p.muted,p.surface),
            "bytes":self.data.assets.values().map(|v|v.len()).sum::<usize>()})
    }
    fn edit(&mut self, args: &Value, policy: &Policy) -> Result<()> {
        for (key, field) in [
            ("name", &mut self.info.name),
            ("author", &mut self.info.author),
            ("description", &mut self.info.description),
            ("license", &mut self.info.license),
            ("version", &mut self.info.version),
        ] {
            if let Some(val) = args.get(key) {
                *field = val.as_str().context("Expected text")?.to_owned();
            }
        }
        self.info.manifest()?;
        self.data.theme.license.clone_from(&self.info.license);
        if let Some(kind) = args.get("kind") {
            self.kind = serde_json::from_value(kind.clone())?;
        }
        if let Some(appearance) = args.get("appearance") {
            self.data.theme.appearance = serde_json::from_value(appearance.clone())?;
        }
        if let Some(colors) = args.get("colors") {
            for (key, c) in colors.as_object().context("Expected a color map")? {
                ensure!(COLORS.contains(&key.as_str()), "Unknown color token");
                if c.is_null() {
                    self.data.theme.colors.remove(key);
                } else {
                    self.data
                        .theme
                        .colors
                        .insert(key.clone(), c.as_str().context("Expected a color")?.into());
                }
            }
        }
        if let Some(controls) = args.get("controls") {
            let mut c = json!(self.data.theme.controls);
            for (key, v) in controls.as_object().context("Expected controls")? {
                c[key] = v.clone();
            }
            self.data.theme.controls = serde_json::from_value(c)?;
        }
        if let Some(icon) = args.get("icon") {
            let key = icon["key"].as_str().context("Expected an icon slot")?;
            match icon.get("path").context("Expected icon.path")? {
                Value::Null => {
                    self.data.theme.icons.remove(key);
                    self.data.prune();
                }
                Value::String(path) => {
                    let path = policy.resolve(path).map_err(anyhow::Error::msg)?;
                    ensure!(path.is_file(), "Expected a local icon");
                    self.data.import_icon(
                        key,
                        &path,
                        icon["original"].as_bool().unwrap_or(false),
                    )?;
                }
                _ => anyhow::bail!("Expected a local path or null"),
            }
        }
        self.data.validate()
    }
}

type Installed = Option<(PluginRegistry, String)>;
fn work(
    mut draft: Option<Draft>,
    args: Value,
    policy: Policy,
    root: PathBuf,
    cancel: &AtomicBool,
) -> Result<(Draft, Value, Installed)> {
    let action = args["action"].as_str().context("Missing action")?;
    let path = || args["path"].as_str().context("Missing local path");
    if action == "import" {
        let package = LocalPackage::read(&policy.package(path()?).map_err(anyhow::Error::msg)?)?;
        let source = package.theme()?.context("Expected a theme package")?;
        draft = Some(Draft::from_base(
            &source,
            &package.manifest().id,
            package.manifest().name.for_locale("en"),
        ));
    }
    let mut draft = draft.context("Create a draft first")?;
    let mut installed = None;
    match action {
        "get" | "inspect" => {}
        "edit" | "create" | "import" => draft.edit(&args, &policy)?,
        "repair" => design::repair(&mut draft.data),
        "preview" => {
            draft.live = args
                .get("enabled")
                .map_or(Ok(true), |v| v.as_bool().context("Expected boolean"))?
        }
        "save" | "export" => {
            draft.edit(&args, &policy)?;
            ensure!(!cancel.load(Ordering::Acquire), "Access revoked");
            if action == "save" {
                installed = Some(designer::install(
                    &root,
                    &draft.info,
                    &draft.data,
                    draft.kind,
                )?);
                draft.live = false;
            } else {
                let file = Path::new(path()?);
                let parent = policy
                    .path(
                        file.parent()
                            .and_then(Path::to_str)
                            .context("Expected an absolute path")?,
                        true,
                    )
                    .map_err(anyhow::Error::msg)?;
                let name = file.file_name().context("Missing filename")?;
                ensure!(!name.to_string_lossy().contains(':'), "Invalid filename");
                design::package(&draft.data, &draft.info, draft.kind, &parent.join(name))?;
            }
            let mut report = draft.report();
            report["saved"] = json!(true);
            draft.info.increment();
            return Ok((draft, report, installed));
        }
        _ => anyhow::bail!("Unknown theme operation"),
    }
    let report = draft.report();
    Ok((draft, report, None))
}

impl PlayerView {
    pub(super) fn themes(&self) -> Value {
        let list = self
            .ui
            .themes
            .iter()
            .map(|t| {
                json!({"id":t.id,"name":t.name,"kind":t.bundle.theme.kind,
            "appearance":t.bundle.theme.appearance,"icons":t.bundle.theme.icons.len()})
            })
            .collect::<Vec<_>>();
        let mut keys = theme::keys();
        keys.extend(["logo", "appIcon", "aboutLogo"].map(String::from));
        if let Some(reg) = &self.plugins.registry {
            for m in reg.plugins().filter(|m| reg.theme(&m.id).is_none()) {
                keys.extend(["icon", "toolbar"].map(|slot| format!("plugin:{}:{slot}", m.id)));
            }
        }
        keys.sort();
        json!({"themes":list,"choice":self.ui.choice,"active":self.ui.theme_id,"accent":self.ui.accent_override,"preview":self.ui.preview_theme.is_some(),"colors":COLORS,"iconSlots":keys})
    }
    pub(super) fn apply_theme_input(&mut self, args: Value, cx: &mut Context<Self>) -> Reply {
        if self.designer.is_some() || self.control.theme_busy {
            return Err("Theme editor busy".into());
        }
        let mut next = json!(self.ui.choice);
        for (key, val) in args.as_object().ok_or("Expected object")? {
            if key == "accent" {
                continue;
            }
            if matches!(key.as_str(), "light" | "dark" | "selected" | "icons")
                && !(key == "icons" && val.is_null() || key == "selected" && val == "system")
            {
                let id = val.as_str().ok_or("Expected theme id")?;
                if !self.ui.themes.iter().any(|t| {
                    t.id == id
                        && if key == "icons" {
                            !t.bundle.theme.icons.is_empty()
                        } else {
                            t.bundle.theme.kind != ThemeKind::Icons
                        }
                }) {
                    return Err(format!("Unavailable theme or icon pack {id}"));
                }
            }
            next[key] = val.clone();
        }
        if let Some(v) = args.get("accent")
            && !v.is_null()
            && v.as_str()
                .and_then(crate::player::controller::valid_accent)
                .is_none()
        {
            return Err("Invalid accent".into());
        }
        self.controller
            .change_theme(serde_json::from_value(next).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        if let Some(accent) = args.get("accent") {
            self.controller
                .control_setting("accent", accent.clone())
                .map_err(|e| e.to_string())?;
        }
        if let Some(d) = self.control.draft.as_mut() {
            d.live = false;
        }
        self.after_command(cx);
        Ok(self.themes())
    }
    pub(super) fn design_tool(&mut self, args: Value, cx: &mut Context<Self>) -> Task<Reply> {
        if self.control.theme_busy {
            return Task::ready(Err("Theme work in progress".into()));
        }
        let action = args["action"].as_str().unwrap_or_default();
        self.end_trial(cx);
        if action == "open" {
            self.open_designer(cx);
            return Task::ready(Ok(json!({"opened":true})));
        }
        if self.designer.is_some() {
            return Task::ready(Err(
                "Close the visual designer before editing another draft".into(),
            ));
        }
        if action == "cancel" {
            self.control.draft = None;
            self.controller.preview_theme(None);
            self.after_command(cx);
            return Task::ready(Ok(json!({"cancelled":true})));
        }
        let draft = if action == "create" {
            let id = args["base"]
                .as_str()
                .or(self.ui.theme_id.as_deref())
                .unwrap_or("studio-dark");
            let Some(base) = self.ui.themes.iter().find(|t| t.id == id) else {
                return Task::ready(Err("Unknown theme".into()));
            };
            Some(Draft::from_base(&base.bundle, &base.id, &base.name))
        } else {
            self.control.draft.clone()
        };
        let save = action == "save";
        if save && self.plugins.busy {
            return Task::ready(Err("Plugin installation busy".into()));
        }
        self.control.theme_busy = true;
        if save {
            self.plugins.busy = true;
        }
        let root = self.controller.plugin_directory();
        let epoch = self.control.approval_epoch();
        let cancel = epoch.clone();
        let policy = self.control.policy.clone();
        let job = cx
            .background_executor()
            .spawn(async move { work(draft, args, policy, root, &cancel) });
        cx.spawn(async move |owner, cx| {
            let result = job.await;
            owner
                .update(cx, |v, cx| {
                    v.control.theme_busy = false;
                    if save {
                        v.plugins.busy = false;
                    }
                    let (draft, report, installed) = result.map_err(|e| format!("{e:#}"))?;
                    if epoch.load(Ordering::Acquire)
                        || v.controller.control_blocked()
                        || v.designer.is_some()
                    {
                        if installed.is_some() {
                            v.load_plugins(cx);
                        }
                        return Err("Cancelled".into());
                    }
                    if let Some((reg, key)) = installed {
                        v.controller.set_plugin_enabled(&key, true);
                        v.replace_plugin_registry(reg, cx);
                        let mut choice = v.ui.choice.clone();
                        if draft.kind == ThemeKind::Icons {
                            choice.icons = Some(draft.info.id.clone());
                        } else {
                            choice.selected = draft.info.id.clone();
                            if draft.kind != ThemeKind::Colors {
                                choice.icons = None;
                            }
                        }
                        v.controller
                            .control_setting("themeChoice", json!(choice))
                            .map_err(|e| e.to_string())?;
                    }
                    if draft.live || v.ui.preview_theme.is_some() {
                        v.controller
                            .preview_theme(draft.live.then(|| Arc::new(draft.data.clone())));
                    }
                    v.control.draft = Some(draft);
                    v.after_command(cx);
                    Ok(report)
                })
                .unwrap_or_else(|_| Err("Window closed".into()))
        })
    }
}
