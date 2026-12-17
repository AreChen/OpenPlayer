use super::{Guest, PluginRegistry};
use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::{
    HostAction, Permission, PluginManifest, ViewEvent, ViewRequest, ViewResponse,
};
use wasmi::{ExternType, Linker, Module, Store, StoreLimitsBuilder, ValType};

const LIMIT: usize = 2 * 1024 * 1024;

impl PluginRegistry {
    /// Use the same numeric version ordering in the marketplace and the loader.
    pub fn minimum_host_version(manifest: &PluginManifest) -> Result<semver::Version, String> {
        let mut required = if manifest.runtime == Some(openplayer_plugin_sdk::Runtime::Native)
            || manifest.icon_path.is_some()
        {
            semver::Version::new(2, 2, 0)
        } else {
            semver::Version::new(2, 0, 0)
        };
        if let Some(minimum) = &manifest.minimum_host_version {
            required = required.max(semver::Version::parse(minimum).map_err(|e| e.to_string())?);
        }
        for action in &manifest.actions {
            let minimum = match &action.command {
                HostAction::OpenService {
                    minimum_host_version,
                } => minimum_host_version,
                HostAction::OpenView { view } => &view.minimum_host_version,
                _ => continue,
            };
            required = required.max(semver::Version::parse(minimum).map_err(|e| e.to_string())?);
        }
        Ok(required)
    }
}

pub(super) fn check_host(manifest: &PluginManifest) -> Result<bool, String> {
    let minimum = PluginRegistry::minimum_host_version(manifest)?;
    if minimum
        .cmp_precedence(&semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
        .is_gt()
    {
        return Err(format!("requires OpenPlayer {minimum} or newer"));
    }
    Ok(manifest
        .actions
        .iter()
        .any(|a| matches!(a.command, HostAction::OpenView { .. })))
}

pub(super) fn check_exports(module: &Module) -> Result<(), String> {
    if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
        return Err("missing view memory".into());
    }
    for (name, result) in [
        ("openplayer_view_buffer_v2", ValType::I32),
        ("openplayer_view_event_v2", ValType::I64),
    ] {
        if !matches!(module.get_export(name),Some(ExternType::Func(f)) if f.params()==[ValType::I32]&&f.results()==[result])
        {
            return Err(format!("missing or invalid {name}"));
        }
    }
    Ok(())
}

impl Guest {
    fn dispatch(&self, input: &[u8]) -> Result<ViewResponse> {
        ensure!(input.len() <= LIMIT, "view request exceeds 2 MiB");
        let module = self
            .module
            .get_or_init(|| Self::compile(&self.bytes, true))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(24 * 1024 * 1024)
            .table_elements(1024)
            .memories(1)
            .tables(1)
            .instances(1)
            .build();
        let mut store = Store::new(module.engine(), limits);
        store.limiter(|l| l);
        store.set_fuel(100_000_000)?;
        let instance = Linker::new(module.engine()).instantiate_and_start(&mut store, module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .context("missing view memory")?;
        let allocate = instance.get_typed_func::<u32, u32>(&store, "openplayer_view_buffer_v2")?;
        let handle = instance.get_typed_func::<u32, u64>(&store, "openplayer_view_event_v2")?;
        let len = input.len() as u32;
        let offset = allocate.call(&mut store, len)?;
        memory.write(&mut store, offset as usize, input)?;
        let result = handle.call(&mut store, len)?;
        let length = result as u32 as usize;
        ensure!(
            (1..=LIMIT).contains(&length),
            "invalid view response length"
        );
        let mut bytes = vec![0; length];
        memory.read(&store, (result >> 32) as usize, &mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl PluginRegistry {
    pub fn dispatch_view(&self, plugin: &str, request: ViewRequest) -> Result<ViewResponse> {
        ensure!(
            !matches!(request.event, ViewEvent::Tool { .. }),
            "tool event requires explicit approval"
        );
        self.dispatch_view_inner(plugin, request)
    }

    /// Only dispatch an event after the host checks activation, caller grants,
    /// current media scope and cancellation. Validate the returned data again.
    pub fn dispatch_tool_view(
        &self,
        plugin: &str,
        approved: &str,
        request: ViewRequest,
    ) -> Result<ViewResponse> {
        let ViewEvent::Tool { request: tool } = &request.event else {
            anyhow::bail!("expected a tool event");
        };
        let action = self
            .resolve_tool(plugin, approved, tool, request.playback.unwrap_or_default())
            .map_err(anyhow::Error::msg)?;
        ensure!(
            matches!(action, HostAction::OpenView { .. }),
            "expected a view action"
        );
        self.dispatch_view_inner(plugin, request)
    }

    fn dispatch_view_inner(&self, plugin: &str, mut request: ViewRequest) -> Result<ViewResponse> {
        let package = self.packages.get(plugin).context("unknown plugin")?;
        let manifest = &package.manifest;
        let tool = if let ViewEvent::Tool { request: call } = &request.event {
            let tool = manifest
                .validate_request(call)
                .map_err(anyhow::Error::msg)?;
            ensure!(request.action == tool.action, "tool action mismatch");
            Some(tool)
        } else {
            None
        };
        let permissions = tool.map_or(&manifest.permissions, |tool| &tool.permissions);
        let view = manifest
            .actions
            .iter()
            .find_map(|a| match &a.command {
                HostAction::OpenView { view } if a.id == request.action => Some(view),
                _ => None,
            })
            .context("unknown view")?;
        if let ViewEvent::BrowserOpen { path, folder } = &request.event {
            use openplayer_plugin_sdk::PanelSlot;
            let slot = if *folder {
                PanelSlot::BrowserFolder
            } else {
                PanelSlot::BrowserMedia
            };
            ensure!(
                manifest.permissions.contains(&Permission::BrowserSelection)
                    && manifest
                        .panel_contributions
                        .iter()
                        .any(|c| c.slot == slot && c.actions.contains(&request.action))
                    && !path.is_empty()
                    && !path.contains('\0')
                    && path.len() <= 131072,
                "unauthorized browser selection"
            );
        }
        if let ViewEvent::Sessions { sessions } = &request.event {
            ensure!(
                manifest.permissions.contains(&Permission::VideoSessions)
                    && sessions.len() <= openplayer_plugin_sdk::MAX_VIDEO_SESSIONS,
                "unauthorized session event"
            );
        }
        if let ViewEvent::Playback { event } = &request.event {
            ensure!(view.events.contains(event), "event not subscribed");
        }
        if !permissions.contains(&Permission::PlaybackRead) {
            request.playback = None;
        }
        if !permissions.contains(&Permission::Storage) {
            request.preference = None;
        }
        let guest = package.guest.as_ref().context("missing view guest")?;
        let response = guest.dispatch(&serde_json::to_vec(&request)?)?;
        response
            .validate(&request, permissions)
            .map_err(anyhow::Error::msg)?;
        if let Some(tool) = tool {
            let result = response.result.as_ref().context("missing tool result")?;
            tool.validate_result(result).map_err(anyhow::Error::msg)?;
            ensure!(
                response.command.is_none()
                    || matches!(result, openplayer_plugin_sdk::ToolResult::Accepted),
                "command requires pending tool result"
            );
            ensure!(
                response.save.is_none()
                    || matches!(result, openplayer_plugin_sdk::ToolResult::Succeeded { .. }),
                "cannot save a failed or pending tool"
            );
        }
        if response
            .components
            .iter()
            .any(|component| matches!(component, openplayer_plugin_sdk::Component::Page { .. }))
        {
            ensure!(
                manifest.api_version == openplayer_plugin_sdk::API_VERSION_3,
                "native pages require API 3"
            );
        }
        if matches!(
            response.command,
            Some(openplayer_plugin_sdk::ViewCommand::Transcript)
        ) || response.components.iter().any(|c| {
            matches!(
                c,
                openplayer_plugin_sdk::Component::Tabs { .. }
                    | openplayer_plugin_sdk::Component::TextBlock { .. }
            )
        }) {
            ensure!(
                semver::Version::parse(&view.minimum_host_version)?
                    >= semver::Version::new(2, 4, 0),
                "extended view components and transcripts require host 2.4"
            );
        }
        Ok(response)
    }
}
