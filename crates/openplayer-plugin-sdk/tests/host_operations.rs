#![cfg(feature = "manifest")]

use openplayer_plugin_sdk::{HostOperation as Op, PluginManifest, ToolRequest};
use serde_json::json;

fn sample() -> PluginManifest {
    PluginManifest::from_json(include_bytes!(
        "../examples/host-operations-v3.opplugin.json"
    ))
    .unwrap()
}

#[test]
fn binding_is_explicit_and_independent_of_names_and_ai() {
    let mut m = sample();
    m.id = "org.learn.practice".into();
    let ai = m.ai.as_mut().unwrap();
    ai.supported = false;
    ai.skill = None;
    m.validate().unwrap();
    assert_eq!(m.host_operation("resize-text"), Some(Op::SubtitleScale));
    assert_eq!(m.host_operation("remember"), Some(Op::Screenshot));
    let shot = |input| {
        m.validate_request(&ToolRequest {
            tool: "remember".into(),
            input,
        })
        .is_ok()
    };
    assert!(shot(json!({"subtitles":false})));
    assert!(!shot(json!({"source":"original"}))); // optional field omitted by provider
    assert!(!shot(json!({"path":"user-chosen.png"})));
    m.provides[0].capability = "typography.scale".into();
    m.validate().unwrap();
    assert_eq!(m.host_operation("resize-text"), None);
}

#[test]
fn rejects_other_versions_unknown_names_wrong_actions_and_permission_substitution() {
    let reject = |change: fn(&mut PluginManifest)| {
        let mut m = sample();
        change(&mut m);
        assert!(m.validate().is_err());
    };
    reject(|m| m.minimum_host_version = Some("4.3.0".into()));
    reject(|m| m.provides[0].version = "1.1.0".into());
    reject(|m| m.provides[0].capability = "openplayer.host".into());
    reject(|m| m.provides[0].capability = "openplayer.host.example".into());
    reject(|m| m.provides.push(Op::StartRecording.provider("resize-text")));
    reject(|m| m.provides[0].tool = "remember".into());
    reject(|m| m.provides[0].tool = "example.other.resize-text".into());
    reject(|m| m.tools[0].permissions.clear());
    reject(|m| {
        m.permissions.pop();
    });
    reject(|m| {
        m.tools[0].action = "snapshot".into();
        m.tools[0].permissions = m.permissions.clone();
    });
    reject(|m| m.tools[0].input_schema["properties"]["path"] = json!({"type":"string"}));
    reject(|m| m.tools[0].output_schema["properties"]["secret"] = json!({"type":"string"}));
    reject(|m| m.tools[0].examples[0].input = json!({"scale":40}));
}

#[test]
fn a_requirement_cannot_bypass_the_host_or_contract_version() {
    use openplayer_plugin_sdk::CapabilityRequirement;
    let mut m = sample();
    m.provides.clear();
    m.requires = vec![CapabilityRequirement {
        capability: Op::Screenshot.capability().into(),
        version: "^1".into(),
    }];
    m.validate().unwrap();
    m.requires[0].version = "^2".into();
    assert!(m.validate().is_err());
    m.requires[0].version = "^1".into();
    m.requires[0].capability = "openplayer.host.example".into();
    assert!(m.validate().is_err());
    m.requires[0].capability = Op::Screenshot.capability().into();
    m.minimum_host_version = Some("4.3.0".into());
    assert!(m.validate().is_err());
}

#[test]
fn every_operation_has_a_unique_name_closed_schemas_and_checked_permissions() {
    let mut names = std::collections::BTreeSet::new();
    for &op in Op::ALL {
        assert!(names.insert(op.capability()));
        assert_eq!(Op::from_capability(op.capability()), Some(op));
        assert_eq!(op.provider("tool").version, Op::VERSION);
        assert!(!op.permissions().is_empty());
        for schema in [op.input_schema(), op.output_schema()] {
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(schema["type"], "object");
        }
        assert!(
            op.validate_input(&json!({"plugin":"another.plugin"}))
                .is_err()
        );
    }
}

#[test]
fn validate_parameters_before_running_the_target() {
    for (op, input) in [
        (Op::SubtitleScale, json!({"scale":0.1})),
        (Op::SubtitleScale, json!({"scale":4.1})),
        (Op::StartRecording, json!({"maxFps":0})),
        (Op::StartRecording, json!({"maxFps":241})),
        (Op::Screenshot, json!({"source":"custom"})),
        (Op::OpenWall, json!({"streams":["stream"],"audioIndex":1})),
        (Op::FocusWall, json!({"audioIndex":-1})),
        (Op::ChannelSearch, json!({"query":" "})),
        (Op::ChannelSearchMany, json!({"queries":[]})),
        (Op::ExportSegment, json!({"startMs":900,"endMs":100})),
        (Op::ExportSegment, json!({"quality":101})),
        (Op::ExportQueue, json!({"jobId":0})),
        (Op::ExportQueue, json!({"jobId":1,"action":"remove"})),
        (Op::Translate, json!({"language":" "})),
        (Op::Recognize, json!({"endpoint":"https://example.org"})),
        (Op::ExportSubtitles, json!({"path":"other.srt"})),
    ] {
        assert!(op.validate_input(&input).is_err(), "{op:?}");
    }
    Op::SubtitleScale
        .validate_input(&json!({"scale":0.25}))
        .unwrap();
    Op::SubtitleScale
        .validate_input(&json!({"scale":4}))
        .unwrap();
    Op::StartRecording
        .validate_input(&json!({"maxFps":240}))
        .unwrap();
}

#[cfg(feature = "host-operations")]
#[test]
fn only_a_bounded_click_on_the_same_package_can_invoke_a_tool() {
    use openplayer_plugin_sdk::{Permission, ViewCommand, ViewEvent, ViewRequest, ViewResponse};
    let click = ViewRequest {
        event: ViewEvent::Click { id: "do".into() },
        ..Default::default()
    };
    let permissions = [Permission::NativeView, Permission::Storage];
    let call = |input| ViewResponse {
        command: Some(ViewCommand::InvokeTool {
            request: ToolRequest {
                tool: "remember".into(),
                input,
            },
        }),
        ..Default::default()
    };
    let mut response = call(json!({}));
    response.validate(&click, &permissions).unwrap();
    assert!(
        response
            .validate(&ViewRequest::default(), &permissions)
            .is_err()
    );
    assert!(response.validate(&click, &[]).is_err());
    assert!(call(json!(false)).validate(&click, &permissions).is_err());
    assert!(
        call(json!({"x":"x".repeat(262_144)}))
            .validate(&click, &permissions)
            .is_err()
    );
    response.save = Some("{}".into());
    assert!(response.validate(&click, &permissions).is_err());
    assert!(
        serde_json::from_value::<ViewCommand>(json!({"type":"invokeTool",
        "request":{"provider":"other.plugin","tool":"remember","input":{}}}))
        .is_err()
    );
}
