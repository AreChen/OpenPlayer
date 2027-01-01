//! Tools and guides are always resolved against the active, approved snapshot.
mod legacy;
use super::{MAX_SKILL, Package, PluginRegistry, read_file};
use openplayer_plugin_sdk::{
    CapabilityRequest, HostAction, HostOperation, Permission, PlaybackContext, PluginManifest,
    ToolRequest,
};
use std::{fs, path::Path};

pub(crate) fn skill_path(manifest: &PluginManifest) -> Option<&str> {
    manifest.ai.as_ref()?.skill.as_deref()
}

pub(crate) fn check_skill(manifest: &PluginManifest, text: Option<&str>) -> Result<(), String> {
    if skill_path(manifest).is_some() != text.is_some() {
        return Err("missing or undeclared plugin SKILL.md".into());
    }
    if let Some(text) = text
        && (text.len() > MAX_SKILL
            || text.trim().is_empty()
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')))
    {
        return Err("expected a static UTF-8 plugin guide within 64 KiB".into());
    }
    Ok(())
}

pub(crate) fn read_skill(root: &Path, manifest: &PluginManifest) -> Result<Option<String>, String> {
    let Some(relative) = skill_path(manifest) else {
        return Ok(None);
    };
    let mut path = root.to_owned();
    for part in relative.split('/') {
        path.push(part);
        let metadata =
            fs::symlink_metadata(&path).map_err(|e| format!("read plugin guide: {e}"))?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err("plugin guides cannot use reparse points".into());
            }
        }
        if metadata.is_symlink() {
            return Err("plugin guides cannot use symlinks".into());
        }
    }
    let bytes = read_file(&path, MAX_SKILL).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    check_skill(manifest, Some(&text))?;
    Ok(Some(text))
}

impl PluginRegistry {
    fn approved_package(&self, id: &str, approved: &str) -> Result<&Package, String> {
        self.packages
            .get(id)
            .filter(|p| p.approval_key == approved)
            .ok_or_else(|| "plugin missing or approval changed".into())
    }

    /// The caller must supply the active AI grant, independently of plugin activation.
    pub fn skill(&self, id: &str, approved: &str) -> Option<&str> {
        self.approved_package(id, approved).ok()?.skill.as_deref()
    }

    /// Resolve a binding on the approved snapshot. No caller-supplied
    /// operation name, plugin ID alone, or skill can redirect a tool.
    pub fn host_operation(
        &self,
        id: &str,
        approved: &str,
        name: &str,
    ) -> Result<Option<HostOperation>, String> {
        let manifest = &self.approved_package(id, approved)?.manifest;
        let tool = manifest
            .tools
            .iter()
            .find(|t| t.id == name)
            .ok_or("unknown tool")?;
        if let Some(operation) = manifest.host_operation(name) {
            return Ok(Some(operation));
        }
        legacy::lookup(manifest, tool)
    }

    /// Validate an approved request without allowing a guest to redirect it.
    /// The host must separately check media scope and tool grants at dispatch.
    pub fn resolve_tool(
        &self,
        id: &str,
        approved: &str,
        request: &ToolRequest,
        context: PlaybackContext,
    ) -> Result<HostAction, String> {
        let manifest = &self.approved_package(id, approved)?.manifest;
        let tool = manifest.validate_request(request)?;
        let operation = self.host_operation(id, approved, &request.tool)?;
        // Explicit operations were checked by validate_request. A legacy
        // request has no explicit binding, so apply the same semantic checks.
        if manifest.host_operation(&request.tool).is_none()
            && let Some(op) = operation
        {
            op.validate_input(&request.input)?;
        }
        let context = if tool.permissions.contains(&Permission::PlaybackRead) {
            context
        } else {
            PlaybackContext::default()
        };
        let (selected, command) = self
            .resolve(id, &tool.action, context)?
            .ok_or("tool action declined")?;
        if selected != tool.action
            || !tool.permissions.contains(&command.permission())
            || operation.is_some_and(|op| !op.accepts(&command, &tool.permissions))
        {
            return Err("tool action changed".into());
        }
        Ok(command)
    }

    /// Check the explicit or user-default provider against both current manifests.
    /// No implicit provider selection or remote fallback is performed here.
    pub fn resolve_capability(
        &self,
        caller: &str,
        caller_approval: &str,
        provider: &str,
        provider_approval: &str,
        request: &CapabilityRequest,
    ) -> Result<ToolRequest, String> {
        let source = &self.approved_package(caller, caller_approval)?.manifest;
        let target = &self.approved_package(provider, provider_approval)?.manifest;
        if request.provider.as_deref().is_some_and(|id| id != provider) {
            return Err("provider selection changed".into());
        }
        let requirement = source
            .requires
            .iter()
            .find(|r| r.capability == request.capability)
            .ok_or("undeclared capability requirement")?;
        let offer = target
            .provides
            .iter()
            .find(|offer| requirement.matches(offer))
            .ok_or("incompatible capability provider")?;
        let call = ToolRequest {
            tool: offer.tool.clone(),
            input: request.input.clone(),
        };
        target.validate_request(&call)?;
        Ok(call)
    }
}
