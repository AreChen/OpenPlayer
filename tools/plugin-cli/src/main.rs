//! Build trusted local projects. Checking a third-party package never runs Cargo.
mod market;
mod pair;
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_runtime::{PluginRegistry, catalog::LocalPackage};
use openplayer_plugin_sdk::{PlaybackContext, PluginManifest};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const HELP: &str = "openplayer-plugin doctor
openplayer-plugin verify <file.opplugin>
openplayer-plugin submit <file.opplugin> <license> <commit> <YYYY-MM-DD>
openplayer-plugin new <id> <empty-directory> [--ai]
openplayer-plugin new-service <id> <empty-directory>
openplayer-plugin build <project>
openplayer-plugin check <file.opplugin.json|file.opplugin>
openplayer-plugin test <project>
openplayer-plugin pair <consumer-project> <provider-project> [button-id]
openplayer-plugin package <project> <new-output-directory>";

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let verb = args.first().and_then(|s| s.to_str()).unwrap_or("help");
    match (verb, args.as_slice()) {
        ("--help" | "-h" | "help", [] | [_]) => println!("{HELP}"),
        ("doctor", [_]) => market::doctor()?,
        ("verify", [_, file]) => market::verify(Path::new(file))?,
        ("submit", [_, file, license, commit, date]) => market::submit(
            Path::new(file),
            license.to_str().context("license")?,
            commit.to_str().context("commit")?,
            date.to_str().context("date")?,
        )?,
        ("new-service", [_, id, path]) => {
            service_project(id.to_str().context("invalid ID")?, Path::new(path))?
        }
        ("new", [_, id, path]) => scaffold(id.to_str().context("invalid ID")?, Path::new(path))?,
        ("new", [_, id, path, flag]) if flag == "--ai" => {
            let path = Path::new(path);
            scaffold(id.to_str().context("invalid ID")?, path)?;
            add_guide(path)?;
        }
        ("check", [_, path]) => {
            let m = PluginRegistry::check_file(Path::new(path)).map_err(anyhow::Error::msg)?;
            println!("{} {} • {} actions", m.id, m.version, m.actions.len());
        }
        ("build" | "test", [_, project]) => {
            let path = build(Path::new(project), None, verb == "test")?;
            println!("{}", path.display());
        }
        ("pair", [_, consumer, provider, buttons @ ..]) if buttons.len() <= 1 => {
            let button = buttons
                .first()
                .map(|s| s.to_str().context("invalid button ID"))
                .transpose()?;
            pair::run(Path::new(consumer), Path::new(provider), button)?;
        }
        ("package", [_, project, directory]) => {
            let path = build(Path::new(project), Some(Path::new(directory)), true)?;
            println!("{}", path.with_extension("").display());
        }
        _ => bail!("{HELP}"),
    }
    Ok(())
}

fn service_project(id: &str, path: &Path) -> Result<()> {
    let manifest = json!({
        "apiVersion":3,"minimumHostVersion":"3.6.0","ai":{"supported":false},
        "platforms":[openplayer_plugin_runtime::catalog::current_platform()],
        "id":id,"version":"0.1.0","name":{"en":"Playback clock","zhCn":"播放时钟"},
        "runtime":"service","permissions":["service","playbackRead"],
        "actions":[{"id":"clock","label":{"en":"Read clock","zhCn":"查看时间"},"command":{"type":"openService","minimumHostVersion":"2.3.0"}}]
    });
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    PluginManifest::from_json(&bytes).map_err(anyhow::Error::msg)?;
    let sdk = market::sdk_dependency()?;
    fs::create_dir(path).context("choose a new directory")?;
    fs::create_dir(path.join("src"))?;
    fs::write(path.join("manifest.json"), bytes)?;
    fs::write(path.join(".gitignore"), "/target\n")?;
    fs::write(
        path.join("rust-toolchain.toml"),
        include_str!("../../../rust-toolchain.toml"),
    )?;
    fs::write(
        path.join("Cargo.toml"),
        format!(
            r#"[package]
name = "clock-service"
edition = "2024"
version = "0.1.0"
publish = false
[workspace]
[dependencies]
openplayer-plugin-sdk = {{ {sdk} }}
"#
        ),
    )?;
    fs::write(
        path.join("src/main.rs"),
        r#"use openplayer_plugin_sdk::service::{serve, Reply};
fn main() -> std::io::Result<()> {
    serve(|request| Ok(Reply {
        message: Some(format!("{} ms", request.position_ms)),
        ..Reply::default()
    }))
}
"#,
    )?;
    Ok(())
}

fn scaffold(id: &str, path: &Path) -> Result<()> {
    let manifest = json!({
        "apiVersion":3,"minimumHostVersion":"3.0.0","ai":{"supported":false},
        "id":id,"version":"0.1.0","name":{"en":"Stream shortcut","zhCn":"网络流快捷入口"},
        "permissions":["openStream"],"runtime":"wasm",
        "actions":[{"id":"open","label":{"en":"Open stream","zhCn":"打开网络流"},"command":{"type":"openStreamDialog"}}],
        "playbackControl":{"icon":"stream","actions":["open"]}
    });
    PluginManifest::from_json(&serde_json::to_vec(&manifest)?).map_err(anyhow::Error::msg)?;
    let sdk = market::sdk_dependency()?;
    fs::create_dir(path).context("choose a new directory under an existing parent")?;
    fs::create_dir(path.join("src"))?;
    // A project outside the checkout otherwise silently uses rustup's default toolchain.
    fs::write(
        path.join("rust-toolchain.toml"),
        concat!(
            include_str!("../../../rust-toolchain.toml"),
            "\ntargets = [\"wasm32-unknown-unknown\"]\n"
        ),
    )?;
    fs::write(path.join(".gitignore"), "/target\n")?;
    fs::write(
        path.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::write(
        path.join("Cargo.toml"),
        format!(
            r#"[package]
name = "plugin-guest"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]

[lib]
crate-type = ["cdylib"]

[dependencies]
openplayer-plugin-sdk = {{ {sdk}, default-features = false }}

[profile.release]
opt-level = "z"
strip = true
lto = true
panic = "abort"
"#
        ),
    )?;
    fs::write(
        path.join("src/lib.rs"),
        r#"use openplayer_plugin_sdk::{PlaybackContext, export_plugin};

fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}

export_plugin!(invoke);

#[test]
fn only_declared_actions() {
    assert_eq!(invoke(0, PlaybackContext::default()), Some(0));
    assert_eq!(invoke(1, PlaybackContext::default()), None);
}
"#,
    )?;
    Ok(())
}

fn add_guide(path: &Path) -> Result<()> {
    let file = path.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&file)?)?;
    manifest["ai"] = json!({"supported":true,"skill":"SKILL.md"});
    manifest["tools"] = json!([{
        "id":"open","action":"open","permissions":["openStream"],
        "description":{"en":"Open the stream dialog","zhCn":"打开网络流对话框"},
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "outputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "examples":[{"input":{},"output":{}}]
    }]);
    let json = serde_json::to_vec_pretty(&manifest)?;
    PluginManifest::from_json(&json).map_err(anyhow::Error::msg)?;
    fs::write(
        path.join("SKILL.md"),
        "---\nname: stream-shortcut\ndescription: Open the player stream dialog.\n---\n\nCall `open` with `{}` when the user requests the dialog. The user enters the URL in the player.\n",
    )?;
    fs::write(file, json)?;
    Ok(())
}

fn guest(root: &Path, test: bool, runtime: openplayer_plugin_sdk::Runtime) -> Result<Vec<u8>> {
    if runtime == openplayer_plugin_sdk::Runtime::Theme {
        return openplayer_plugin_runtime::theme::ThemeBundle::from_directory(root)?.encode();
    }
    let cargo = || {
        let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        cmd.current_dir(root)
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS");
        cmd
    };
    ensure!(
        root.join("Cargo.toml").is_file(),
        "missing guest Cargo.toml"
    );
    let service = runtime == openplayer_plugin_sdk::Runtime::Service;
    if test {
        ensure!(
            cargo()
                .args(["test", if service { "--bins" } else { "--lib" }])
                .status()?
                .success(),
            "guest tests failed"
        );
    }
    let mut cmd = cargo();
    cmd.args([
        "build",
        if service { "--bins" } else { "--lib" },
        "--release",
    ]);
    if service {
        // A service is a standalone host executable. Cargo supplies its path even
        // on platforms whose executables have no file extension.
        cmd.env_remove("CARGO_BUILD_TARGET");
    } else {
        cmd.args([
            "--target",
            if runtime == openplayer_plugin_sdk::Runtime::Native {
                "x86_64-pc-windows-msvc"
            } else {
                "wasm32-unknown-unknown"
            },
        ]);
    }
    let build = cmd
        .arg("--message-format=json-render-diagnostics")
        .stderr(std::process::Stdio::inherit())
        .output()?;
    ensure!(build.status.success(), "guest build failed");
    let mut files = Vec::new();
    for line in build.stdout.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_slice(line)?;
        if msg["reason"] != "compiler-artifact" {
            continue;
        }
        if service {
            if msg["target"]["kind"] == json!(["bin"])
                && let Some(exe) = msg["executable"].as_str()
            {
                files.push(PathBuf::from(exe));
            }
        } else if msg["target"]["crate_types"]
            .as_array()
            .is_some_and(|types| types.iter().any(|name| name == "cdylib"))
            && let Some(paths) = msg["filenames"].as_array()
        {
            files.extend(
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|f| f.ends_with(runtime.extension()))
                    .map(PathBuf::from),
            );
        }
    }
    ensure!(files.len() == 1, "expected one plugin artifact");
    Ok(fs::read(&files[0])?)
}

fn build(root: &Path, output: Option<&Path>, test: bool) -> Result<PathBuf> {
    let source = fs::read(root.join("manifest.json")).context("expected manifest.json")?;
    let manifest = PluginManifest::from_json(&source).map_err(anyhow::Error::msg)?;
    let name = manifest
        .repository
        .as_ref()
        .map(|r| r.manifest.clone())
        .unwrap_or_else(|| format!("{}.opplugin.json", manifest.id));
    let mut files = vec![(name.clone(), source)];
    if let Some(guide) = LocalPackage::read_guide(root, &manifest)? {
        let relative = manifest
            .ai
            .as_ref()
            .and_then(|a| a.skill.as_ref())
            .context("missing guide path")?;
        let release_name = format!("{}.SKILL.md", name.trim_end_matches(".opplugin.json"));
        if output.is_some() && relative != &release_name {
            files.push((release_name, guide.as_bytes().to_vec()));
        }
        files.push((relative.clone(), guide.into_bytes()));
    }
    if let Some(runtime) = manifest.runtime {
        files.push((
            format!(
                "{}.{}",
                name.strip_suffix(".opplugin.json").unwrap(),
                runtime.extension()
            ),
            guest(root, test, runtime)?,
        ));
    }
    let parent = output
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let scratch = if output.is_some() {
        tempfile::tempdir_in(parent)?
    } else {
        tempfile::tempdir()?
    };
    for (filename, data) in &files {
        fs::create_dir_all(scratch.path().join(filename).parent().unwrap())?;
        fs::write(scratch.path().join(filename), data)?;
        if output.is_some() {
            let checksum = format!("{}  {filename}\n", hex::encode(Sha256::digest(data)));
            fs::write(scratch.path().join(format!("{filename}.sha256")), checksum)?;
        }
    }
    let path = scratch.path().join(&name);
    PluginRegistry::check_file(&path).map_err(anyhow::Error::msg)?;
    if test {
        let registry = PluginRegistry::load_single(&path).map_err(anyhow::Error::msg)?;
        let approved = registry
            .approval_key(&manifest.id)
            .context("missing approval")?;
        for source in &manifest.media_sources {
            if source.protocol == openplayer_plugin_sdk::SourceProtocol::Plugin {
                let request = openplayer_plugin_sdk::SourceRequest::List {
                    parent: String::new(),
                    offset: 0,
                    limit: 20,
                };
                registry.plan_source(&manifest.id, approved, &source.id, &request)?;
                ensure!(
                    registry
                        .plan_source(&manifest.id, "expired", &source.id, &request)
                        .is_err(),
                    "stale provider approval"
                );
            }
        }
        for tool in &manifest.tools {
            for example in &tool.examples {
                let request = openplayer_plugin_sdk::ToolRequest {
                    tool: tool.id.clone(),
                    input: example.input.clone(),
                };
                registry
                    .resolve_tool(&manifest.id, approved, &request, PlaybackContext::default())
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("tool {}", tool.id))?;
            }
        }
        for action in &manifest.actions {
            for loaded in [false, true] {
                let state = PlaybackContext {
                    loaded,
                    duration_ms: if loaded { 60_000 } else { 0 },
                    ..Default::default()
                };
                let command = registry
                    .resolve(&manifest.id, &action.id, state)
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("action {} (loaded={loaded})", action.id))?;
                if let Some((id, openplayer_plugin_sdk::HostAction::OpenView { .. })) = command {
                    registry.dispatch_view(
                        &manifest.id,
                        openplayer_plugin_sdk::ViewRequest {
                            action: id,
                            playback: Some(state),
                            ..Default::default()
                        },
                    )?;
                }
            }
        }
    }
    if let Some(out) = output {
        ensure!(!out.try_exists()?, "choose a new package directory");
        let archive = name.strip_suffix(".json").unwrap();
        let file = scratch.path().join(archive);
        LocalPackage::pack(&path, &file)?;
        let hash = hex::encode(Sha256::digest(fs::read(&file)?));
        fs::write(
            scratch.path().join(format!("{archive}.sha256")),
            format!("{hash}  {archive}\n"),
        )?;
        fs::rename(scratch.path(), out)?;
        Ok(out.join(name))
    } else {
        let out = root.join("target/openplayer");
        fs::create_dir_all(&out)?;
        for (filename, data) in files {
            fs::create_dir_all(out.join(&filename).parent().unwrap())?;
            fs::write(out.join(filename), data)?;
        }
        Ok(out.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn static_theme_packages_without_guest_or_skill() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(
            root.join("manifest.json"),
            r#"{"apiVersion":3,"runtime":"theme","ai":{"supported":false},"minimumHostVersion":"3.7.0","version":"1.0.0","id":"dev.example.slate","name":{"en":"Slate"},"permissions":[],"actions":[]}"#,
        )?;
        fs::write(
            root.join("theme.json"),
            r##"{"schemaVersion":1,"kind":"colors","colors":{"accent":"#def"}}"##,
        )?;
        let out = root.join("artifacts");
        build(root, Some(&out), true)?;
        let bundle = LocalPackage::read(&out.join("dev.example.slate.opplugin"))?
            .theme()?
            .unwrap();
        assert_eq!(bundle.theme.colors["accent"], "#def");
        Ok(())
    }
    #[test]
    fn guide_is_required_and_round_trips_in_opt_in_bundle() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("project");
        let out = temp.path().join("dist");
        scaffold("example.stream", &path)?;
        add_guide(&path)?;
        let file = path.join("manifest.json");
        let mut m: Value = serde_json::from_slice(&fs::read(&file)?)?;
        m.as_object_mut().unwrap().remove("runtime");
        fs::write(file, serde_json::to_vec(&m)?)?;
        build(&path, Some(&out), true)?;
        let bundle = LocalPackage::read(&out.join("example.stream.opplugin"))?;
        assert_eq!(bundle.manifest().tools.len(), 1);
        assert!(out.join("SKILL.md.sha256").is_file());
        fs::remove_file(path.join("SKILL.md"))?;
        assert!(build(&path, None, true).is_err());
        Ok(())
    }
    #[test]
    fn manifest_only_package_round_trips_and_never_replaces_an_output() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        let out = temp.path().join("dist");
        assert!(scaffold("../bad", &project).is_err());
        assert!(!project.exists());
        scaffold("example.stream", &project)?;
        let file = project.join("manifest.json");
        let mut m: Value = serde_json::from_slice(&fs::read(&file)?)?;
        m.as_object_mut().unwrap().remove("runtime");
        fs::write(file, serde_json::to_vec(&m)?)?;
        let path = build(&project, Some(&out), true)?;
        ensure!(path.is_file() && out.join("example.stream.opplugin.json.sha256").is_file());
        assert!(build(&project, Some(&out), true).is_err());
        Ok(())
    }
}
