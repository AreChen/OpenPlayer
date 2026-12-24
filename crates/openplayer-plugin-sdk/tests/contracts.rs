#![cfg(feature = "manifest")]

use openplayer_plugin_sdk::{
    API_VERSION, Action, CaptureSettings, CaptureSource, FrameGenerationFactor, HostAction,
    ImageFormat, LocalizedText, NativePanel, PanelSlot, Permission, PlaybackControl,
    PlaybackControlIcon, PluginManifest, PluginRepository, RecordingAcceleration, RecordingCodec,
    RecordingEncoding, RecordingFormat, Runtime, SubtitleStyleSetting,
};
use serde_json::{Value, json};

#[path = "../examples/smart_capture.rs"]
mod smart_capture;

fn subtitles() -> PluginManifest {
    PluginManifest {
        api_version: API_VERSION,
        id: "example.subtitles".into(),
        version: "1.0.0".into(),
        name: LocalizedText::new("Subtitle size", "字幕大小"),
        author: None,
        description: None,
        repository: None,
        runtime: None,
        video_settings: Vec::new(),
        frame_generation_factors: Vec::new(),
        settings: Vec::new(),
        icon_path: None,
        permissions: vec![Permission::SubtitleStyle],
        actions: vec![Action {
            id: "reset".into(),
            label: LocalizedText::new("Reset", "重置"),
            command: HostAction::SetSubtitleScale { scale: 1.0 },
        }],
        playback_control: None,
        panel_contributions: Vec::new(),
        ..Default::default()
    }
}

#[test]
fn round_trip_preserves_identity_labels_and_commands() {
    let original = subtitles();
    let json = original.to_json().unwrap();
    assert!(json.contains("\"subtitleStyle\""));
    assert!(json.contains("\"setSubtitleScale\""));
    let parsed = PluginManifest::from_json(json.as_bytes()).unwrap();
    assert_eq!(parsed, original);
    assert_eq!(parsed.name.get(true), "字幕大小");
    assert_eq!(
        serde_json::to_value(parsed.name).unwrap(),
        json!({"en":"Subtitle size","zhCn":"字幕大小"})
    );
}

#[test]
fn optional_platforms_narrow_portable_packages_on_both_apis() {
    for mut manifest in [
        subtitles(),
        PluginManifest::from_json(include_bytes!("../examples/smart-capture-v3.opplugin.json"))
            .unwrap(),
    ] {
        assert!(manifest.platforms.is_empty());
        assert!(!manifest.to_json().unwrap().contains("\"platforms\""));
        assert!(manifest.supports_platform("linux-arm64"));
        manifest.runtime = Some(Runtime::Wasm);
        manifest.platforms = vec!["macos-arm64".into(), "windows-arm64".into()];
        let parsed = PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap();
        assert_eq!(parsed, manifest);
        assert!(parsed.supports_platform("macos-arm64"));
        assert!(parsed.supports_platform("windows-arm64"));
        assert!(!parsed.supports_platform("macos-x64"));
        assert!(!parsed.supports_platform("linux-arm64"));
    }
}

#[test]
fn platforms_require_exact_distinct_targets() {
    let mut manifest = serde_json::to_value(subtitles()).unwrap();
    let targets = json!([
        "windows-x64",
        "windows-arm64",
        "macos-x64",
        "macos-arm64",
        "linux-x64",
        "linux-arm64"
    ]);
    manifest["platforms"] = targets;
    assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_ok());
    manifest["platforms"]
        .as_array_mut()
        .unwrap()
        .push(json!("windows-x64"));
    assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_err());
    for invalid in [
        json!(null),
        json!("linux-x64"),
        json!(["Windows-x64"]),
        json!(["linux-x86"]),
        json!(["macos-arm64", "windows-x64", "macos-arm64"]),
    ] {
        manifest["platforms"] = invalid;
        assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_err());
    }
}

#[test]
fn only_explicit_service_targets_can_expand_beyond_windows() {
    for runtime in [Runtime::Native, Runtime::Service] {
        let mut manifest = PluginManifest {
            runtime: Some(runtime),
            ..Default::default()
        };
        assert!(manifest.supports_platform("windows-x64"));
        assert!(!manifest.supports_platform("windows-arm64"));
        manifest.platforms = vec!["linux-x64".into()];
        assert_eq!(
            manifest.supports_platform("linux-x64"),
            runtime == Runtime::Service
        );
        assert!(!manifest.supports_platform("windows-x64"));
    }
}

#[test]
fn manifest_translations_support_sparse_and_legacy_packages() {
    let mut manifest = subtitles();
    manifest.name = serde_json::from_value(json!({"ko":"자막"})).unwrap();
    let parsed = PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap();
    assert_eq!(parsed.name.get(false), "자막");
    assert_eq!(parsed.name.get(true), "자막");
    assert_eq!(parsed.actions[0].label.for_locale("zh-Hant"), "重置");
    assert_eq!(parsed.actions[0].label.for_locale("ja-JP"), "Reset");

    let mut v3 =
        PluginManifest::from_json(include_bytes!("../examples/smart-capture-v3.opplugin.json"))
            .unwrap();
    v3.tools[0].description = serde_json::from_value(json!({"fr":"Enregistrer"})).unwrap();
    let parsed = PluginManifest::from_json(v3.to_json().unwrap().as_bytes()).unwrap();
    assert_eq!(
        parsed.tools[0].description.for_locale("de-DE"),
        "Enregistrer"
    );
}

#[test]
fn all_locales_have_stable_lookup_and_search_order() {
    let json = json!({
        "de":"de", "ptBr":"pt", "zhHant":"繁", "en":"en", "ja":"ja",
        "ko":"ko", "es":"es", "fr":"fr","zhCn":"简"
    });
    let mut text: LocalizedText = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&text).unwrap(), json);
    let locales = [
        "en-US", "zh-CN", "zh-Hant", "ja-JP", "ko-KR", "es-ES", "pt-BR", "fr-FR", "de-DE",
    ];
    let expected = ["en", "简", "繁", "ja", "ko", "es", "pt", "fr", "de"];
    assert_eq!(locales.map(|locale| text.for_locale(locale)), expected);
    assert!(text.translations().eq(expected));
    text.zh_cn.clear();
    assert_eq!(text.for_locale("zh-CN"), "繁");
    assert_eq!(text.for_locale("unknown"), "en");
    text.en.clear();
    text.zh_hant.clear();
    assert_eq!(text.for_locale("zh-CN"), "ja");
}

#[test]
fn every_supplied_translation_must_be_valid() {
    let mut manifest = serde_json::to_value(subtitles()).unwrap();
    for invalid in [
        json!({}),
        json!({"unsupported":"x"}),
        json!({"en":"ok","ja":null}),
        json!({"en":"ok","zhCn":""}),
        json!({"ko":" "}),
        json!({"en":"ok","ptBr":"a\nb"}),
        json!({"en":"ok","de":"x".repeat(257)}),
    ] {
        manifest["name"] = invalid;
        assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_err());
    }
    manifest["name"] = json!({"fr":"Sous-titres"});
    manifest["description"] = json!({"en":"ok","ja":"字".repeat(256)});
    assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_ok());
    manifest["description"]["ja"] = json!("字".repeat(257));
    assert!(PluginManifest::from_json(manifest.to_string().as_bytes()).is_err());
}

#[test]
fn optional_plugin_metadata_round_trips_without_changing_old_packages() {
    let mut manifest = subtitles();
    let old = manifest.to_json().unwrap();
    for key in ["author", "description", "repository"] {
        assert!(
            serde_json::from_str::<Value>(&old)
                .unwrap()
                .get(key)
                .is_none()
        );
    }
    manifest.author = Some("Example Team".into());
    manifest.description = Some(LocalizedText::new("Readable subtitles", "调整字幕样式"));
    manifest.repository = Some(PluginRepository {
        owner: "Example-Team".into(),
        name: "player.plugins".into(),
        manifest: "subtitles.opplugin.json".into(),
    });
    let parsed = PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap();
    assert_eq!(manifest, parsed);
    assert_eq!(
        parsed.repository.unwrap().url(),
        "https://github.com/Example-Team/player.plugins"
    );
}

#[test]
fn repository_metadata_only_accepts_github_names_and_a_flat_release_asset() {
    let mut manifest = subtitles();
    let valid = PluginRepository {
        owner: "Example-Team".into(),
        name: "player.plugins".into(),
        manifest: "subtitles.opplugin.json".into(),
    };
    for repository in [
        PluginRepository {
            owner: "host.invalid/owner".into(),
            ..valid.clone()
        },
        PluginRepository {
            name: "..".into(),
            ..valid.clone()
        },
        PluginRepository {
            name: "player%2fplugins".into(),
            ..valid.clone()
        },
        PluginRepository {
            manifest: "../subtitles.opplugin.json".into(),
            ..valid.clone()
        },
        PluginRepository {
            manifest: "subtitles.wasm".into(),
            ..valid.clone()
        },
    ] {
        manifest.repository = Some(repository);
        assert!(manifest.validate().is_err());
    }
    manifest.repository = Some(valid);
    manifest.author = Some("Alice\nBob".into());
    assert!(manifest.validate().is_err());
}

#[test]
fn packages_must_use_a_supported_api_and_declared_capabilities() {
    let mut manifest = subtitles();
    manifest.api_version = 1;
    assert!(manifest.validate().is_err());
    manifest.api_version = API_VERSION;
    manifest.permissions.clear();
    assert!(manifest.validate().is_err());
    let json = subtitles()
        .to_json()
        .unwrap()
        .replace("setSubtitleScale", "unknown");
    assert!(PluginManifest::from_json(json.as_bytes()).is_err());
}

#[test]
fn ids_and_subtitle_values_are_validated_before_execution() {
    let mut manifest = subtitles();
    manifest.actions.push(manifest.actions[0].clone());
    assert!(manifest.validate().is_err());
    manifest.actions.pop();
    for scale in [0.1, f64::NAN, 4.01] {
        manifest.actions[0].command = HostAction::SetSubtitleScale { scale };
        assert!(manifest.validate().is_err());
    }
}

#[test]
fn playback_control_defaults_and_action_order_round_trip() {
    let mut manifest = subtitles();
    manifest.actions.push(Action {
        id: "larger".into(),
        label: LocalizedText::new("Larger", "放大"),
        command: HostAction::SetSubtitleScale { scale: 1.25 },
    });
    let mut json = serde_json::to_value(&manifest).unwrap();
    assert!(json.get("playbackControl").is_none());
    json["playbackControl"] = json!({ "actions": ["larger", "reset"] });
    let mut parsed = PluginManifest::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert_eq!(
        parsed.playback_control,
        Some(PlaybackControl {
            icon: PlaybackControlIcon::Plugin,
            actions: vec!["larger".into(), "reset".into()],
            default_visible: false,
        })
    );
    let json: Value = serde_json::from_str(&parsed.to_json().unwrap()).unwrap();
    assert_eq!(
        json["playbackControl"],
        json!({ "icon": "plugin", "actions": ["larger", "reset"] })
    );
    let control = parsed.playback_control.as_mut().unwrap();
    control.icon = PlaybackControlIcon::Subtitles;
    control.default_visible = true;
    let encoded = parsed.to_json().unwrap();
    let json: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(
        json["playbackControl"],
        json!({ "icon": "subtitles", "actions": ["larger", "reset"], "defaultVisible": true })
    );
    assert_eq!(
        PluginManifest::from_json(encoded.as_bytes()).unwrap(),
        parsed
    );
}

#[test]
fn playback_control_requires_unique_declared_action_ids() {
    let mut json = serde_json::to_value(subtitles()).unwrap();
    for (actions, error) in [
        (json!([]), "expected at least one playback control action"),
        (json!([""]), "unknown playback control action"),
        (json!(["other"]), "unknown playback control action"),
        (
            json!(["reset", "reset"]),
            "duplicate playback control action",
        ),
    ] {
        json["playbackControl"] = json!({ "icon": "subtitles", "actions": actions });
        assert!(
            PluginManifest::from_json(&serde_json::to_vec(&json).unwrap())
                .unwrap_err()
                .contains(error)
        );
    }
}

#[test]
fn a_third_party_panel_can_place_its_approved_commands_in_tracks() {
    let mut json = serde_json::to_value(subtitles()).unwrap();
    json["actions"][0]["command"] = json!({ "type": "openPanel", "panel": "subtitleStyle" });
    let contribution = json!({ "slot": "tracks", "icon": "typography", "actions": ["reset"] });
    json["panelContributions"] = json!([contribution]);
    let read = |value: &Value| PluginManifest::from_json(&serde_json::to_vec(value).unwrap());
    let manifest = read(&json).unwrap();
    let placement = &manifest.panel_contributions[0];
    assert_eq!(placement.slot, PanelSlot::Tracks);
    assert_eq!(placement.icon, PlaybackControlIcon::Typography);
    let command = &manifest
        .actions_for(&placement.actions)
        .next()
        .unwrap()
        .command;
    assert_eq!(command.panel(), Some(NativePanel::SubtitleStyle));
    assert_eq!(command.permission(), Permission::SubtitleStyle);
    assert_eq!(
        PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap(),
        manifest
    );
    for placements in [
        json!([{ "slot": "tracks", "actions": ["undeclared"] }]),
        json!([{ "slot": "tracks", "actions": ["reset", "reset"] }]),
        json!([{ "slot": "tracks", "actions": [] }]),
        json!([contribution, contribution]),
        json!([{ "slot": "unknown", "actions": ["reset"] }]),
    ] {
        let mut value = json.clone();
        value["panelContributions"] = placements;
        assert!(read(&value).is_err());
    }
    for (name, permission) in [
        ("capture", "capture"),
        ("frameGeneration", "frameGeneration"),
        ("neuralRendering", "neuralRendering"),
    ] {
        let mut value = json.clone();
        value["actions"][0]["command"]["panel"] = json!(name);
        assert!(read(&value).unwrap_err().contains("required permission"));
        value["permissions"] = json!([permission]);
        assert!(read(&value).is_ok());
    }
}

#[test]
fn native_media_operations_only_accept_declared_formats_and_style_values() {
    let mut manifest = subtitles();
    for command in [
        HostAction::CaptureFrame {
            format: ImageFormat::Webp,
            output: CaptureSettings::default(),
        },
        HostAction::RecordVideo {
            format: RecordingFormat::Mkv,
            encoding: RecordingEncoding::default(),
            output: CaptureSettings {
                source: CaptureSource::Enhanced,
                subtitles: false,
                max_fps: Some(60),
            },
        },
        HostAction::CaptureScreenshotAs {
            format: ImageFormat::Jpeg,
        },
        HostAction::StartRecording {
            format: RecordingFormat::Mp4,
        },
        HostAction::StartRecordingEncoded {
            format: RecordingFormat::Mp4,
            encoding: RecordingEncoding {
                codec: RecordingCodec::H264,
                acceleration: RecordingAcceleration::Hardware,
            },
        },
        HostAction::StopRecording {},
        HostAction::OpenPanel {
            panel: NativePanel::Capture,
        },
    ] {
        manifest.actions[0].command = command;
        manifest.permissions = vec![Permission::SubtitleStyle];
        assert!(manifest.validate().is_err());
        manifest.permissions = vec![Permission::Capture];
        let encoded = manifest.to_json().unwrap();
        assert_eq!(
            PluginManifest::from_json(encoded.as_bytes()).unwrap(),
            manifest
        );
    }
    for command in [
        json!({"type":"recordVideo","format":"mkv","encoding":{},"output":{"maxFps":241}}),
        json!({"type":"recordVideo","format":"mp4","encoding":{},"output":{"maxFps":0}}),
        json!({"type":"captureFrame","format":"png","output":{"maxFps":60}}),
        json!({"type":"captureFrame","format":"png","output":{"source":"screen"}}),
        json!({ "type": "captureScreenshotAs", "format": "gif" }),
        json!({ "type": "startRecording", "format": "avi" }),
        json!({ "type": "stopRecording", "path": "test.mkv" }),
    ] {
        let mut value = serde_json::to_value(&manifest).unwrap();
        value["actions"][0]["command"] = command;
        assert!(PluginManifest::from_json(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    manifest.permissions = vec![Permission::SubtitleStyle];
    manifest.actions[0].command = HostAction::SetSubtitleStyle {
        setting: SubtitleStyleSetting::TextColor {
            value: "#b2beef".into(),
        },
    };
    assert!(manifest.validate().is_ok());
    for setting in [
        SubtitleStyleSetting::TextColor {
            value: "white".into(),
        },
        SubtitleStyleSetting::Font { value: "\n".into() },
        SubtitleStyleSetting::LetterSpacing { value: -10.01 },
        SubtitleStyleSetting::BackgroundColor {
            value: "#123".into(),
        },
        SubtitleStyleSetting::BackgroundOpacity { value: 101. },
        SubtitleStyleSetting::BackgroundPadding { value: -1. },
        SubtitleStyleSetting::BackgroundRadius {
            value: f64::INFINITY,
        },
        SubtitleStyleSetting::LineSpacing { value: -80.1 },
        SubtitleStyleSetting::Position { value: f64::NAN },
    ] {
        manifest.actions[0].command = HostAction::SetSubtitleStyle { setting };
        assert!(manifest.validate().is_err());
    }
}

#[test]
fn frame_generation_opens_host_settings_with_its_own_permission() {
    let mut manifest = subtitles();
    manifest.actions[0].command = HostAction::OpenFrameGeneration {};
    assert!(
        manifest
            .validate()
            .unwrap_err()
            .contains("required permission")
    );

    manifest.permissions = vec![Permission::FrameGeneration];
    let json = manifest.to_json().unwrap();
    let mut value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["permissions"], json!(["frameGeneration"]));
    assert_eq!(
        value["actions"][0]["command"],
        json!({ "type": "openFrameGeneration" })
    );
    assert_eq!(
        PluginManifest::from_json(json.as_bytes()).unwrap(),
        manifest
    );

    for (key, payload) in [("factor", json!(2)), ("runtimePath", json!("library.dll"))] {
        value["actions"][0]["command"][key] = payload;
        assert!(PluginManifest::from_json(&serde_json::to_vec(&value).unwrap()).is_err());
        value["actions"][0]["command"]
            .as_object_mut()
            .unwrap()
            .remove(key);
    }
}

#[test]
fn neural_rendering_opens_host_settings_with_its_own_permission() {
    let mut manifest = subtitles();
    manifest.actions[0].command = HostAction::OpenNeuralRendering {};
    manifest.permissions = vec![Permission::FrameGeneration];
    assert!(
        manifest
            .validate()
            .unwrap_err()
            .contains("required permission")
    );

    manifest.permissions = vec![Permission::NeuralRendering];
    let json = manifest.to_json().unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["permissions"], json!(["neuralRendering"]));
    assert_eq!(
        value["actions"][0]["command"],
        json!({ "type": "openNeuralRendering" })
    );
    assert_eq!(
        PluginManifest::from_json(json.as_bytes()).unwrap(),
        manifest
    );

    for (key, payload) in [
        ("enabled", json!(true)),
        ("strength", json!(0.5)),
        ("runtimePath", json!("library.dll")),
    ] {
        let mut invalid = value.clone();
        invalid["actions"][0]["command"][key] = payload;
        assert!(PluginManifest::from_json(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }
}

#[test]
fn frame_generation_factors_use_a_checked_numeric_range() {
    for multiplier in 2..=6 {
        let factor = FrameGenerationFactor::from_multiplier(multiplier).unwrap();
        assert_eq!(factor.multiplier(), multiplier);
        assert_eq!(
            FrameGenerationFactor::max_supported(multiplier - 1),
            Some(factor)
        );
        let value = serde_json::to_value(factor).unwrap();
        assert_eq!(value, json!(multiplier));
        assert_eq!(
            serde_json::from_value::<FrameGenerationFactor>(value).unwrap(),
            factor
        );
    }
    for multiplier in [0, 1, 7, u32::MAX] {
        assert_eq!(FrameGenerationFactor::from_multiplier(multiplier), None);
        assert!(serde_json::from_value::<FrameGenerationFactor>(json!(multiplier)).is_err());
    }
    assert_eq!(FrameGenerationFactor::max_supported(0), None);
    assert_eq!(
        FrameGenerationFactor::max_supported(u32::MAX),
        Some(FrameGenerationFactor::X6)
    );
}

#[test]
fn existing_wasm_package_and_entry_point_keep_the_same_contract() {
    let manifest =
        PluginManifest::from_json(include_bytes!("../examples/smart-capture.opplugin.json"))
            .unwrap();
    assert_eq!(manifest.runtime, Some(Runtime::Wasm));
    assert!(manifest.playback_control.is_none());
    assert_eq!(
        manifest.permissions,
        [Permission::Capture, Permission::OpenStream]
    );
    assert_eq!(manifest.actions[0].command, HostAction::CaptureScreenshot);
    assert_eq!(manifest.actions[1].command, HostAction::OpenStreamDialog);

    assert_eq!(smart_capture::openplayer_invoke_v2(0, 1, 0, 0, 1.0), 0);
    assert_eq!(smart_capture::openplayer_invoke_v2(0, 0, 0, 0, 1.0), 1);
    assert_eq!(smart_capture::openplayer_invoke_v2(2, 1, 0, 0, 1.0), -1);
}

#[test]
fn view_commands_require_valid_gestures_permissions_and_bounds() {
    use openplayer_plugin_sdk::{
        PlaybackContext, ViewCommand, ViewEvent, ViewRequest, ViewResponse,
    };
    let mut req = ViewRequest {
        playback: Some(PlaybackContext {
            loaded: true,
            duration_ms: 3000,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut res = ViewResponse {
        command: Some(ViewCommand::Export {
            start_ms: 50,
            end_ms: 3000,
            format: RecordingFormat::Mkv,
        }),
        ..Default::default()
    };
    let allowed = [Permission::Export, Permission::PlaybackRead];
    assert!(res.validate(&req, &allowed).is_err());
    req.event = ViewEvent::Click {
        id: "export".into(),
    };
    assert!(res.validate(&req, &allowed).is_ok());
    assert!(res.validate(&req, &allowed[..1]).is_err());
    req.playback.as_mut().unwrap().duration_ms = 2999;
    assert!(res.validate(&req, &allowed).is_err());
    res.command = Some(ViewCommand::FetchText {
        field: "url".into(),
    });
    assert!(res.validate(&req, &[Permission::Network]).is_err());
    req.fields
        .insert("url".into(), "https://example.com".into());
    assert!(res.validate(&req, &[Permission::Network]).is_ok());
    res.save = Some("value".into());
    assert!(res.validate(&req, &[Permission::Network]).is_err());
    res.button("same", "First", true);
    res.button("same", "Second", false);
    assert!(
        res.validate(&req, &[Permission::Network, Permission::Storage])
            .is_err()
    );
}

#[test]
fn subscriptions_require_a_wasm_runtime_and_playback_read() {
    use openplayer_plugin_sdk::{Placement, PlaybackEvent, View};
    let mut manifest = subtitles();
    manifest.actions[0].command = HostAction::OpenView {
        view: View {
            minimum_host_version: "2.1.0".into(),
            placement: Placement::Sidebar,
            localized: false,
            events: vec![PlaybackEvent::Loaded],
        },
    };
    manifest.permissions = vec![Permission::NativeView];
    assert!(manifest.validate().is_err());
    manifest.runtime = Some(Runtime::Wasm);
    assert!(manifest.validate().is_err());
    manifest.permissions.push(Permission::PlaybackRead);
    manifest.validate().unwrap();
}

#[test]
fn launch_surfaces_and_selection_require_declared_capabilities() {
    let fixture = include_bytes!("../../../tools/plugin-cli/examples/inspector/manifest.json");
    let mut manifest = PluginManifest::from_json(fixture).unwrap();
    assert_eq!(manifest.panel_contributions.len(), 5);
    assert_eq!(
        PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap(),
        manifest
    );
    manifest
        .permissions
        .retain(|p| *p != Permission::BrowserSelection);
    assert!(manifest.validate().is_err());
    manifest.permissions.push(Permission::BrowserSelection);
    let HostAction::OpenView { view } = &mut manifest.actions[0].command else {
        panic!()
    };
    view.minimum_host_version = "2.1.0".into();
    assert!(manifest.validate().is_err());
    let mut action = subtitles();
    action.panel_contributions = manifest.panel_contributions;
    for c in &mut action.panel_contributions {
        c.actions = vec!["reset".into()]
    }
    action.permissions.push(Permission::BrowserSelection);
    assert!(action.validate().is_err());
}

#[test]
fn icon_geometry_is_bounded_and_cannot_include_markup() {
    use openplayer_plugin_sdk::valid_icon_path;
    assert!(valid_icon_path("M 1 2 Q 2 3 4.5 6 H 20 V 6 Z"));
    for invalid in [
        "",
        "M 1 2",
        "M -1 2 L 2 3",
        "M 1 2 L 200 10",
        "M 3 4 L 2",
        "M 1 2 L 3 4\"/><image",
        "M 1 2 L NaN 2",
    ] {
        assert!(!valid_icon_path(invalid));
    }
}

#[test]
fn settings_are_typed_and_scoped_by_permission() {
    let mut manifest = subtitles();
    let make = |id: &str, default: &str, widget: Value| {
        json!({
            "id":id,"default":default,"widget":widget,"label":{"en":"Setting","zhCn":"选项"},"binding":"subtitleStyle"
        })
    };
    let mut field = make(
        "letterSpacing",
        "0",
        json!({"kind":"decimal","min":-10,"max":10,"step":0.1}),
    );
    manifest.settings = serde_json::from_value(json!([field])).unwrap();
    manifest.validate().unwrap();
    assert_eq!(
        manifest.settings[0].style_change("-0.3"),
        Some(SubtitleStyleSetting::LetterSpacing { value: -0.3 })
    );
    assert!(manifest.settings[0].style_change("NaN").is_none());
    field["widget"]["max"] = json!(11);
    manifest.settings = serde_json::from_value(json!([field])).unwrap();
    assert!(manifest.validate().is_err());

    let toggle = make("background", "true", json!({"kind":"toggle"}));
    let mut color = make(
        "backgroundColor",
        "#0099ff",
        json!({"kind":"color","presets":["#ABCDEF"]}),
    );
    color["when"] = json!("background");
    for invalid in [json!([color, toggle]), json!([toggle, toggle])] {
        manifest.settings = serde_json::from_value(invalid).unwrap();
        assert!(manifest.validate().is_err());
    }
    manifest.settings = serde_json::from_value(json!([toggle, color])).unwrap();
    manifest.validate().unwrap();
    manifest.settings[0].binding = openplayer_plugin_sdk::Binding::Preference;
    assert!(manifest.validate().is_err());
}

#[test]
fn unrelated_service_can_declare_user_preferences() {
    let mut manifest = subtitles();
    manifest.permissions = vec![Permission::Service, Permission::Storage];
    manifest.runtime = Some(Runtime::Service);
    manifest.actions[0].command = HostAction::OpenService {
        minimum_host_version: "2.3.0".into(),
    };
    manifest.settings=serde_json::from_value(json!([
        {"id":"family","label":{"en":"Font","zhCn":"字体"},"default":"Segoe UI","widget":{"kind":"font"}},
        {"id":"gain","label":{"en":"Gain","zhCn":"增益"},"default":"0","widget":{"kind":"decimal","min":-2,"max":2,"step":0.1}}
    ])).unwrap();
    manifest.validate().unwrap();
    assert!(manifest.settings[0].style_change("Helvetica").is_none());
    assert!(manifest.settings[1].accepts("1.4"));
    manifest.permissions.pop();
    assert!(manifest.validate().is_err());
}

#[test]
fn panel_opacity_is_optional_and_bounded() {
    let mut manifest = subtitles();
    assert!(!manifest.to_json().unwrap().contains("panelOpacity"));
    for alpha in [0., 0.62, 1.] {
        manifest.panel_opacity = Some(alpha);
        let json = manifest.to_json().unwrap();
        assert!(json.contains("panelOpacity"));
        assert_eq!(
            PluginManifest::from_json(json.as_bytes()).unwrap(),
            manifest
        );
    }
    for invalid in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
        manifest.panel_opacity = Some(invalid);
        assert!(manifest.validate().unwrap_err().contains("panelOpacity"));
    }
}

#[test]
fn interpolation_capabilities_are_native_ordered_and_scoped() {
    use FrameGenerationFactor::*;
    let mut m = subtitles();
    m.permissions = vec![Permission::FrameGeneration];
    m.actions[0].command = HostAction::OpenPanel {
        panel: NativePanel::FrameGeneration,
    };
    m.runtime = Some(Runtime::Native);
    assert_eq!(m.interpolation_factors(), &[X2, X4, X6]);
    assert!(!m.to_json().unwrap().contains("frameGenerationFactors"));
    m.frame_generation_factors = vec![X2, X3, X4];
    let decoded = PluginManifest::from_json(m.to_json().unwrap().as_bytes()).unwrap();
    assert_eq!(decoded.interpolation_factors(), &[X2, X3, X4]);
    for invalid in [vec![X3, X2], vec![X3, X3]] {
        m.frame_generation_factors = invalid;
        assert!(m.validate().is_err());
    }
    m.frame_generation_factors = vec![X3];
    m.runtime = None;
    assert!(m.validate().is_err());
    m.runtime = Some(Runtime::Native);
    m.permissions = vec![Permission::NeuralRendering];
    m.actions[0].command = HostAction::OpenPanel {
        panel: NativePanel::NeuralRendering,
    };
    assert!(m.validate().is_err());
}
