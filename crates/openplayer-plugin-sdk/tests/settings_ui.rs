#![cfg(feature = "manifest")]

use openplayer_plugin_sdk::{
    PlaybackControlIcon, PluginManifest, SettingsDensity, SettingsSection, SettingsVariant,
};
use serde_json::{Value, json};

fn parse(doc: &Value) -> Result<PluginManifest, String> {
    PluginManifest::from_json(&serde_json::to_vec(doc).unwrap())
}

fn view() -> Value {
    json!({
        "apiVersion":3, "minimumHostVersion":"3.9.0", "ai":{"supported":false},
        "id":"example.profile", "name":{"en":"Profiles"}, "version":"1.0.0",
        "runtime":"wasm", "permissions":["nativeView","storage"],
        "actions":[{"id":"show", "label":{"en":"Show"},
            "command":{"type":"openView", "view":{"minimumHostVersion":"3.6.0"}}}],
        "settings":[
            {"id":"enabled", "label":{"en":"Enabled"}, "default":"true", "widget":{"kind":"toggle"}},
            {"id":"profile", "label":{"en":"Profile"}, "default":"film", "when":"enabled",
                "widget":{"kind":"choices","items":[
                    {"value":"film","label":{"en":"Cinema","zhCn":"影院"}},
                    {"value":"live","label":{"en":"Live"}}
                ]}}
        ],
        "settingsUi":{"section":"playback","fields":[
            {"id":"enabled", "radius":0},
            {"id":"profile","help":{"en":"Choose a preset.","zhCn":"选择预设。"},
                "variant":"accent", "density":"compact", "radius":20,
                "choices":[{"value":"film","description":{"zhCn":"电影预设"},"icon":"frames"}]}
        ]}
    })
}

#[test]
fn presentation_uses_declared_values_and_inherits_host_defaults() {
    let doc = view();
    let manifest = parse(&doc).unwrap();
    let ui = manifest.settings_ui.as_ref().unwrap();
    assert_eq!(ui.section, Some(SettingsSection::Playback));
    assert!(ui.field("dynamic").is_none());
    let field = ui.field("enabled").unwrap();
    assert_eq!(field.density, SettingsDensity::Standard);
    assert_eq!(field.variant, SettingsVariant::Standard);
    assert_eq!(field.radius, Some(0));
    let profile = ui.field("profile").unwrap();
    assert_eq!(profile.density, SettingsDensity::Compact);
    assert_eq!(profile.variant, SettingsVariant::Accent);
    assert_eq!(profile.radius, Some(20));
    assert_eq!(
        profile.help.as_ref().unwrap().for_locale("zh-CN"),
        "选择预设。"
    );
    let film = profile.choice("film").unwrap();
    assert_eq!(film.icon, Some(PlaybackControlIcon::Frames));
    assert_eq!(
        film.description.as_ref().unwrap().for_locale("fr-FR"),
        "电影预设"
    );
    assert!(profile.choice("Cinema").is_none());
    assert!(profile.choice("live").is_none());
    assert_eq!(serde_json::to_value(ui).unwrap(), doc["settingsUi"]);
    assert_eq!(
        PluginManifest::from_json(manifest.to_json().unwrap().as_bytes()).unwrap(),
        manifest
    );
}

#[test]
fn metadata_is_optional_and_requires_api_three_and_a_compatible_host() {
    let mut doc = view();
    let metadata = doc.as_object_mut().unwrap().remove("settingsUi").unwrap();
    doc["minimumHostVersion"] = json!("3.8.1");
    for api in [3, 2] {
        doc["apiVersion"] = json!(api);
        if api == 2 {
            let obj = doc.as_object_mut().unwrap();
            obj.remove("minimumHostVersion");
            obj.remove("ai");
        }
        let legacy = parse(&doc).unwrap();
        assert!(legacy.settings_ui.is_none());
        assert!(!legacy.to_json().unwrap().contains("settingsUi"));
        let mut upgraded = doc.clone();
        upgraded["settingsUi"] = metadata.clone();
        assert!(parse(&upgraded).is_err());
    }
    let mut theme = json!({
        "apiVersion":3, "minimumHostVersion":"3.9.0", "ai":{"supported":false},
        "id":"example.theme", "version":"1.0.0", "name":{"en":"Theme"},
        "runtime":"theme", "permissions":[], "actions":[]
    });
    parse(&theme).unwrap();
    theme["settingsUi"] = json!({"section":"appearance"});
    assert!(parse(&theme).is_err());
}

#[test]
fn metadata_cannot_invent_fields_choices_styles_or_permissions() {
    let mut doc = view();
    for section in ["playback", "appearance", "picture", "subtitles"] {
        doc["settingsUi"] = json!({"section":section});
        parse(&doc).unwrap();
    }
    for invalid in [
        json!({}),
        json!({"section":"network"}),
        json!({"section":"appearance","css":"none"}),
        json!({"fields":[{"id":"unknown"}]}),
        json!({"fields":[{"id":"enabled"},{"id":"enabled"}]}),
        json!({"fields":[{"id":"enabled","radius":21}]}),
        json!({"fields":[{"id":"enabled","radius":-1}]}),
        json!({"fields":[{"id":"enabled","density":"tiny"}]}),
        json!({"fields":[{"id":"enabled","color":"#fff"}]}),
        json!({"fields":[{"id":"enabled","variant":"red"}]}),
        json!({"fields":[{"id":"enabled","help":{"en":"x".repeat(257)}}]}),
        json!({"fields":[{"id":"enabled","help":{"en":"Valid","de":"\n"}}]}),
        json!({"fields":[{"id":"enabled","choices":[{"value":"true","icon":"camera"}]}]}),
    ] {
        doc["settingsUi"] = invalid;
        assert!(parse(&doc).is_err(), "{}", doc["settingsUi"]);
    }
    for choices in [
        json!([{"value":"Cinema","icon":"camera"}]),
        json!([{"value":"film"}]),
        json!([{"value":"film","icon":"file.svg"}]),
        json!([{"value":"film","icon":"camera","url":"test"}]),
        json!([{"value":"film","description":{"en":"x".repeat(129)}}]),
        json!([{"value":"film","icon":"plugin"},{"value":"film","icon":"stream"}]),
    ] {
        doc["settingsUi"] = json!({"fields":[{"id":"profile","choices":choices}]});
        assert!(parse(&doc).is_err(), "{choices}");
    }
    let mut doc = view();
    doc["permissions"] = json!(["nativeView"]);
    assert!(parse(&doc).is_err());
}

#[test]
fn a_bound_setting_can_have_help_without_becoming_a_preference() {
    let mut doc = json!({
        "apiVersion":3, "minimumHostVersion":"3.9.0", "ai":{"supported":false},
        "id":"example.subtitles", "name":{"en":"Subtitles"}, "version":"1.0.0",
        "permissions":["subtitleStyle"],
        "actions":[{"id":"show", "label":{"en":"Show"},
            "command":{"type":"openPanel","panel":"subtitleStyle"}}],
        "settings":[{"id":"font","binding":"subtitleStyle","label":{"en":"Font"},
            "widget":{"kind":"font"},"default":"Arial"}],
        "settingsUi":{"fields":[{"id":"font","help":{"en":"Choose a font."}}]}
    });
    parse(&doc).unwrap();
    doc["settingsUi"]["section"] = json!("subtitles");
    assert!(parse(&doc).is_err());
}

#[test]
fn native_choices_use_canonical_indices_across_locales() {
    let mut doc = json!({
        "apiVersion":3, "minimumHostVersion":"3.9.0", "ai":{"supported":false},
        "id":"example.video", "name":{"en":"Video"}, "version":"1.0.0",
        "runtime":"native", "permissions":["neuralRendering"],
        "actions":[{"id":"show", "label":{"en":"Show"},
            "command":{"type":"openPanel","panel":"neuralRendering"}}],
        "videoSettings":[{"id":"quality","label":{"en":"Quality"},
            "widget":{"kind":"select","index":1,"options":["Low","High"]},
            "zhOptions":["低","高"]}],
        "settingsUi":{"fields":[{"id":"quality","variant":"subtle",
             "choices":[{"value":"1","icon":"sparkles"}]}]}
    });
    for kind in ["select", "segmentedControl"] {
        doc["videoSettings"][0]["widget"]["kind"] = json!(kind);
        let manifest = parse(&doc).unwrap();
        let ui = manifest.settings_ui.as_ref().unwrap();
        assert!(ui.section.is_none());
        for locale in ["en-US", "zh-CN"] {
            let control = manifest.video_settings[0].control_for_locale(locale);
            let choice = ui
                .field(&control.id)
                .unwrap()
                .choice(&control.value().unwrap())
                .unwrap();
            assert_eq!(choice.icon, Some(PlaybackControlIcon::Sparkles));
        }
    }
    for value in ["01", "+1", "2", "High", "高"] {
        doc["settingsUi"]["fields"][0]["choices"][0]["value"] = json!(value);
        assert!(parse(&doc).is_err(), "{value}");
    }
}
