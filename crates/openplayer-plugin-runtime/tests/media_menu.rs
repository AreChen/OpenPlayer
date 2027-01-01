use openplayer_plugin_runtime::PluginRegistry;
use openplayer_plugin_sdk::{
    Component, MediaMenuOrigin, MediaMenuSelection, PluginManifest, ViewEvent, ViewRequest,
};
use std::{fs, path::Path};

const MANIFEST: &[u8] = include_bytes!(
    "../../openplayer-plugin-sdk/examples/selection-summary/selection-summary.opplugin.json"
);

#[test]
fn a_browser_grant_does_not_inherit_media_menu_approval() {
    let mut m = PluginManifest::from_json(MANIFEST).unwrap();
    m.permissions
        .retain(|p| *p != openplayer_plugin_sdk::Permission::MediaSelection);
    m.permissions
        .push(openplayer_plugin_sdk::Permission::BrowserSelection);
    assert!(m.validate().is_err());
}

#[test]
#[ignore = "build the SDK selection_summary Wasm example first"]
fn compiled_selection_summary_round_trip() {
    let wasm = std::env::var_os("OPENPLAYER_SELECTION_WASM")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-unknown-unknown/release/examples/selection_summary.wasm")
        });
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("summary.opplugin.json");
    fs::copy(wasm, tmp.path().join("summary.wasm")).unwrap();
    let mut m = PluginManifest::from_json(MANIFEST).unwrap();
    m.id = "org.example.multi".into();
    let mut other = m.actions[0].clone();
    other.id = "other".into();
    m.actions.push(other);
    fs::write(&path, m.to_json().unwrap()).unwrap();
    PluginRegistry::check_file(&path).unwrap();
    let r = PluginRegistry::load_single(&path).unwrap();
    let mut legacy = m.clone();
    legacy.panel_contributions[0].slot = openplayer_plugin_sdk::PanelSlot::BrowserMedia;
    legacy.permissions = vec![
        openplayer_plugin_sdk::Permission::NativeView,
        openplayer_plugin_sdk::Permission::BrowserSelection,
    ];
    fs::write(&path, legacy.to_json().unwrap()).unwrap();
    let browser_only = PluginRegistry::load_single(&path).unwrap();
    assert_ne!(r.approval_key(&m.id), browser_only.approval_key(&m.id));
    for origin in [MediaMenuOrigin::Browser, MediaMenuOrigin::Playlist] {
        let event = |action: &str, second: &str| ViewRequest {
            action: action.into(),
            event: ViewEvent::MediaSelection {
                selection: MediaMenuSelection {
                    origin,
                    paths: vec![
                        r"C:\Test\本人.MP4".into(),
                        second.into(),
                        "/demo/b.mkv".into(),
                    ],
                },
            },
            ..Default::default()
        };
        assert!(
            browser_only
                .dispatch_view(&m.id, event("summary", "/demo/a.mp4"))
                .is_err()
        );
        let response = r
            .dispatch_view(&m.id, event("summary", "/demo/a.mp4"))
            .unwrap();
        let labels: Vec<_> = response
            .components
            .iter()
            .filter_map(|c| match c {
                Component::Label { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["MKV × 1", "MP4 × 2"]);
        assert!(response.state.is_empty() && response.save.is_none() && response.command.is_none());
        assert!(
            r.dispatch_view(&m.id, event("other", "/demo/a.mp4"))
                .is_err()
        );
        assert!(
            r.dispatch_view(&m.id, event("summary", "https://example.org/a.mp4"))
                .is_err()
        );
    }
}
