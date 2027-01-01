use super::*;
use openplayer_plugin_sdk::{HostAction, NativePanel, Permission};

fn fixture() -> PluginManifest {
    PluginManifest::from_json(include_bytes!(
        "../../../../openplayer-plugin-sdk/examples/host-operations-v3.opplugin.json"
    ))
    .unwrap()
}

fn capture() -> PluginManifest {
    let mut manifest = fixture();
    manifest.id = "dev.openplayer.capture.tools".into();
    manifest.minimum_host_version = Some("3.4.0".into());
    manifest.actions[1].id = "save-screenshot".into();
    manifest.tools[1].id = "screenshot".into();
    manifest.tools[1].action = "save-screenshot".into();
    manifest.provides = vec![HostOperation::Screenshot.provider("screenshot")];
    manifest.provides[0].capability = "capture.screenshot".into();
    manifest.validate().unwrap();
    manifest
}

#[test]
fn compatibility_requires_the_original_binding_action_schema_and_permissions() {
    let mut m = capture();
    let find = |m: &PluginManifest| lookup(m, &m.tools[1]);
    assert_eq!(find(&m), Ok(Some(HostOperation::Screenshot)));
    m.provides[0].version = "2.0.0".into();
    assert!(find(&m).is_err());
    m.provides.clear();
    assert!(find(&m).is_err());
    let mut m = capture();
    m.actions[1].command = HostAction::OpenStreamDialog;
    m.permissions.push(Permission::OpenStream);
    m.tools[1].permissions.push(Permission::OpenStream);
    m.validate().unwrap();
    assert!(find(&m).is_err());
    let mut m = capture();
    m.tools[1].permissions.clear();
    assert!(find(&m).is_err());
    let mut m = capture();
    m.tools[1].input_schema["properties"]["path"] = json!({"type":"string"});
    m.validate().unwrap();
    assert!(find(&m).is_err());
    let mut m = capture();
    m.id = "org.example.unrelated".into();
    assert_eq!(find(&m), Ok(None));
    let mut m = capture();
    m.minimum_host_version = Some("4.4.0".into());
    assert_eq!(find(&m), Ok(None));
}

#[test]
fn older_exports_keep_their_synchronous_range_and_output() {
    let mut m = fixture();
    m.id = "dev.openplayer.segment.export".into();
    m.minimum_host_version = Some("3.0.0".into());
    m.runtime = Some(openplayer_plugin_sdk::Runtime::Wasm);
    m.actions.truncate(1);
    m.tools.truncate(1);
    m.provides.truncate(1);
    m.actions[0].id = "open".into();
    m.actions[0].command = HostAction::OpenView {
        view: serde_json::from_value(json!({"minimumHostVersion":"3.0.0"})).unwrap(),
    };
    let tool = &mut m.tools[0];
    tool.id = "export".into();
    tool.action = "open".into();
    tool.permissions = HostOperation::ExportSegment.permissions().to_vec();
    m.permissions.clone_from(&tool.permissions);
    tool.input_schema = json!({"type":"object", "properties":{
        "startMs":{"type":"integer"}, "endMs":{"type":"integer"}},
        "required":["startMs","endMs"],"additionalProperties":false});
    tool.examples[0].input = json!({"startMs":100,"endMs":500});
    m.provides[0].capability = "segment.export".into();
    m.provides[0].tool = "export".into();
    m.validate().unwrap();
    assert_eq!(
        lookup(&m, &m.tools[0]),
        Ok(Some(HostOperation::ExportSegment))
    );
    m.actions[0].command = HostAction::OpenPanel {
        panel: NativePanel::Capture,
    };
    assert!(lookup(&m, &m.tools[0]).is_err());
}

/// Read only manifests, without loading, executing or installing any module.
#[test]
#[ignore = "set OPENPLAYER_OPERATION_CATALOG to the v3.8.0 release manifests"]
fn official_operations_and_independent_equivalents() {
    let root = std::path::PathBuf::from(std::env::var_os("OPENPLAYER_OPERATION_CATALOG").unwrap());
    let mut seen = std::collections::BTreeSet::new();
    for stem in [
        "ai-subtitles",
        "capture-tools",
        "iptv",
        "multi-stream-wall",
        "network-stream",
        "segment-export",
        "subtitle-typography",
    ] {
        let bytes = std::fs::read(root.join(format!("{stem}.opplugin.json"))).unwrap();
        let legacy = PluginManifest::from_json(&bytes).unwrap();
        let mut third_party = legacy.clone();
        third_party.id = format!("org.example.{stem}");
        third_party.minimum_host_version = Some("4.4.0".into());
        third_party.provides.clear();
        for (i, tool) in legacy.tools.iter().enumerate() {
            let op = lookup(&legacy, tool)
                .unwrap_or_else(|e| panic!("{stem} {}: {e}", tool.id))
                .unwrap();
            seen.insert(op.capability());
            let own = &mut third_party.tools[i];
            own.id = format!("delegate-{i}");
            third_party.provides.push(op.provider(&own.id));
            for example in &tool.examples {
                op.validate_input(&example.input).unwrap();
                tool.validate_output(&example.output).unwrap();
            }
        }
        third_party.validate().unwrap();
        for tool in &third_party.tools {
            assert!(third_party.host_operation(&tool.id).is_some());
            assert_eq!(lookup(&third_party, tool), Ok(None));
        }
    }
    assert_eq!(seen.len(), HostOperation::ALL.len());
}
