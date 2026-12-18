use anyhow::{Context, Result};
use openplayer_plugin_runtime::{
    HostAction, PlaybackContext, PluginRegistry, catalog::LocalPackage,
};
use openplayer_plugin_sdk::{
    CapabilityRequest, CapabilityRequirement, PluginManifest, PluginRepository,
};
use serde_json::json;
use std::{fs, path::Path};

fn sample() -> Result<PluginManifest> {
    let mut m = PluginManifest::from_json(include_bytes!(
        "../../openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json"
    ))
    .map_err(anyhow::Error::msg)?;
    m.repository = Some(PluginRepository {
        owner: "example".into(),
        name: "test".into(),
        manifest: "capture.opplugin.json".into(),
    });
    Ok(m)
}

fn write(dir: &Path, manifest: &PluginManifest, guide: &str) -> Result<()> {
    let path = dir.join("skills/smart-capture");
    fs::create_dir_all(&path)?;
    fs::write(path.join("SKILL.md"), guide)?;
    fs::write(
        dir.join("test.opplugin.json"),
        manifest.to_json().map_err(anyhow::Error::msg)?,
    )?;
    Ok(())
}

#[test]
fn local_install_update_and_rollback_bind_the_entire_guide() -> Result<()> {
    let src = tempfile::tempdir()?;
    let dst = tempfile::tempdir()?;
    let root = dst.path();
    let mut m = sample()?;
    let make = |m: &PluginManifest, text: &str| -> Result<LocalPackage> {
        write(src.path(), m, text)?;
        let bundle = src.path().join(format!("{}.opplugin", m.version));
        LocalPackage::pack(&src.path().join("test.opplugin.json"), &bundle)?;
        LocalPackage::read(&bundle)
    };
    let registry = PluginRegistry::default();
    assert!(make(&m, "bad\0guide").is_err());
    registry.install_local(root, make(&m, "original")?)?;
    let base = PluginRegistry::load(root, &[]);
    let old = base.approval_key(&m.id).context("missing approval")?;
    assert_eq!(base.skill(&m.id, old), Some("original"));
    m.version = "3.0.1".into();
    base.install_local(root, make(&m, "updated")?)?;
    let updated = PluginRegistry::load(root, &[]);
    assert!(updated.skill(&m.id, old).is_none());
    assert_eq!(
        updated.skill(&m.id, updated.approval_key(&m.id).unwrap()),
        Some("updated")
    );
    updated.rollback(root, &m.id)?;
    let previous = PluginRegistry::load(root, &[]);
    assert_eq!(previous.skill(&m.id, old), Some("original"));
    let guide = root.join(format!("package-{}/skills/smart-capture/SKILL.md", m.id));
    fs::write(&guide, "changed")?;
    assert!(PluginRegistry::load(root, &[]).skill(&m.id, old).is_none());
    fs::remove_file(guide)?;
    assert!(PluginRegistry::load(root, &[]).plugin(&m.id).is_none());
    Ok(())
}

#[test]
fn local_capabilities_pin_both_approvals_and_provider_selection() -> Result<()> {
    let src = tempfile::tempdir()?;
    let root = src.path();
    let provider = sample()?;
    write(root, &provider, "guide")?;
    let mut caller = provider.clone();
    caller.id = "example.caller".into();
    caller.ai.as_mut().unwrap().supported = false;
    caller.ai.as_mut().unwrap().skill = None;
    caller.tools.clear();
    caller.provides.clear();
    caller.requires = vec![CapabilityRequirement {
        capability: "example.frame.save".into(),
        version: "^1".into(),
    }];
    fs::write(
        root.join("caller.opplugin.json"),
        caller.to_json().map_err(anyhow::Error::msg)?,
    )?;
    let registry = PluginRegistry::load(root, &[]);
    let a = registry.approval_key(&caller.id).unwrap();
    let b = registry.approval_key(&provider.id).unwrap();
    let mut request = CapabilityRequest {
        capability: "example.frame.save".into(),
        provider: None,
        input: json!({}),
    };
    let resolve = |a, b, request: &CapabilityRequest| {
        registry.resolve_capability(&caller.id, a, &provider.id, b, request)
    };
    let tool = resolve(a, b, &request).map_err(anyhow::Error::msg)?;
    assert_eq!(
        registry.resolve_tool(&provider.id, b, &tool, PlaybackContext::default()),
        Ok(HostAction::CaptureScreenshot)
    );
    assert!(resolve("revoked", b, &request).is_err());
    assert!(resolve(a, "revoked", &request).is_err());
    request.provider = Some("other.source".into());
    assert!(resolve(a, b, &request).is_err());
    request.provider = None;
    request.input = json!({"command":"other"});
    assert!(resolve(a, b, &request).is_err());
    Ok(())
}

#[test]
fn host_support_uses_patch_and_major_version_precedence() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut m = sample()?;
    let path = root.path().join("test.opplugin.json");
    let mut host = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
    m.minimum_host_version = Some(format!("{host}+build"));
    write(root.path(), &m, "guide")?;
    assert!(PluginRegistry::check_file(&path).is_ok());
    host.patch += 1;
    m.minimum_host_version = Some(host.to_string());
    write(root.path(), &m, "guide")?;
    assert!(PluginRegistry::check_file(&path).is_err());
    Ok(())
}
