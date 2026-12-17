//! Prepare a fresh, workspace-local Windows smoke-test profile. This never
//! changes an installed desktop profile or enables the desktop AI server.
use anyhow::{Context, Result, ensure};
use openplayer_automation::Engine;
use openplayer_plugin_runtime::{PlaybackContext, PluginRegistry, catalog::LocalPackage};
use openplayer_plugin_sdk::ToolRequest;
use serde_json::json;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

const PACKAGES: &[(&str, &str)] = &[
    ("network-stream", "network.stream"),
    ("capture-tools", "capture.tools"),
    ("subtitle-typography", "subtitle.typography"),
    ("segment-export", "segment.export"),
    ("ai-subtitles", "ai.subtitles"),
    ("dlssnr", "dlssnr"),
    ("xefg", "xefg"),
    ("iptv", "iptv"),
    ("multi-stream-wall", "multi.stream.wall"),
    ("media-library", "media.library"),
];

const WALL: &str = "dev.openplayer.multi.stream.wall";
const ENABLEMENT: &str = "nativePluginEnablement";

fn seed_plan(root: &Path, port: u16, scheduled: bool, iptv: &str) -> Result<()> {
    ensure!(port > 0);
    let url = format!("http://127.0.0.1:{port}/channels.m3u");
    let preferences = BTreeMap::from([(iptv, json!({"url":url}).to_string())]);
    openplayer_storage::insert_if_missing(
        &root.join("openplayer-settings.redb"),
        "nativePluginPreferences",
        &serde_json::to_string(&preferences)?,
    )?;
    let mut engine = Engine::open(root).map_err(anyhow::Error::msg)?;
    let schedule = if scheduled {
        json!({"kind":"sleep","seconds":5})
    } else {
        json!({"kind":"manual"})
    };
    engine.command("save",json!({
        "name":"Four channels",
        "schedule":schedule,
        "confirmed":true,
        "steps":[
            {"tool":"capability_call","arguments":{"capability":"iptv.search-many","input":{"queries":["News","Sports","Music","Weather"]}}},
            {"tool":"capability_call","arguments":{"capability":"wall.open","input":{"streams":{"$step":0,"path":"/streams"},"audioIndex":0}}},
            {"tool":"plugin_multi_stream_wall_focus","arguments":{"audioIndex":2},"when":{"step":1,"path":"/ok","equals":true}}
        ]
    })).map_err(anyhow::Error::msg)?;
    Ok(())
}

fn enable_wall(root: &Path) -> Result<()> {
    let registry = PluginRegistry::load(&root.join("plugins"), &[]);
    let key = registry.approval_key(WALL).context("Missing test wall")?;
    let path = root.join("openplayer-settings.redb");
    let settings = openplayer_storage::settings(&path, [ENABLEMENT])?;
    let mut enabled: BTreeMap<String, bool> =
        serde_json::from_str(settings.get(ENABLEMENT).context("Missing fixture grants")?)?;
    ensure!(
        enabled.get(key) == Some(&false),
        "Expected disabled test wall"
    );
    enabled.insert(key.to_owned(), true);
    openplayer_storage::write_settings(
        &path,
        &mut BTreeMap::from([(ENABLEMENT, Some(serde_json::to_string(&enabled)?))]),
    )
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let packages = PathBuf::from(args.next().context("Expected trusted local packages")?);
    let destination = PathBuf::from(args.next().context("Expected test storage under target")?);
    let mode = args
        .next()
        .map(|s| s.into_string().map_err(|_| anyhow::anyhow!("Invalid mode")))
        .transpose()?;
    ensure!(args.next().is_none(), "Unexpected argument");
    let target = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target")
        .canonicalize()?;
    let parent = destination
        .parent()
        .context("Expected a new storage directory")?
        .canonicalize()?;
    ensure!(
        parent.starts_with(&target),
        "Smoke profiles must stay under the workspace target"
    );
    let destination = parent.join(destination.file_name().context("Missing profile name")?);
    if mode.is_some() {
        ensure!(
            destination.ends_with("dev.openplayer.gpui-smoke-automation/storage"),
            "Expected temporary automation profile"
        );
    }
    if mode.as_deref() == Some("--enable-wall") {
        ensure!(destination.canonicalize()? == destination);
        return enable_wall(&destination);
    }
    let scheduled = mode
        .as_deref()
        .is_some_and(|s| s.starts_with("--scheduled-port="));
    let port = mode
        .as_deref()
        .map(|arg| {
            arg.strip_prefix("--automation-port=")
                .or_else(|| arg.strip_prefix("--scheduled-port="))
                .context("Expected --automation-port=<port>")?
                .parse::<u16>()
                .context("Invalid port")
        })
        .transpose()?;
    ensure!(!destination.try_exists()?, "Select a new smoke profile");
    let staging = tempfile::Builder::new()
        .prefix("smoke-")
        .tempdir_in(&parent)?;
    let root = staging.path().join("plugins");
    fs::create_dir(&root)?;
    let registry = PluginRegistry::load(&root, &[]);
    for (stem, suffix) in PACKAGES {
        let file = packages.join(format!("{stem}.opplugin"));
        let package = LocalPackage::read(&file).with_context(|| file.display().to_string())?;
        let manifest = package.manifest();
        ensure!(
            manifest.id == format!("dev.openplayer.{suffix}") && manifest.api_version == 3,
            "Unexpected package {stem}"
        );
        registry.install_local(&root, package)?;
    }
    let registry = PluginRegistry::load(&root, &[]);
    ensure!(
        registry.diagnostics().is_empty(),
        "{:?}",
        registry.diagnostics()
    );
    let mut approvals = BTreeMap::new();
    for manifest in registry.plugins() {
        let key = registry
            .approval_key(&manifest.id)
            .context("Missing approval key")?;
        ensure!(
            registry.skill(&manifest.id, key).is_some(),
            "Missing Skill for {}",
            manifest.id
        );
        for tool in &manifest.tools {
            for example in &tool.examples {
                let request = ToolRequest {
                    tool: tool.id.clone(),
                    input: example.input.clone(),
                };
                registry
                    .resolve_tool(&manifest.id, key, &request, PlaybackContext::default())
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("{}.{}", manifest.id, tool.id))?;
                tool.validate_output(&example.output)
                    .map_err(anyhow::Error::msg)?;
            }
        }
        approvals.insert(&manifest.id, key);
    }
    ensure!(approvals.len() == PACKAGES.len(), "Incomplete fixture");
    let enabled = approvals
        .iter()
        .map(|(id, key)| (*key, scheduled || port.is_none() || id.as_str() != WALL))
        .collect::<BTreeMap<_, _>>();
    let path = staging.path().join("openplayer-settings.redb");
    fs::create_dir(staging.path().join("captures"))?;
    let capture = json!({"directory":destination.join("captures"),"reveal":false}).to_string();
    openplayer_storage::insert_if_missing(&path, "nativeCaptureOptions", &capture)?;
    let value = serde_json::to_string(&enabled)?;
    let setting = ENABLEMENT;
    ensure!(openplayer_storage::insert_if_missing(&path, setting, &value)?.is_none());
    ensure!(openplayer_storage::settings(&path, [setting])?.get(setting) == Some(&value));
    if let Some(port) = port {
        seed_plan(
            staging.path(),
            port,
            scheduled,
            registry
                .approval_key("dev.openplayer.iptv")
                .context("Missing IPTV")?,
        )?;
    }
    fs::rename(staging.path(), &destination)?;
    println!("{}", serde_json::to_string(&approvals)?);
    Ok(())
}
