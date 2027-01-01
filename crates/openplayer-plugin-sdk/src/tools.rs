//! API 3 declarations and data messages. The host owns caller identity, authorization,
//! media scope, deadlines and cancellation. A request cannot supply any of those.
mod operations;
pub use operations::HostOperation;

use std::collections::HashSet;

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    API_VERSION_3, LocalizedText, Permission, PluginManifest, manifest::identifier,
    tool_schema::Schema,
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AiSupport {
    pub supported: bool,
    /// A single packaged Markdown file relative to the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolDeclaration {
    pub id: String,
    /// References a declared action in this package.
    pub action: String,
    pub description: LocalizedText,
    pub permissions: Vec<Permission>,
    pub input_schema: Value,
    pub output_schema: Value,
    pub examples: Vec<ToolExample>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToolExample {
    pub input: Value,
    pub output: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CapabilityProvider {
    pub capability: String,
    /// The interface version, independent of the package version.
    pub version: String,
    pub tool: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequirement {
    pub capability: String,
    /// A Cargo-style version requirement, e.g. ^1.2.
    pub version: String,
}

impl CapabilityRequirement {
    pub fn matches(&self, provider: &CapabilityProvider) -> bool {
        self.capability == provider.capability && self.accepts_version(&provider.version)
    }

    fn accepts_version(&self, version: &str) -> bool {
        VersionReq::parse(&self.version)
            .is_ok_and(|req| Version::parse(version).is_ok_and(|v| req.matches(&v)))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToolRequest {
    pub tool: String,
    pub input: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequest {
    pub capability: String,
    /// One-time plugin selection. Never fall back if the selected provider fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub input: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub enum ToolResult {
    Accepted,
    Succeeded { output: Value },
    Cancelled,
    Failed { message: String },
}

impl ToolDeclaration {
    pub fn validate_input(&self, input: &Value) -> Result<(), String> {
        Schema::parse(&self.input_schema)?.validate(input)
    }

    pub fn validate_output(&self, output: &Value) -> Result<(), String> {
        Schema::parse(&self.output_schema)?.validate(output)
    }

    pub fn validate_result(&self, result: &ToolResult) -> Result<(), String> {
        match result {
            ToolResult::Succeeded { output } => self.validate_output(output),
            ToolResult::Failed { message } if !crate::manifest::human_text(message, 1024) => {
                Err("invalid tool error message".into())
            }
            _ => Ok(()),
        }
    }

    fn validate(&self, manifest: &PluginManifest) -> Result<(), String> {
        let action = manifest
            .actions
            .iter()
            .find(|a| a.id == self.action)
            .ok_or("unknown tool action")?;
        if !identifier(&self.id) || !self.description.valid() {
            return Err("invalid tool ID or description".into());
        }
        if !self.permissions.contains(&action.command.permission())
            || self.permissions.iter().collect::<HashSet<_>>().len() != self.permissions.len()
            || !self
                .permissions
                .iter()
                .all(|p| manifest.permissions.contains(p))
        {
            return Err("invalid tool permissions".into());
        }
        if !(1..=8).contains(&self.examples.len()) {
            return Err("expected 1–8 tool examples".into());
        }
        let input = Schema::parse(&self.input_schema)?;
        let output = Schema::parse(&self.output_schema)?;
        for example in &self.examples {
            input.validate(&example.input)?;
            output.validate(&example.output)?;
        }
        Ok(())
    }
}

impl PluginManifest {
    /// Check the tool contract independently of whether AI access is enabled.
    /// The host must additionally check grants before dispatch and delivery.
    pub fn validate_request(&self, request: &ToolRequest) -> Result<&ToolDeclaration, String> {
        let tool = self
            .tools
            .iter()
            .find(|t| self.api_version == API_VERSION_3 && t.id == request.tool)
            .ok_or("unknown tool")?;
        tool.validate_input(&request.input)?;
        if let Some(operation) = self.host_operation(&request.tool) {
            operation.validate_input(&request.input)?;
        }
        Ok(tool)
    }

    pub(crate) fn validate_extensions(&self) -> Result<(), String> {
        if self.api_version != API_VERSION_3 {
            if self.minimum_host_version.is_some()
                || self.settings_ui.is_some()
                || self.ai.is_some()
                || !self.tools.is_empty()
                || !self.provides.is_empty()
                || !self.requires.is_empty()
                || self
                    .permissions
                    .iter()
                    .any(|p| matches!(p, Permission::MediaList | Permission::FrameRead))
            {
                return Err("extension declarations require API 3".into());
            }
            return Ok(());
        }
        let minimum = self
            .minimum_host_version
            .as_deref()
            .ok_or("missing minimumHostVersion")?;
        let version = Version::parse(minimum).map_err(|e| e.to_string())?;
        if !(3..=crate::MAX_HOST_MAJOR).contains(&version.major) || !version.pre.is_empty() {
            return Err("API 3 requires a stable 3.x or 4.x host".into());
        }
        if let Some(ui) = &self.settings_ui {
            if version < Version::new(3, 9, 0) {
                return Err("settingsUi requires host >= 3.9.0".into());
            }
            ui.validate(self)?;
        }
        let ai = self.ai.as_ref().ok_or("API 3 requires ai.supported")?;
        if ai.supported {
            if self.tools.is_empty() || !ai.skill.as_deref().is_some_and(valid_skill_path) {
                return Err("AI support requires tools and a relative SKILL.md path".into());
            }
        } else if ai.skill.is_some() {
            return Err("a plugin without AI support cannot install a skill".into());
        }

        if self.tools.len() > 32 || self.provides.len() > 32 || self.requires.len() > 32 {
            return Err("too many tools or capabilities".into());
        }
        let mut tools = HashSet::new();
        for tool in &self.tools {
            if !tools.insert(&tool.id) {
                return Err("duplicate tool ID".into());
            }
            tool.validate(self)?;
        }
        let mut capabilities = HashSet::new();
        let mut bound = HashSet::new();
        for provider in &self.provides {
            if !identifier(&provider.capability)
                || !capabilities.insert(&provider.capability)
                || !tools.contains(&provider.tool)
                || provider.capability == "openplayer.host"
                || Version::parse(&provider.version).is_err()
            {
                return Err("invalid capability provider".into());
            }
            if provider.capability.starts_with(operations::PREFIX) {
                if version < Version::new(4, 4, 0) || !bound.insert(&provider.tool) {
                    return Err(
                        "expected one host operation per tool and minimumHostVersion >= 4.4.0"
                            .into(),
                    );
                }
                let operation = HostOperation::from_capability(&provider.capability)
                    .ok_or("unknown host operation")?;
                let tool = self
                    .tools
                    .iter()
                    .find(|t| t.id == provider.tool)
                    .ok_or("unknown tool")?;
                if provider.version != HostOperation::VERSION {
                    return Err("unsupported host operation version".into());
                }
                operation.validate_declaration(self, tool)?;
            }
        }
        capabilities.clear();
        for requirement in &self.requires {
            if !identifier(&requirement.capability)
                || !capabilities.insert(&requirement.capability)
                || VersionReq::parse(&requirement.version).is_err()
                || requirement.capability == "openplayer.host"
                || (requirement.capability.starts_with(operations::PREFIX)
                    && (version < Version::new(4, 4, 0)
                        || HostOperation::from_capability(&requirement.capability).is_none()
                        || !requirement.accepts_version(HostOperation::VERSION)))
            {
                return Err("invalid capability requirement".into());
            }
        }
        Ok(())
    }
}

/// Validate portable package paths even when building on a non-Windows system.
/// The installer must also verify containment and reject links before reading.
fn valid_skill_path(path: &str) -> bool {
    let mut components = path.rsplit('/');
    path.len() <= 240
        && components.next() == Some("SKILL.md")
        && components.all(|name| {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && !name.ends_with('.')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && !reserved_name(name)
        })
}

fn reserved_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}
