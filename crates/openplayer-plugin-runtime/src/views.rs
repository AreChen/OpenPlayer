use super::{Guest, PluginRegistry};
use anyhow::{Context, Result, ensure};
use openplayer_plugin_sdk::{
    API_VERSION_3, CapabilityRequest, HostAction, Permission, PluginManifest, Runtime, ToolResult,
    ViewCommand, ViewEvent, ViewRequest, ViewResponse,
};
use wasmi::{ExternType, Linker, Module, Store, StoreLimitsBuilder, ValType};

const LIMIT: usize = 2 * 1024 * 1024;

fn validate_view_host(response: &ViewResponse, api: u32, minimum: &str) -> Result<()> {
    if matches!(
        response.command,
        Some(ViewCommand::ReadDiagnostics {} | ViewCommand::InvokeTool { .. })
    ) {
        ensure!(
            api == API_VERSION_3
                && semver::Version::parse(minimum)? >= semver::Version::new(4, 4, 0),
            "host operations require API 3 and a 4.4 view"
        );
    }
    if matches!(response.command, Some(ViewCommand::Queue { .. })) {
        ensure!(
            api == API_VERSION_3
                && semver::Version::parse(minimum)? >= semver::Version::new(4, 2, 0),
            "queue commands require API 3 and a 4.2 view"
        );
    }
    if matches!(response.command, Some(ViewCommand::Index { .. })) {
        ensure!(
            api == API_VERSION_3
                && semver::Version::parse(minimum)? >= semver::Version::new(4, 4, 0),
            "index commands require API 3 and a 4.4 view"
        );
    }
    if response.components.iter().any(|component| {
        matches!(
            component,
            openplayer_plugin_sdk::Component::ConfirmButton { .. }
        )
    }) {
        ensure!(
            api == API_VERSION_3
                && semver::Version::parse(minimum)? >= semver::Version::new(4, 0, 0),
            "confirmation buttons require API 3 and a 4.0 view"
        );
    }
    Ok(())
}

fn local_caller(manifest: &PluginManifest, capability: &str) -> bool {
    manifest.api_version == API_VERSION_3
        && manifest.runtime == Some(Runtime::Wasm)
        && manifest.permissions.contains(&Permission::NativeView)
        && manifest
            .minimum_host_version
            .as_deref()
            .and_then(|v| semver::Version::parse(v).ok())
            .is_some_and(|v| v >= semver::Version::new(3, 2, 0))
        && manifest.requires.iter().any(|r| r.capability == capability)
}

fn local_result(response: ViewResponse) -> Result<ToolResult> {
    ensure!(
        response.command.is_none() && response.save.is_none(),
        "local tools cannot request side effects"
    );
    let result = response.result.context("missing local result")?;
    ensure!(
        !matches!(result, ToolResult::Accepted),
        "local tools must finish directly"
    );
    Ok(result)
}

impl PluginRegistry {
    /// Eligibility only. The desktop must still check current user approval
    /// and the exact triggering view before starting an index operation.
    pub fn supports_index(manifest: &PluginManifest) -> bool {
        manifest.api_version == API_VERSION_3
            && manifest.runtime == Some(Runtime::Wasm)
            && manifest.permissions.contains(&Permission::NativeView)
            && manifest.permissions.contains(&Permission::Storage)
            && manifest
                .minimum_host_version
                .as_deref()
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(4, 4, 0))
    }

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
    check_version(manifest)?;
    if !manifest.supports_platform(crate::catalog::current_platform()) {
        return Err(
            if manifest.runtime == Some(Runtime::Native)
                || (manifest.runtime == Some(Runtime::Service) && manifest.platforms.is_empty())
            {
                "This runtime requires Windows x64".into()
            } else {
                format!("Supported platforms: {}", manifest.platforms.join(", "))
            },
        );
    }
    Ok(manifest
        .actions
        .iter()
        .any(|a| matches!(a.command, HostAction::OpenView { .. })))
}

pub(super) fn check_version(manifest: &PluginManifest) -> Result<(), String> {
    let minimum = PluginRegistry::minimum_host_version(manifest)?;
    if minimum
        .cmp_precedence(&semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
        .is_gt()
    {
        return Err(format!("requires OpenPlayer {minimum} or newer"));
    }
    Ok(())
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
        self.dispatch_json(input, "openplayer_view_event_v2", LIMIT)
    }

    fn dispatch_json<T: serde::de::DeserializeOwned>(
        &self,
        input: &[u8],
        entry: &str,
        bound: usize,
    ) -> Result<T> {
        ensure!(input.len() <= bound, "guest request too large");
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
        let handle = instance.get_typed_func::<u32, u64>(&store, entry)?;
        let len = input.len() as u32;
        let offset = allocate.call(&mut store, len)?;
        memory.write(&mut store, offset as usize, input)?;
        let result = handle.call(&mut store, len)?;
        let length = result as u32 as usize;
        ensure!(
            (1..=bound).contains(&length),
            "invalid view response length"
        );
        let mut bytes = vec![0; length];
        memory.read(&store, (result >> 32) as usize, &mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl PluginRegistry {
    /// Execute only the approved package's pure source planner. No view state,
    /// credentials, playback context, server responses or transport handles.
    pub fn plan_source(
        &self,
        plugin: &str,
        approval: &str,
        declaration: &str,
        request: &openplayer_plugin_sdk::SourceRequest,
    ) -> Result<openplayer_plugin_sdk::SourcePlan> {
        let package = self.packages.get(plugin).context("Missing provider")?;
        ensure!(
            package.approval_key == approval
                && package
                    .manifest
                    .media_sources
                    .iter()
                    .any(|source| source.id == declaration
                        && source.protocol == openplayer_plugin_sdk::SourceProtocol::Plugin),
            "Unapproved source"
        );
        let plan: openplayer_plugin_sdk::SourcePlan = package
            .guest
            .as_ref()
            .context("Missing guest")?
            .dispatch_json(
                &serde_json::to_vec(&(declaration, request))?,
                "openplayer_source_v3",
                16 * 1024,
            )?;
        plan.validate().map_err(anyhow::Error::msg)?;
        Ok(plan)
    }

    pub fn dispatch_view(&self, plugin: &str, request: ViewRequest) -> Result<ViewResponse> {
        ensure!(
            !matches!(request.event, ViewEvent::Tool { .. }),
            "tool event requires explicit approval"
        );
        self.dispatch_view_inner(plugin, request)
    }

    /// Match a local-only provider before choosing between enabled packages.
    /// This only inspects declarations. The desktop must also check activation.
    pub fn supports_local_capability(
        &self,
        caller: &str,
        provider: &str,
        capability: &str,
    ) -> bool {
        let (Some(source), Some(target)) = (self.plugin(caller), self.plugin(provider)) else {
            return false;
        };
        if caller == provider
            || !local_caller(source, capability)
            || target.runtime != Some(Runtime::Wasm)
            || target.api_version != API_VERSION_3
        {
            return false;
        }
        target.provides.iter().any(|offer| {
            offer.capability == capability
                && source.requires.iter().any(|r| r.matches(offer))
                && target
                    .tools
                    .iter()
                    .any(|t| t.id == offer.tool && t.permissions == [Permission::NativeView])
        })
    }

    /// Run a pure Wasm tool from an authorized click. The caller supplies a
    /// snapshot of both approvals and must recheck them before delivering data.
    /// This route never shares host state, calls a service or applies commands.
    pub fn dispatch_local_capability(
        &self,
        caller: &str,
        caller_approval: &str,
        provider: &str,
        provider_approval: &str,
        request: &CapabilityRequest,
        language: &str,
    ) -> Result<ToolResult> {
        ensure!(
            self.supports_local_capability(caller, provider, &request.capability),
            "capability requires an independent, local view tool"
        );
        let call = self
            .resolve_capability(
                caller,
                caller_approval,
                provider,
                provider_approval,
                request,
            )
            .map_err(anyhow::Error::msg)?;
        let tool = self
            .plugin(provider)
            .context("missing provider")?
            .tools
            .iter()
            .find(|t| t.id == call.tool)
            .context("missing provider tool")?;
        let response = self.dispatch_tool_view(
            provider,
            provider_approval,
            ViewRequest {
                chinese: matches!(language, "zh-CN" | "zh-Hant"),
                locale: Some(language.into()),
                action: tool.action.clone(),
                event: ViewEvent::Tool { request: call },
                ..Default::default()
            },
        )?;
        local_result(response)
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
        if !view.localized {
            ensure!(
                !matches!(request.event, ViewEvent::LanguageChanged),
                "language refresh not subscribed"
            );
            request.locale = None;
        }
        if let ViewEvent::MediaSelection { selection } = &request.event {
            selection
                .authorize(manifest, &request.action)
                .map_err(anyhow::Error::msg)?;
        }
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
        validate_view_host(&response, manifest.api_version, &view.minimum_host_version)?;
        if matches!(response.command, Some(ViewCommand::Index { .. })) {
            ensure!(
                Self::supports_index(manifest),
                "index commands require a 4.4 Wasm package"
            );
        }
        if matches!(response.command, Some(ViewCommand::ReadDiagnostics {})) {
            ensure!(
                manifest.runtime == Some(Runtime::Wasm)
                    && manifest
                        .minimum_host_version
                        .as_deref()
                        .and_then(|v| semver::Version::parse(v).ok())
                        .is_some_and(|v| v >= semver::Version::new(4, 4, 0)),
                "diagnostics require a 4.4 Wasm package"
            );
        }
        if let Some(ViewCommand::InvokeTool { request: call }) = &response.command {
            // Only an explicit operation in this package. Do not fall through
            // to legacy aliases, another provider, or a normal guest tool.
            ensure!(
                manifest.runtime == Some(Runtime::Wasm)
                    && manifest.host_operation(&call.tool).is_some(),
                "missing host operation"
            );
            manifest
                .validate_request(call)
                .map_err(anyhow::Error::msg)?;
        }
        if let Some(ViewCommand::CallCapability { request: call }) = &response.command {
            ensure!(
                local_caller(manifest, &call.capability)
                    && semver::Version::parse(&view.minimum_host_version)?
                        >= semver::Version::new(3, 2, 0),
                "local calls require a declared capability and a 3.2 view"
            );
        }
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
            .any(openplayer_plugin_sdk::Component::requires_host_35)
        {
            ensure!(
                manifest.api_version == openplayer_plugin_sdk::API_VERSION_3
                    && semver::Version::parse(&view.minimum_host_version)?
                        >= semver::Version::new(3, 5, 0),
                "form and navigation components require API 3 and a 3.5 view"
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_new_buttons_require_a_4_0_view() {
        let mut response = ViewResponse::default();
        response.button("open", "Open", false);
        assert!(validate_view_host(&response, 2, "2.4.0").is_ok());
        response.confirm_button("remove", "Remove", "Remove this item?");
        assert!(validate_view_host(&response, 2, "4.0.0").is_err());
        assert!(validate_view_host(&response, 3, "3.10.5").is_err());
        assert!(validate_view_host(&response, 3, "4.0.0").is_ok());
    }

    #[test]
    fn invoke_tool_requires_an_api_3_view_with_a_4_4_minimum() {
        let response = ViewResponse {
            command: Some(ViewCommand::InvokeTool {
                request: openplayer_plugin_sdk::ToolRequest {
                    tool: "snapshot".into(),
                    input: json!({}),
                },
            }),
            ..Default::default()
        };
        assert!(validate_view_host(&response, 2, "4.4.0").is_err());
        assert!(validate_view_host(&response, 3, "4.3.0").is_err());
        assert!(validate_view_host(&response, 3, "4.4.0").is_ok());
    }

    #[test]
    fn queue_rejects_downgraded_view_even_if_other_views_support_it() {
        let response = ViewResponse {
            command: Some(ViewCommand::Queue {
                request: openplayer_plugin_sdk::QueueRequest::List {
                    offset: 0,
                    upcoming: false,
                },
            }),
            ..Default::default()
        };
        assert!(validate_view_host(&response, 2, "4.2.0").is_err());
        assert!(validate_view_host(&response, 3, "4.1.0").is_err());
        assert!(validate_view_host(&response, 3, "4.2.0").is_ok());
    }

    #[test]
    fn indexes_reject_api_2_and_older_views() {
        let response = ViewResponse {
            command: Some(ViewCommand::Index {
                request: Box::new(openplayer_plugin_sdk::IndexRequest::Query {
                    collection: "terms".into(),
                    query: Default::default(),
                }),
            }),
            ..Default::default()
        };
        assert!(validate_view_host(&response, 2, "4.4.0").is_err());
        assert!(validate_view_host(&response, 3, "4.3.0").is_err());
        assert!(validate_view_host(&response, 3, "4.4.0").is_ok());
    }

    #[test]
    fn local_tools_cannot_return_commands_pending_results_or_saves() {
        let mut response = ViewResponse::default();
        assert!(local_result(response.clone()).is_err());
        response.result = Some(ToolResult::Accepted);
        assert!(local_result(response.clone()).is_err());
        response.result = Some(ToolResult::Succeeded { output: json!({}) });
        assert!(local_result(response.clone()).is_ok());
        response.save = Some("text".into());
        assert!(local_result(response.clone()).is_err());
        response.save = None;
        response.command = Some(ViewCommand::Transcript);
        assert!(local_result(response).is_err());
    }

    #[test]
    fn diagnostics_require_api3_and_view_44() {
        let response = ViewResponse {
            command: Some(ViewCommand::ReadDiagnostics {}),
            ..Default::default()
        };
        assert!(validate_view_host(&response, 2, "4.4.0").is_err());
        assert!(validate_view_host(&response, 3, "4.3.0").is_err());
        assert!(validate_view_host(&response, 3, "4.4.0").is_ok());
    }

    #[test]
    fn local_providers_check_approvals_versions_and_grants_without_ai() -> Result<()> {
        let mut registry = PluginRegistry::default();
        let caller = "example.time-consumer";
        let provider = "example.time-provider";
        for bytes in [
            include_bytes!("../../../tools/plugin-cli/examples/time-consumer/manifest.json")
                .as_slice(),
            include_bytes!("../../../tools/plugin-cli/examples/time-provider/manifest.json")
                .as_slice(),
        ] {
            let manifest = PluginManifest::from_json(bytes).map_err(anyhow::Error::msg)?;
            assert!(!manifest.ai.as_ref().unwrap().supported);
            // These are rejection tests. Never put either example guest in a release.
            registry
                .add(manifest, Some(vec![]), None, false)
                .map_err(anyhow::Error::msg)?;
        }
        let mut request = CapabilityRequest {
            capability: "example.time.format".into(),
            provider: None,
            input: json!({"milliseconds":83000}),
        };
        let supports = |r: &PluginRegistry| {
            r.supports_local_capability(caller, provider, "example.time.format")
        };
        assert!(supports(&registry));
        let a = registry.approval_key(caller).unwrap();
        let b = registry.approval_key(provider).unwrap();
        let dispatch = |a, b, req: &CapabilityRequest| {
            registry.dispatch_local_capability(caller, a, provider, b, req, "en-US")
        };
        assert!(
            dispatch("revoked", b, &request)
                .unwrap_err()
                .to_string()
                .contains("approval")
        );
        assert!(
            dispatch(a, "revoked", &request)
                .unwrap_err()
                .to_string()
                .contains("approval")
        );
        request.input = json!({"other":0});
        assert!(
            dispatch(a, b, &request)
                .unwrap_err()
                .to_string()
                .contains("schema")
        );
        let target = &mut registry.packages.get_mut(provider).unwrap().manifest;
        target.provides[0].version = "2.0.0".into();
        assert!(!supports(&registry));
        let target = &mut registry.packages.get_mut(provider).unwrap().manifest;
        target.provides[0].version = "1.0.0".into();
        target.tools[0].permissions.push(Permission::PlaybackRead);
        assert!(!supports(&registry));
        registry.packages.get_mut(provider).unwrap().manifest.tools[0]
            .permissions
            .pop();
        assert!(supports(&registry));
        registry
            .packages
            .get_mut(caller)
            .unwrap()
            .manifest
            .minimum_host_version = Some("3.1.0".into());
        assert!(!supports(&registry));
        Ok(())
    }
}
