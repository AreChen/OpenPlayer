#![cfg(feature = "manifest")]

use openplayer_plugin_sdk::{
    CapabilityRequest, CapabilityRequirement, HostAction, NativePage, PageRequest, Permission,
    PluginManifest, ToolRequest, ToolResult,
};
use serde_json::{Value, json};

fn manifest() -> PluginManifest {
    PluginManifest::from_json(include_bytes!("../examples/smart-capture-v3.opplugin.json")).unwrap()
}

fn check(json: &Value) -> Result<PluginManifest, String> {
    PluginManifest::from_json(&serde_json::to_vec(json).unwrap())
}

#[test]
fn legacy_manifests_remain_unexposed_and_round_trip() {
    let original: Value =
        serde_json::from_slice(include_bytes!("../examples/smart-capture.opplugin.json")).unwrap();
    let mut legacy = check(&original).unwrap();
    assert!(legacy.ai.is_none() && legacy.tools.is_empty());
    assert_eq!(serde_json::to_value(&legacy).unwrap(), original);
    legacy.permissions.push(Permission::FrameRead);
    assert!(legacy.validate().is_err());
    legacy.permissions.pop();
    legacy.tools = manifest().tools;
    assert!(legacy.validate().is_err());
}

#[test]
fn api3_requires_an_explicit_ai_choice_and_safe_skill_document() {
    let fixture = manifest();
    assert_eq!(
        fixture,
        PluginManifest::from_json(fixture.to_json().unwrap().as_bytes()).unwrap()
    );
    let mut doc = serde_json::to_value(fixture).unwrap();
    for ai in [
        json!(null),
        json!({}),
        json!({"supported":true}),
        json!({"supported":false,"skill":"SKILL.md"}),
    ] {
        doc["ai"] = ai;
        assert!(check(&doc).is_err());
    }
    doc["ai"] = json!({"supported":false});
    // A local capability is still available when the plugin opts out of AI.
    assert!(check(&doc).is_ok());
    doc["ai"] = json!({"supported":true,"skill":"SKILL.md"});
    assert!(check(&doc).is_ok());
    for path in [
        "",
        "/SKILL.md",
        "../SKILL.md",
        "x/./SKILL.md",
        "NUL.txt/SKILL.md",
        "x//SKILL.md",
        "C:/SKILL.md",
        r"x\SKILL.md",
        "SKILL.md.exe",
        "SKILL.md:stream",
        "https://host/SKILL.md",
    ] {
        doc["ai"]["skill"] = json!(path);
        assert!(check(&doc).is_err(), "{path}");
    }
}

#[test]
fn validates_action_permission_schema_and_example_consistency() {
    let doc = serde_json::to_value(manifest()).unwrap();
    for (path, invalid) in [
        ("/tools/0/action", json!("unknown")),
        ("/tools/0/examples", json!([])),
        ("/tools/0/examples/0/output/saved", json!("yes")),
        ("/tools/0/inputSchema/additionalProperties", json!(true)),
        ("/tools/0/outputSchema/required", json!(["missing"])),
        (
            "/tools/0/inputSchema",
            json!({"$ref":"https://example.com"}),
        ),
        ("/tools/0/permissions", json!([])),
        ("/tools/0/permissions", json!(["capture", "capture"])),
        ("/tools/0/permissions", json!(["capture", "mediaList"])),
        ("/provides/0/tool", json!("missing")),
        ("/provides/0/version", json!("1")),
        ("/minimumHostVersion", json!("2.99.99")),
        ("/minimumHostVersion", json!("3.0.0-alpha.1")),
    ] {
        let mut copy = doc.clone();
        *copy.pointer_mut(path).unwrap() = invalid;
        assert!(check(&copy).is_err(), "{path}");
    }
    let mut duplicate = manifest();
    duplicate.tools.push(duplicate.tools[0].clone());
    assert!(duplicate.validate().is_err());
}

#[test]
fn tool_messages_are_data_only_and_match_declared_schemas() {
    let mut plugin = manifest();
    plugin.tools[0].input_schema = json!({
        "type":"object", "additionalProperties":false, "required":["frames"],
        "properties":{
            "frames":{"type":"array","items":{"type":"integer"},"maxItems":2},
            "format":{"type":"string","enum":["png","jpg"],"maxLength":3}
        }
    });
    plugin.tools[0].examples[0].input = json!({"frames":[0,10]});
    plugin.validate().unwrap();

    let request = ToolRequest {
        tool: "capture".into(),
        input: json!({"frames":[2],"format":"png"}),
    };
    let tool = plugin.validate_request(&request).unwrap();
    for input in [
        json!({}),
        json!({"frames":true}),
        json!({"frames":[1,2,3]}),
        json!({"frames":[2.5]}),
        json!({"frames":[],"format":"exe"}),
        json!({"frames":[],"command":"captureScreenshot"}),
    ] {
        assert!(tool.validate_input(&input).is_err());
    }
    assert!(
        tool.validate_result(&ToolResult::Succeeded {
            output: json!({"saved":true})
        })
        .is_ok()
    );
    assert!(
        tool.validate_result(&ToolResult::Succeeded { output: json!({}) })
            .is_err()
    );
    assert!(
        serde_json::from_value::<ToolRequest>(
            json!({"tool":"capture","input":{},"permissions":["capture"]})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<CapabilityRequest>(
            json!({"capability":"example.frame.save","input":{},"caller":"trusted.plugin"})
        )
        .is_err()
    );
}

#[test]
fn capabilities_match_interface_semver_and_names() {
    let mut plugin = manifest();
    let provider = &mut plugin.provides[0];
    let requirement = CapabilityRequirement {
        capability: provider.capability.clone(),
        version: "^1.2.10".into(),
    };
    for (version, matches) in [
        ("1.2.9", false),
        ("1.2.10", true),
        ("1.10.1", true),
        ("2.0.0", false),
    ] {
        provider.version = version.into();
        assert_eq!(requirement.matches(provider), matches);
    }
    provider.version = "1.2.10".into();
    provider.capability = "other.interface".into();
    assert!(!requirement.matches(provider));
    plugin.requires.push(requirement);
    plugin.validate().unwrap();
    plugin.requires[0].version = "invalid".into();
    assert!(plugin.validate().is_err());
}

#[test]
fn views_services_and_browser_selections_support_a_three_dot_zero_minimum() {
    let fixture = include_bytes!("../../../tools/plugin-cli/examples/inspector/manifest.json");
    let mut plugin = PluginManifest::from_json(fixture).unwrap();
    for action in &mut plugin.actions {
        if let HostAction::OpenView { view } = &mut action.command {
            view.minimum_host_version = "3.0.0".into();
        }
    }
    plugin.permissions.push(Permission::PlaybackSeek);
    plugin.validate().unwrap();
    let mut service = manifest();
    service.runtime = Some(openplayer_plugin_sdk::Runtime::Service);
    service.permissions = vec![Permission::Service];
    service.tools[0].permissions = service.permissions.clone();
    service.actions[0].command = HostAction::OpenService {
        minimum_host_version: "3.0.0".into(),
    };
    service.validate().unwrap();
}

#[test]
fn page_windows_are_bounded_and_use_opaque_image_handles() {
    let request = PageRequest {
        page: "library".into(),
        offset: 1_000_000,
        limit: 32,
    };
    let mut page: NativePage = serde_json::from_value(json!({
        "page":"library","title":"Library","layout":{"type":"grid","columns":4},
        "offset":1000000,"total":1000001,
        "items":[{"id":"series-a","title":"Series A","image":"cover-a","page":"details.series-a"}]
    }))
    .unwrap();
    page.validate(&request).unwrap();
    page.items[0].image = Some("file:///secret".into());
    assert!(page.validate(&request).is_err());
    page.items.clear();
    assert!(page.validate(&request).is_err());
    page.total = 0;
    page.validate(&request).unwrap();
    assert!(
        page.validate(&PageRequest {
            limit: u16::MAX,
            ..request
        })
        .is_err()
    );
}

#[test]
fn media_listing_needs_a_gesture_and_grants_and_only_tools_return_results() {
    use openplayer_plugin_sdk::{ViewCommand, ViewEvent, ViewRequest, ViewResponse};
    let grants = [
        Permission::MediaList,
        Permission::BrowserSelection,
        Permission::Storage,
    ];
    let mut req = ViewRequest::default();
    let mut res = ViewResponse {
        command: Some(ViewCommand::ListMedia {
            folder: "/media".into(),
            offset: 0,
            limit: 1,
        }),
        ..Default::default()
    };
    assert!(res.validate(&req, &grants).is_err());
    req.event = ViewEvent::Click {
        id: "preview".into(),
    };
    assert!(res.validate(&req, &grants[1..]).is_err());
    res.validate(&req, &grants).unwrap();
    req.event = ViewEvent::Completed {
        text: String::new(),
    };
    res.command = None;
    res.save = Some("x".repeat(512 * 1024));
    res.validate(&req, &grants).unwrap();
    assert!(res.validate(&req, &grants[1..]).is_err());
    res.result = Some(ToolResult::Succeeded { output: json!({}) });
    assert!(res.validate(&req, &grants).is_err());
    req.event = ViewEvent::Tool {
        request: ToolRequest {
            tool: "save".into(),
            input: json!({}),
        },
    };
    res.validate(&req, &grants).unwrap();
}

#[test]
fn workspace_and_density_are_explicit_sdk_contracts() {
    let fixture = include_bytes!("../../../tools/plugin-cli/examples/inspector/manifest.json");
    let mut plugin = PluginManifest::from_json(fixture).unwrap();
    let action = plugin
        .actions
        .iter()
        .position(|a| matches!(a.command, HostAction::OpenView { .. }))
        .unwrap();
    for (version, ok) in [("3.0.0", false), ("3.1.0", true)] {
        let HostAction::OpenView { view } = &mut plugin.actions[action].command else {
            unreachable!()
        };
        view.placement = openplayer_plugin_sdk::Placement::Workspace;
        view.minimum_host_version = version.into();
        assert_eq!(plugin.validate().is_ok(), ok);
    }
    for (density, ok) in [
        ("compact", true),
        ("comfortable", true),
        ("standard", true),
        ("invalid", false),
    ] {
        let layout = json!({"type":"posters", "density":density});
        assert_eq!(
            serde_json::from_value::<openplayer_plugin_sdk::PageLayout>(layout).is_ok(),
            ok
        );
    }
}
