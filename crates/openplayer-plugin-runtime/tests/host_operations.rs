use openplayer_plugin_runtime::{HostAction, PlaybackContext, PluginRegistry};
use openplayer_plugin_sdk::{HostOperation as Op, PluginManifest, ToolRequest};
use serde_json::json;
use std::{fs, path::Path};

fn study_button() -> PluginManifest {
    PluginManifest::from_json(include_bytes!(
        "../../openplayer-plugin-sdk/examples/study-button/study.opplugin.json"
    ))
    .unwrap()
}

#[test]
fn local_button_declares_its_own_grants_without_an_ai_guide() {
    let m = study_button();
    assert!(!m.ai.as_ref().unwrap().supported);
    assert!(m.ai.as_ref().unwrap().skill.is_none());
    assert_eq!(m.host_operation("study-size"), Some(Op::SubtitleScale));
    m.validate_request(&ToolRequest {
        tool: "study-size".into(),
        input: json!({"scale": 1.25}),
    })
    .unwrap();
}

#[test]
#[ignore = "build the SDK study_button example for wasm32-unknown-unknown first"]
fn compiled_study_button_round_trip() {
    use openplayer_plugin_sdk::{NativePanel, ViewCommand, ViewEvent, ViewRequest};
    let wasm = std::env::var_os("OPENPLAYER_STUDY_WASM")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-unknown-unknown/release/examples/study_button.wasm")
        });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("study.opplugin.json");
    fs::copy(wasm, tmp.path().join("study.wasm")).unwrap();
    let mut m = study_button();
    let save = |manifest: &PluginManifest| {
        fs::write(&path, manifest.to_json().unwrap()).unwrap();
        PluginRegistry::check_file(&path).unwrap();
        PluginRegistry::load_single(&path).unwrap()
    };
    let r = save(&m);
    let event = |event| ViewRequest {
        action: "open".into(),
        event,
        ..Default::default()
    };
    let click = |id: &str| event(ViewEvent::Click { id: id.into() });
    let approval = r.approval_key(&m.id).unwrap();
    for idle in [
        event(ViewEvent::Open),
        click("other"),
        event(ViewEvent::Completed {
            text: json!({"ok":true,"status":"succeeded"}).to_string(),
        }),
        event(ViewEvent::Cancelled),
        event(ViewEvent::Failed),
    ] {
        assert!(r.dispatch_view(&m.id, idle).unwrap().command.is_none());
    }
    for (button, scale) in [("larger", 1.25), ("normal", 1.)] {
        let response = r.dispatch_view(&m.id, click(button)).unwrap();
        let Some(ViewCommand::InvokeTool { request }) = response.command else {
            panic!("An explicit button click should invoke its own tool");
        };
        assert_eq!(request.tool, "study-size");
        assert_eq!(request.input, json!({"scale":scale}));
        assert_eq!(
            r.resolve_tool(&m.id, approval, &request, PlaybackContext::default()),
            Ok(HostAction::OpenPanel {
                panel: NativePanel::SubtitleStyle
            })
        );
    }
    // A normal capability with a similar name cannot dispatch host commands.
    m.provides[0].capability = "example.typography.scale".into();
    let unbound = save(&m);
    assert!(unbound.dispatch_view(&m.id, click("larger")).is_err());
}

#[test]
fn active_snapshot_binds_the_operation_to_package_approval_and_action() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../openplayer-plugin-sdk/examples/host-operations-v3.opplugin.json");
    let registry = PluginRegistry::load_single(&path).unwrap();
    let id = "example.study.notes";
    let approval = registry.approval_key(id).unwrap();
    let request = ToolRequest {
        tool: "remember".into(),
        input: json!({"subtitles":true}),
    };
    assert_eq!(
        registry.host_operation(id, approval, &request.tool),
        Ok(Some(Op::Screenshot))
    );
    assert_eq!(
        registry.host_operation(id, approval, "resize-text"),
        Ok(Some(Op::SubtitleScale))
    );
    assert!(registry.host_operation(id, approval, "screenshot").is_err());
    assert!(
        registry
            .host_operation("other.study.notes", approval, &request.tool)
            .is_err()
    );
    assert!(
        registry
            .host_operation(id, "not-an-approval", &request.tool)
            .is_err()
    );
    assert_eq!(
        registry.resolve_tool(id, approval, &request, PlaybackContext::default()),
        Ok(HostAction::CaptureScreenshot)
    );
    let invalid = ToolRequest {
        tool: "resize-text".into(),
        input: json!({"scale":-1}),
    };
    assert!(
        registry
            .resolve_tool(id, approval, &invalid, PlaybackContext::default())
            .is_err()
    );

    // A local-only package is allowed to resolve the operation, but the
    // original approval cannot transfer across an install or consent change.
    let mut next = registry.plugin(id).unwrap().clone();
    next.ai.as_mut().unwrap().supported = false;
    next.ai.as_mut().unwrap().skill = None;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("study.opplugin.json");
    fs::write(&path, next.to_json().unwrap()).unwrap();
    let new = PluginRegistry::load_single(&path).unwrap();
    let current = new.approval_key(id).unwrap();
    assert_ne!(current, approval);
    assert!(
        new.resolve_tool(id, approval, &request, PlaybackContext::default())
            .is_err()
    );
    assert!(
        new.resolve_tool(id, current, &request, PlaybackContext::default())
            .is_ok()
    );
    assert!(new.skill(id, current).is_none());
}

#[test]
fn a_declared_requirement_cannot_redirect_to_another_package_or_reuse_an_approval() {
    use openplayer_plugin_sdk::{CapabilityRequest, CapabilityRequirement};
    let mut provider = PluginManifest::from_json(include_bytes!(
        "../../openplayer-plugin-sdk/examples/host-operations-v3.opplugin.json"
    ))
    .unwrap();
    let ai = provider.ai.as_mut().unwrap();
    ai.supported = false;
    ai.skill = None;
    let mut caller = provider.clone();
    caller.id = "example.planner".into();
    caller.provides.clear();
    caller.requires = vec![CapabilityRequirement {
        capability: Op::SubtitleScale.capability().into(),
        version: "^1".into(),
    }];
    let tmp = tempfile::tempdir().unwrap();
    for package in [&caller, &provider] {
        let path = tmp.path().join(format!("{}.opplugin.json", package.id));
        fs::write(path, package.to_json().unwrap()).unwrap();
    }
    let r = PluginRegistry::load(tmp.path(), &[]);
    let source = r.approval_key(&caller.id).unwrap();
    let destination = r.approval_key(&provider.id).unwrap();
    let mut request = CapabilityRequest {
        capability: Op::SubtitleScale.capability().into(),
        provider: Some(provider.id.clone()),
        input: json!({"scale":1.3}),
    };
    let resolve = |a, b, request: &CapabilityRequest| {
        r.resolve_capability(&caller.id, a, &provider.id, b, request)
    };
    assert_eq!(
        resolve(source, destination, &request).unwrap().tool,
        "resize-text"
    );
    assert!(resolve(destination, destination, &request).is_err());
    assert!(resolve(source, source, &request).is_err());
    assert!(!r.supports_local_capability(&caller.id, &provider.id, &request.capability));
    request.provider = Some(caller.id.clone());
    assert!(resolve(source, destination, &request).is_err());
    request.provider = None;
    request.input = json!({"scale":-1});
    assert!(resolve(source, destination, &request).is_err());
    request.capability = Op::Screenshot.capability().into();
    request.input = json!({});
    assert!(resolve(source, destination, &request).is_err());
}

#[test]
fn ordinary_guest_capabilities_do_not_bind_to_a_host_implementation() {
    let mut m = PluginManifest::from_json(include_bytes!(
        "../../openplayer-plugin-sdk/examples/smart-capture-v3.opplugin.json"
    ))
    .unwrap();
    m.tools[0].id = "screenshot".into();
    m.provides[0].tool = "screenshot".into();
    m.provides[0].capability = "capture.screenshot".into();
    m.ai.as_mut().unwrap().supported = false;
    m.ai.as_mut().unwrap().skill = None;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("guest.opplugin.json");
    fs::write(&path, m.to_json().unwrap()).unwrap();
    let registry = PluginRegistry::load_single(&path).unwrap();
    let key = registry.approval_key(&m.id).unwrap();
    assert_eq!(registry.host_operation(&m.id, key, "screenshot"), Ok(None));
}
