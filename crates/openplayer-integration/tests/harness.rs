use std::{
    fs,
    path::{Path, PathBuf},
};

use openplayer_integration::{Harness, PluginGuide, Status, Target, sync, sync_skills};
use serde_json::{Value, json};
use toml_edit::DocumentMut;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn fixture(root: &Path) -> Target {
    let exe = root
        .join("OpenPlayer Dev.app/Contents/MacOS")
        .join(format!("openplayer-mcp{}", std::env::consts::EXE_SUFFIX));
    write(&exe, "fixture");
    Target::new(exe, root.join("本地 数据"), root.join("home"))
}

fn paths(client: Harness, target: &Target) -> (PathBuf, PathBuf) {
    let (config, skills) = match client {
        Harness::Codex => (".codex/config.toml", ".agents/skills"),
        Harness::ClaudeCode => (".claude.json", ".claude/skills"),
        Harness::Pi => (".pi/agent/mcp.json", ".pi/agent/skills"),
        Harness::OpenCode => (".config/opencode/opencode.jsonc", ".config/opencode/skills"),
    };
    (target.home.join(config), target.home.join(skills))
}

fn guide(id: &str) -> PluginGuide {
    PluginGuide {
        id: id.into(),
        version: "1.0.0".into(),
        markdown: "Inspect only the selected frame.".into(),
    }
}

#[test]
fn discovery_and_auto_refresh_never_enroll_clients() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    for client in Harness::ALL {
        assert_eq!(client.status(&target).unwrap(), Status::Missing);
    }
    sync(&target, &[]).unwrap();
    sync_skills(&target, &[guide("test.plugin")]).unwrap();
    assert!(!target.home.exists());
    assert!(!target.profile.exists());
}

#[test]
fn revocation_survives_a_broken_registration_and_preserves_edited_skill() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    let client = Harness::Codex;
    client.install(&target, &[guide("example.demo")]).unwrap();
    let (config, skills) = paths(client, &target);
    let edited = skills.join("openplayer-plugin-dev/SKILL.md");
    write(&edited, "personal content");
    write(&config, "invalid toml");
    assert!(sync(&target, &[]).is_err());
    assert_eq!(read(config), "invalid toml");
    assert_eq!(read(edited), "personal content");
    let root = skills.join("openplayer/references/plugins");
    assert!(!root.join("plugin-example.demo.md").exists());
    assert!(!read(root.join("index.md")).contains("example.demo"));
}

#[test]
fn install_upgrade_repair_and_remove_for_every_client() {
    for client in Harness::ALL {
        let temp = tempfile::tempdir().unwrap();
        let mut target = fixture(temp.path());
        let (config, skills) = paths(client, &target);
        write(
            &config,
            match client {
                Harness::Codex => {
                    "# keep this comment\n[mcp_servers.other]\ncommand = 'keep-this'\n"
                }
                Harness::OpenCode => {
                    "{\n // keep this comment\n \"mcp\":{\"other\":{\"command\":[\"keep-this\"]}},\n}"
                }
                _ => {
                    r#"{"projects":{"dir":{"id":2}},"mcpServers":{"other":{"command":"keep-this"}}}"#
                }
            },
        );
        client.install(&target, &[]).unwrap();
        let original = read(&config);
        client.install(&target, &[]).unwrap();
        assert_eq!(original, read(&config));
        assert_eq!(client.status(&target).unwrap(), Status::Installed);
        for other in Harness::ALL.into_iter().filter(|&c| c != client) {
            let (file, dir) = paths(other, &target);
            assert!(!file.exists());
            assert!(!dir.exists());
        }
        for file in [
            "openplayer/SKILL.md",
            "openplayer-plugin-dev/SKILL.md",
            "openplayer-plugin-dev/references/sdk.md",
        ] {
            let path = skills.join(file);
            for link in read(&path).split("](").skip(1) {
                let dest = link.split_once(')').unwrap().0;
                assert!(path.parent().unwrap().join(dest).is_file(), "{dest}");
            }
        }
        let data: Value = serde_json::from_str(&read(
            skills.join("openplayer-plugin-dev/references/examples/smart-capture-v3.opplugin.json"),
        ))
        .unwrap();
        assert_eq!(data["apiVersion"], 3);
        let disabled = match client {
            Harness::Codex => {
                let doc = original.parse::<DocumentMut>().unwrap();
                let server = &doc["mcp_servers"]["openplayer"];
                assert_eq!(server["command"].as_str(), target.executable.to_str());
                assert_eq!(server["args"][0].as_str(), Some("--profile"));
                assert_eq!(server["args"][1].as_str(), target.profile.to_str());
                format!("{original}\nenabled = false\ncustom = 'preserve'\n")
            }
            Harness::OpenCode => {
                assert!(original.contains("\"local\""));
                original.replace(
                    "\"type\":",
                    "\"enabled\":false,\"custom\":\"preserve\",\"type\":",
                )
            }
            _ => {
                let mut data: Value = serde_json::from_str(&original).unwrap();
                let entry = &mut data["mcpServers"]["openplayer"];
                assert_eq!(entry["type"], "stdio");
                assert_eq!(entry["command"], json!(target.executable));
                assert_eq!(entry["args"], json!(["--profile", target.profile]));
                entry["custom"] = json!("preserve");
                if client == Harness::Pi {
                    assert_eq!(entry["exposure"], "direct");
                    entry["enabled"] = json!(false);
                } else {
                    data["disabledMcpServers"] = json!(["openplayer"]);
                }
                data.to_string()
            }
        };
        write(&config, &disabled);
        assert_eq!(client.status(&target).unwrap(), Status::Disabled);
        target.executable = temp
            .path()
            .join("upgraded")
            .join(target.executable.file_name().unwrap());
        write(&target.executable, "new fixture");
        assert_eq!(client.status(&target).unwrap(), Status::NeedsRepair);
        sync(&target, &[]).unwrap();
        assert_eq!(client.status(&target).unwrap(), Status::Disabled);
        assert!(read(&config).contains("upgraded"));
        assert!(read(&config).contains("preserve"));
        fs::remove_file(skills.join("openplayer/SKILL.md")).unwrap();
        assert_eq!(client.status(&target).unwrap(), Status::NeedsRepair);
        client.install(&target, &[]).unwrap();
        assert_eq!(client.status(&target).unwrap(), Status::Disabled);
        let extra = skills.join("openplayer/notes.md");
        write(&extra, "personal");
        client.remove(&target).unwrap();
        client.remove(&target).unwrap();
        assert_eq!(client.status(&target).unwrap(), Status::Missing);
        assert_eq!(read(extra), "personal");
        assert!(!skills.join("openplayer/SKILL.md").exists());
        assert!(!skills.join("openplayer-plugin-dev").exists());
        let text = read(config);
        assert!(text.contains("keep-this"));
        if matches!(client, Harness::Codex | Harness::OpenCode) {
            assert!(text.contains("keep this comment"));
        } else {
            assert!(text.contains("projects"));
        }
    }
}

#[test]
fn edited_files_and_foreign_registrations_are_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    let client = Harness::ClaudeCode;
    let (config, skills) = paths(client, &target);
    let foreign = r#"{"mcpServers":{"openplayer":{"type":"stdio","command":"another","args":[]}}}"#;
    write(&config, foreign);
    assert_eq!(client.status(&target).unwrap(), Status::Conflict);
    assert!(client.install(&target, &[]).is_err());
    client.remove(&target).unwrap();
    assert_eq!(read(&config), foreign);
    assert!(!skills.exists());
    write(&config, "{}");
    let file = skills.join("openplayer-plugin-dev/SKILL.md");
    write(&file, "personal");
    assert!(client.install(&target, &[]).is_err());
    assert_eq!(read(&config), "{}");
    fs::remove_file(&file).unwrap();
    client.install(&target, &[]).unwrap();
    let original = read(&config);
    write(&file, "edited");
    assert_eq!(client.status(&target).unwrap(), Status::Conflict);
    assert!(sync(&target, &[]).is_err());
    assert!(client.remove(&target).is_err());
    assert_eq!(read(&config), original);
    assert_eq!(read(&file), "edited");
    fs::remove_file(&file).unwrap();
    write(&config, foreign);
    assert!(client.remove(&target).is_err());
    assert_eq!(read(&config), foreign);
}

#[test]
fn authorized_static_guides_track_grant_update_and_revocation() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    let client = Harness::Codex;
    client.install(&target, &[]).unwrap();
    let (config, skills) = paths(client, &target);
    let original = read(&config);
    let plugins = skills.join("openplayer/references/plugins");
    let index = plugins.join("index.md");
    let file = plugins.join("plugin-example.demo.md");
    for invalid in ["../example", "evil/../../config.toml", "..\\exploit"] {
        assert!(sync_skills(&target, &[guide(invalid)]).is_err());
    }
    assert!(sync_skills(&target, &[guide("Name"), guide("name")]).is_err());
    let mut plugin = guide("example.demo");
    sync_skills(&target, &[plugin.clone()]).unwrap();
    assert_eq!(read(&file), plugin.markdown);
    assert!(read(&index).contains("plugin-example.demo.md"));
    plugin.markdown = "Second version".into();
    plugin.version = "2.0.0".into();
    sync_skills(&target, &[plugin]).unwrap();
    assert_eq!(read(&file), "Second version");
    assert!(read(&index).contains("2.0.0"));
    sync_skills(&target, &[]).unwrap();
    assert!(!file.exists());
    assert!(!read(&index).contains("example.demo"));
    assert_eq!(read(&config), original);
}

#[test]
fn nested_opencode_and_duplicate_or_deleted_registrations() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    let client = Harness::OpenCode;
    let (config, _) = paths(client, &target);
    let old = config.with_file_name("opencode.json");
    write(&old, r#"{"mcp":{"servers":{}}}"#);
    client.install(&target, &[]).unwrap();
    assert!(!config.exists());
    let data: Value = serde_json::from_str(&read(&old)).unwrap();
    let server = &data["mcp"]["servers"]["openplayer"];
    assert_eq!(server["codemode"], false);
    assert_eq!(
        server["command"],
        json!([target.executable, "--profile", target.profile])
    );
    write(&config, &read(&old));
    assert!(sync(&target, &[]).is_err());
    fs::remove_file(&config).unwrap();
    write(&old, "{}");
    assert!(sync(&target, &[]).is_err());
    assert_eq!(read(&old), "{}");
    client.install(&target, &[]).unwrap();
    assert_eq!(client.status(&target).unwrap(), Status::Installed);
}

#[test]
fn malformed_client_config_and_missing_executable_leave_skills_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let target = fixture(temp.path());
    let client = Harness::Pi;
    let (file, skills) = paths(client, &target);
    for raw in [
        "[]",
        r#"{"mcpServers":null}"#,
        r#"{"mcpServers":{},"mcpServers":{}}"#,
        "{",
    ] {
        write(&file, raw);
        assert!(client.install(&target, &[]).is_err());
        assert_eq!(read(&file), raw);
        assert!(!skills.exists());
    }
    write(&file, "{}");
    fs::remove_file(&target.executable).unwrap();
    assert!(client.install(&target, &[]).is_err());
    assert_eq!(read(&file), "{}");
    assert!(!skills.exists());
}
