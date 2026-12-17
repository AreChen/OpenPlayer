use super::tools::tool;
use super::*;
use crate::plugins::PluginRegistry;
use gpui::Task;
use openplayer_control::Reply;
use openplayer_plugin_sdk::{
    CapabilityRequest, Permission, PlaybackContext, ToolDeclaration, ToolRequest,
};
use sha2::{Digest, Sha256};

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

fn granted(policy: &Policy, tool: &ToolDeclaration) -> bool {
    tool.permissions.iter().all(|p| match p {
        Permission::SubtitleRead => policy.allows("subtitles"),
        Permission::AudioRead => policy.allows("audio"),
        Permission::FrameRead => policy.allows("frames"),
        Permission::Export => policy.allows("export"),
        Permission::Capture => match tool.id.as_str() {
            "stop" => true,
            "start" => policy.allows("record"),
            _ => policy.allows("export"),
        },
        _ => true,
    })
}

struct Selection {
    id: String,
    approval: String,
    request: ToolRequest,
    declaration: ToolDeclaration,
}

impl PlayerView {
    pub(in crate::player) fn provider_choices(&self) -> BTreeMap<String, Vec<(String, String)>> {
        let mut options = BTreeMap::<String, Vec<(String, String)>>::new();
        if let Some(registry) = self.plugins.registry.as_ref() {
            for plugin in registry
                .plugins()
                .filter(|m| self.tool_access(registry, &m.id, false).is_ok())
            {
                for offer in &plugin.provides {
                    options.entry(offer.capability.clone()).or_default().push((
                        plugin.id.clone(),
                        plugin.name.get(self.ui.language == "zh-CN").into(),
                    ));
                }
            }
        }
        options.retain(|name, providers| {
            providers.len() > 1 || self.control.policy.providers.contains_key(name)
        });
        options
    }

    pub(super) fn list_plugin_tools(&self, list: &mut Vec<Value>) {
        let Some(registry) = self.plugins.registry.as_ref() else {
            return;
        };
        list.push(tool(
            "plugin_list",
            "Discover authorized API 3 tools, versions and provider capabilities.",
            json!({}),
            &[],
        ));
        list.push(tool(
            "plugin_call",
            "Invoke an authorized plugin. See plugin_list for identifiers and schema.",
            json!({"plugin":{"type":"string"},"tool":{"type":"string"},"input":{"type":"object"}}),
            &["plugin", "tool", "input"],
        ));
        list.push(tool("capability_call","Invoke a provider by capability. Optional caller must declare a compatible requirement.",json!({"capability":{"type":"string"},"caller":{"type":"string"},"provider":{"type":"string"},"input":{"type":"object"}}),&["capability","input"]));
        for m in registry
            .plugins()
            .filter(|m| self.tool_access(registry, &m.id, true).is_ok())
        {
            for t in &m.tools {
                let name = label(&m.id, &t.id);
                if granted(&self.control.policy, t)
                    && name.len() <= 64
                    && !list.iter().any(|v| v["name"] == name)
                {
                    list.push(json!({"name":name,"description":t.description.en,"inputSchema":t.input_schema}));
                }
            }
        }
    }
    fn tool_access(
        &self,
        registry: &PluginRegistry,
        id: &str,
        remote: bool,
    ) -> Result<String, String> {
        let key = registry.approval_key(id).ok_or("Plugin unavailable")?;
        let policy = &self.control.policy;
        if self.controller.control_blocked()
            || !self.is_plugin_enabled(registry, id)
            || !registry
                .plugin(id)
                .and_then(|m| m.ai.as_ref())
                .is_some_and(|v| v.supported)
            || remote && !policy.enabled
            || policy.plugins.get(id).map(String::as_str) != Some(key)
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
        remote: bool,
    ) -> Result<Selection, String> {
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
                    self.tool_access(registry, &m.id, remote).is_ok()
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
                let approved = self.tool_access(registry, &id, remote)?;
                let input = args["input"].clone();
                let call = if let Some(caller) = args["caller"].as_str() {
                    registry.resolve_capability(
                        caller,
                        &self.tool_access(registry, caller, remote)?,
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
                    .filter(|m| self.tool_access(registry, &m.id, remote).is_ok())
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
        let approval = self.tool_access(registry, &id, remote)?;
        let declaration = registry
            .plugin(&id)
            .ok_or("Unknown plugin")?
            .validate_request(&request)?
            .clone();
        if !granted(&self.control.policy, &declaration) {
            return Err("Scope not authorized".into());
        }
        Ok(Selection {
            id,
            approval,
            request,
            declaration,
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
        if name == "plugin_list" {
            let tools=registry.plugins().filter(|m|self.tool_access(&registry,&m.id,remote).is_ok()).map(|m|{
                json!({"id":m.id,"version":m.version,"provides":m.provides,"requires":m.requires,
                    "tools":m.tools.iter().filter(|t|granted(&self.control.policy,t)).collect::<Vec<_>>()})
            }).collect::<Vec<_>>();
            return Task::ready(Ok(json!({"plugins":tools})));
        }
        let selection = match self.choose_tool(&registry, name, args, remote) {
            Ok(s) => s,
            Err(e) => return Task::ready(Err(e)),
        };
        let Selection {
            id,
            approval,
            request,
            declaration,
        } = selection;
        self.control.jobs.retain(|job| job.strong_count() > 0);
        if self.control.jobs.len() >= 4 {
            return Task::ready(Err("Too many pending actions".into()));
        }
        self.control.jobs.push(Arc::downgrade(&cancel));
        let generation = self.controller.media_generation();
        let context = PlaybackContext {
            loaded: self.ui.loaded,
            paused: !self.ui.playing,
            position_ms: (self.ui.position * 1000.) as u64,
            duration_ms: (self.ui.duration * 1000.) as u64,
            subtitle_scale: self.controller.subtitle_style().scale,
        };
        // Cross-process resumes persist opaque channel references only. Refresh
        // from the same authorized subscription after a restart, never from AI input.
        let missing: BTreeSet<_> = request.input["streams"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(request.input.get("url"))
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with("stream-") && !self.control.streams.contains_key(*s))
            .map(str::to_owned)
            .collect();
        let refresh = if !missing.is_empty()
            && request.tool == "open"
            && matches!(
                id.as_str(),
                "dev.openplayer.multi.stream.wall"
                    | "dev.openplayer.iptv"
                    | "dev.openplayer.network.stream"
            ) {
            let source = "dev.openplayer.iptv";
            self.tool_access(&registry, source, remote)
                .ok()
                .filter(|_| {
                    registry.plugin(source).is_some_and(|m| {
                        m.tools.iter().any(|t| {
                            t.id == "search"
                                && t.permissions.contains(&Permission::Storage)
                                && t.permissions.contains(&Permission::Network)
                        })
                    })
                })
                .and_then(|key| self.controller.plugin_preference(&key))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["url"].as_str().map(str::to_owned))
        } else {
            None
        };
        let refresh_cancel = cancel.clone();
        let worker = registry.clone();
        let key = approval.clone();
        let resolve = cx.background_executor().spawn(async move {
            let action = worker.resolve_tool(&id, &key, &request, context);
            let mut recovered = BTreeMap::new();
            if action.is_ok()
                && let Some(url) = refresh
                && let Ok(text) =
                    openplayer_plugin_runtime::network::fetch_text(&url, &refresh_cancel)
            {
                for link in text
                    .lines()
                    .map(str::trim)
                    .filter(|s| s.starts_with("http"))
                {
                    let reference =
                        format!("stream-{}", hex::encode(Sha256::digest(link.as_bytes())));
                    if missing.contains(&reference) {
                        recovered.insert(reference, link.to_owned());
                    }
                }
            }
            (id, request, action, recovered)
        });
        cx.spawn(async move |view, cx| {
            let (id, request, action, recovered) = resolve.await;
            let action = action?;
            let task = view
                .update(cx, |view, cx| {
                    if cancel.load(Ordering::Acquire)
                        || view.controller.media_generation() != generation
                        || view.tool_access(&registry, &id, remote)? != approval
                    {
                        return Err("Cancelled or session changed".to_string());
                    }
                    view.control.streams.extend(recovered);
                    view.run_authorized_tool(
                        &id,
                        &approval,
                        &request,
                        &declaration,
                        action,
                        cancel.clone(),
                        cx,
                    )
                })
                .map_err(|_| "Window closed")??;
            let data = task.await?;
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let mut result = view
                .update(cx, |view, _| {
                    if view.tool_access(&registry, &id, remote)? != approval {
                        return Err("Permission changed".to_string());
                    }
                    let mut result = data;
                    if id == "dev.openplayer.iptv"
                        && let Some(streams) =
                            result.get_mut("streams").and_then(Value::as_array_mut)
                    {
                        if view.control.streams.len() + streams.len() > 4096 {
                            view.control.streams.clear();
                        }
                        for stream in streams {
                            let url = stream.as_str().ok_or("Invalid stream")?;
                            let token =
                                format!("stream-{}", hex::encode(Sha256::digest(url.as_bytes())));
                            view.control.streams.insert(token.clone(), url.into());
                            *stream = Value::String(token);
                        }
                    }
                    Ok(result)
                })
                .map_err(|_| "Window closed")??;
            if result["status"] != "accepted" {
                declaration.validate_output(&result)?;
                result["status"] = json!("succeeded");
            }
            Ok(result)
        })
    }

    pub(in crate::player::player_view) fn stream_input(
        &self,
        value: &Value,
    ) -> Result<String, String> {
        let url = value.as_str().ok_or("Missing URL")?;
        let resolved = if url.starts_with("stream-") {
            self.control
                .streams
                .get(url)
                .ok_or("Search again to refresh stream references")?
        } else {
            url
        };
        openplayer_plugin_runtime::network::http_url(resolved)
            .map_err(|_| "Expected an HTTP(S) stream")?;
        Ok(resolved.to_owned())
    }
}
