mod streams;
use super::*;
use crate::plugins::PluginRegistry;
use gpui::Task;
use openplayer_control::Reply;
use openplayer_plugin_sdk::{
    CapabilityRequest, HostOperation as Op, PlaybackContext, ToolDeclaration, ToolRequest,
};
use std::time::Instant;
pub(super) use streams::StreamGrant;

#[derive(Clone)]
struct Authorization {
    cancel: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl Authorization {
    fn active(&self) -> bool {
        !self.cancel.load(Ordering::Acquire)
            && !self.revoked.load(Ordering::Acquire)
            && self.deadline.is_none_or(|time| Instant::now() < time)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Assistant,
    Plan,
    View,
}

pub(super) fn handles(name: &str) -> bool {
    name.starts_with("plugin_") || name == "capability_call"
}

fn label(id: &str, tool: &str) -> String {
    format!(
        "plugin_{}_{}",
        id.strip_prefix("dev.openplayer.").unwrap_or(id),
        tool
    )
    .replace(['.', '-'], "_")
}

struct Selection {
    id: String,
    approval: String,
    request: ToolRequest,
    declaration: ToolDeclaration,
    caller: Option<String>,
}

impl PlayerView {
    pub(super) fn list_plugin_tools(&self, list: &mut Vec<Value>) {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return;
        };
        let language = crate::player::locale::resolve_language(&self.ui.language);
        for m in registry
            .plugins()
            .filter(|m| self.tool_access(registry, &m.id, Origin::Assistant).is_ok())
        {
            for t in &m.tools {
                let name = label(&m.id, &t.id);
                if name.len() <= 64 && !list.iter().any(|v| v["name"] == name) {
                    list.push(json!({
                        "name": name,
                        "description": t.description.for_locale(language),
                        "inputSchema": t.input_schema,
                    }));
                }
            }
        }
    }
    fn tool_access(
        &self,
        registry: &PluginRegistry,
        id: &str,
        origin: Origin,
    ) -> Result<String, String> {
        let key = registry.approval_key(id).ok_or("Plugin unavailable")?;
        let policy = &self.control.policy;
        if self.controller.control_blocked()
            || !self.is_plugin_enabled(registry, id)
            || self.plugins.busy
            || origin != Origin::View
                && !registry
                    .plugin(id)
                    .and_then(|m| m.ai.as_ref())
                    .is_some_and(|v| v.supported)
            || origin == Origin::Assistant && !policy.enabled
        {
            return Err("Plugin disabled, private or not authorized".into());
        }
        Ok(key.into())
    }
    fn choose_tool(
        &self,
        registry: &PluginRegistry,
        name: &str,
        args: Value,
        origin: Origin,
    ) -> Result<Selection, String> {
        let mut requested_by = None;
        let (id, request) = match name {
            "plugin_call" => (
                args["plugin"].as_str().ok_or("Missing plugin")?.to_owned(),
                ToolRequest {
                    tool: args["tool"].as_str().ok_or("Missing tool")?.into(),
                    input: args["input"].clone(),
                },
            ),
            "capability_call" => {
                let cap = args["capability"].as_str().ok_or("Missing capability")?;
                let mut providers = registry.plugins().filter(|m| {
                    self.tool_access(registry, &m.id, origin).is_ok()
                        && m.provides.iter().any(|p| p.capability == cap)
                });
                let id = if let Some(id) = args["provider"]
                    .as_str()
                    .or_else(|| self.control.policy.providers.get(cap).map(String::as_str))
                {
                    id.to_owned()
                } else {
                    let first = providers.next().ok_or("No authorized provider")?;
                    if providers.next().is_some() {
                        return Err("Choose a provider".into());
                    }
                    first.id.clone()
                };
                let approved = self.tool_access(registry, &id, origin)?;
                let input = args["input"].clone();
                let call = if let Some(caller) = args["caller"].as_str() {
                    requested_by = Some(caller.to_owned());
                    registry.resolve_capability(
                        caller,
                        &self.tool_access(registry, caller, origin)?,
                        &id,
                        &approved,
                        &CapabilityRequest {
                            capability: cap.into(),
                            provider: Some(id.clone()),
                            input,
                        },
                    )?
                } else {
                    let provider = registry
                        .plugin(&id)
                        .and_then(|m| m.provides.iter().find(|p| p.capability == cap))
                        .ok_or("Capability unavailable")?;
                    ToolRequest {
                        tool: provider.tool.clone(),
                        input,
                    }
                };
                (id, call)
            }
            _ => {
                let mut matches = registry
                    .plugins()
                    .filter(|m| self.tool_access(registry, &m.id, origin).is_ok())
                    .flat_map(|m| m.tools.iter().map(move |t| (&m.id, &t.id)))
                    .filter(|(id, t)| label(id, t) == name);
                let (id, tool) = matches.next().ok_or("Tool not available")?;
                if matches.next().is_some() {
                    return Err("Use plugin_call to disambiguate".into());
                }
                (
                    id.clone(),
                    ToolRequest {
                        tool: tool.clone(),
                        input: args,
                    },
                )
            }
        };
        let approval = self.tool_access(registry, &id, origin)?;
        let declaration = registry
            .plugin(&id)
            .ok_or("Unknown plugin")?
            .validate_request(&request)?
            .clone();
        Ok(Selection {
            id,
            approval,
            request,
            declaration,
            caller: requested_by,
        })
    }

    pub(in crate::player::player_view) fn invoke_tool(
        &mut self,
        name: &str,
        args: Value,
        remote: bool,
        cancel: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Task<Reply> {
        let Some(registry) = self.plugins.registry.clone() else {
            return Task::ready(Err("Plugins are loading".into()));
        };
        if matches!(name, "plugin_catalog" | "plugin_install") {
            if !remote || !self.control.policy.enabled {
                return Task::ready(Err(
                    "Plugin management requires a live assistant request".into()
                ));
            }
            return self.plugin_management(name, args, self.control.generation.clone(), cancel, cx);
        }
        let origin = if remote {
            Origin::Assistant
        } else {
            Origin::Plan
        };
        if name == "plugin_list" {
            let tools = registry
                .plugins()
                .filter(|m| self.tool_access(&registry, &m.id, origin).is_ok())
                .map(|m| {
                    json!({
                        "id": m.id, "version": m.version, "provides": m.provides,
                        "requires": m.requires, "tools": m.tools
                    })
                })
                .collect::<Vec<_>>();
            let installed = registry
                .plugins()
                .map(|m| {
                    json!({
                        "id": m.id, "version": m.version,
                        "enabled": self.is_plugin_enabled(&registry, &m.id)
                    })
                })
                .collect::<Vec<_>>();
            let operations = Op::ALL.iter().map(|op| json!({
                "capability":op.capability(), "version":Op::VERSION, "permissions":op.permissions()
            })).collect::<Vec<_>>();
            return Task::ready(Ok(
                json!({"plugins":tools,"installed":installed,"hostOperations":operations}),
            ));
        }
        let selection = match self.choose_tool(&registry, name, args, origin) {
            Ok(s) => s,
            Err(e) => return Task::ready(Err(e)),
        };
        self.execute_tool(registry, selection, origin, cancel, None, cx)
    }

    /// Called only for an approved view's actual click. No provider selection,
    /// legacy aliases, automation commands or external assistant access here.
    pub(in crate::player::player_view) fn invoke_view_tool(
        &mut self,
        id: String,
        approval: String,
        request: ToolRequest,
        cancel: Arc<AtomicBool>,
        deadline: Instant,
        cx: &mut Context<Self>,
    ) -> Task<Reply> {
        let Some(registry) = self.plugins.registry.clone() else {
            return Task::ready(Err("Plugins unavailable".into()));
        };
        let Some(manifest) = registry.plugin(&id) else {
            return Task::ready(Err("Missing plugin".into()));
        };
        if self.tool_access(&registry, &id, Origin::View).as_ref() != Ok(&approval)
            || manifest.host_operation(&request.tool).is_none()
        {
            return Task::ready(Err("Host operation unavailable".into()));
        }
        let declaration = match manifest.validate_request(&request) {
            Ok(tool) => tool.clone(),
            Err(e) => return Task::ready(Err(e)),
        };
        let selection = Selection {
            id,
            approval,
            request,
            declaration,
            caller: None,
        };
        self.execute_tool(
            registry,
            selection,
            Origin::View,
            cancel,
            Some(deadline),
            cx,
        )
    }

    fn execute_tool(
        &mut self,
        registry: Arc<PluginRegistry>,
        selection: Selection,
        origin: Origin,
        cancel: Arc<AtomicBool>,
        deadline: Option<Instant>,
        cx: &mut Context<Self>,
    ) -> Task<Reply> {
        let Selection {
            id,
            approval,
            request,
            declaration,
            caller,
        } = selection;
        let operation = match registry.host_operation(&id, &approval, &request.tool) {
            Ok(op) => op,
            Err(e) => return Task::ready(Err(e)),
        };
        if !self.control.track_job(&cancel, 4) {
            return Task::ready(Err("Too many pending actions".into()));
        }
        let generation = self.controller.media_generation();
        let context = PlaybackContext {
            loaded: self.ui.loaded,
            paused: !self.ui.playing,
            position_ms: (self.ui.position * 1000.) as u64,
            duration_ms: (self.ui.duration * 1000.) as u64,
            subtitle_scale: self.controller.subtitle_style().scale,
        };
        let authorization = Authorization {
            cancel: cancel.clone(),
            revoked: self.control.approval_epoch(),
            deadline,
        };
        let streams = matches!(operation, Some(Op::OpenStream | Op::OpenWall));
        let refresh = if streams {
            if let Err(e) = streams::validate(&request.input) {
                return Task::ready(Err(e));
            }
            self.refresh_streams(&registry, origin, &request.input)
        } else {
            None
        };
        let guard = authorization.clone();
        let worker = registry.clone();
        let key = approval.clone();
        let resolve = cx.background_executor().spawn(async move {
            if !guard.active() {
                return Err("Cancelled".to_owned());
            }
            let action = worker.resolve_tool(&id, &key, &request, context)?;
            let recovered = refresh
                .filter(|_| guard.active())
                .map(|source| source.fetch(&guard.cancel))
                .unwrap_or_default();
            Ok((id, request, action, recovered))
        });
        cx.spawn(async move |view, cx| {
            let (id, mut request, action, recovered) = resolve.await?;
            let check = |view: &PlayerView, expected: u64| -> Result<(), String> {
                if !authorization.active()
                    || view.controller.media_generation() != expected
                    || !view
                        .plugins
                        .registry
                        .as_ref()
                        .is_some_and(|r| Arc::ptr_eq(r, &registry))
                    || view.tool_access(&registry, &id, origin)? != approval
                {
                    return Err("Cancelled or session changed".into());
                }
                if let Some(caller) = &caller {
                    view.tool_access(&registry, caller, origin)?;
                }
                Ok(())
            };
            let (task, delivery) = view
                .update(cx, |view, cx| {
                    check(view, generation)?;
                    if streams {
                        view.remember_streams(recovered);
                        view.resolve_streams(&registry, &id, origin, &mut request.input)?;
                    }
                    let publication = authorization.clone();
                    let task = view.run_authorized_tool(
                        &id,
                        &approval,
                        &request,
                        &declaration,
                        action,
                        cancel.clone(),
                        move || publication.active(),
                        cx,
                    )?;
                    // A stream open can change the generation itself.
                    Ok::<_, String>((task, view.controller.media_generation()))
                })
                .map_err(|_| "Window closed")??;
            let mut data = task.await?;
            view.update(cx, |view, _| {
                check(view, delivery)?;
                if matches!(operation, Some(Op::ChannelSearch | Op::ChannelSearchMany)) {
                    view.mask_streams(&id, &approval, origin, &mut data)?;
                }
                Ok::<_, String>(())
            })
            .map_err(|_| "Window closed")??;
            if data["status"] != "accepted" {
                declaration.validate_output(&data)?;
                data["status"] = json!("succeeded");
            }
            Ok(data)
        })
    }
}

#[test]
fn a_late_or_revoked_tool_cannot_publish_even_before_the_timer_callback_runs() {
    let mut auth = Authorization {
        cancel: Default::default(),
        revoked: Default::default(),
        deadline: None,
    };
    assert!(auth.active());
    auth.deadline = Some(Instant::now());
    assert!(!auth.active());
    auth.deadline = None;
    let in_flight = auth.clone();
    auth.revoked.store(true, Ordering::Release);
    auth.revoked = Default::default();
    assert!(!in_flight.active());
    assert!(auth.active());
    auth.cancel.store(true, Ordering::Release);
    assert!(!auth.active());
}
