#![cfg(feature = "media-menu")]
use openplayer_plugin_sdk::{
    HostAction, MAX_MEDIA_MENU_BYTES, MAX_MEDIA_MENU_ITEMS, MediaMenuOrigin, MediaMenuSelection,
    Permission, PluginManifest, ViewCommand, ViewEvent, ViewRequest, ViewResponse,
};

const SAMPLE: &[u8] =
    include_bytes!("../examples/selection-summary/selection-summary.opplugin.json");

fn selection() -> MediaMenuSelection {
    MediaMenuSelection {
        origin: MediaMenuOrigin::Playlist,
        paths: vec![r"C:\Examples\视频.mp4".into(), "/films/test.mkv".into()],
    }
}

#[test]
fn independent_packages_need_both_opt_in_and_approval() {
    let mut manifest = PluginManifest::from_json(SAMPLE).unwrap();
    selection().authorize(&manifest, "summary").unwrap();
    manifest.id = "org.test.independent".into();
    manifest.validate().unwrap();
    let mut redirected = manifest.actions[0].clone();
    redirected.id = "elsewhere".into();
    manifest.actions.push(redirected);
    manifest.validate().unwrap();
    assert!(selection().authorize(&manifest, "elsewhere").is_err());
    let mut missing = manifest.clone();
    missing
        .permissions
        .retain(|p| *p != Permission::MediaSelection);
    missing.permissions.push(Permission::BrowserSelection);
    assert!(missing.validate().is_err());
    assert!(selection().authorize(&missing, "summary").is_err());
    manifest.panel_contributions.clear();
    assert!(manifest.validate().is_err());
}

#[test]
fn old_hosts_and_older_views_cannot_opt_in() {
    let mut m = PluginManifest::from_json(SAMPLE).unwrap();
    m.api_version = 2;
    assert!(m.validate().is_err());
    m.api_version = 3;
    for version in [None, Some("4.4.9"), Some("4.5.0-beta.1")] {
        m.minimum_host_version = version.map(str::to_owned);
        assert!(m.validate().is_err());
    }
    m.minimum_host_version = Some("4.5.0".into());
    let HostAction::OpenView { view } = &mut m.actions[0].command else {
        panic!()
    };
    view.minimum_host_version = "4.4.0".into();
    assert!(m.validate().is_err());
}

#[test]
fn selection_is_bounded_and_never_contains_streams_or_network_paths() {
    let mut s = selection();
    for invalid in [
        "",
        "relative",
        "file:///test",
        "https://example.org/test.mp4",
        "rtsp://example.org",
        "//server/share/file",
        r"\\server\share\file",
        "/bad\0name",
    ] {
        s.paths[1] = invalid.into();
        assert!(s.validate().is_err());
    }
    s.paths = vec!["/a".into(); MAX_MEDIA_MENU_ITEMS];
    s.validate().unwrap();
    s.paths.push("/b".into());
    assert!(s.validate().is_err());
    s.paths = vec![format!("/{}", "x".repeat(MAX_MEDIA_MENU_BYTES))];
    assert!(s.validate().is_err());
    s.paths.clear();
    assert!(s.validate().is_err());
}

#[test]
fn dispatch_is_scoped_to_display_only_until_a_new_click() {
    let m = PluginManifest::from_json(SAMPLE).unwrap();
    for origin in [MediaMenuOrigin::Browser, MediaMenuOrigin::Playlist] {
        let selection = MediaMenuSelection {
            origin,
            ..selection()
        };
        let event = ViewEvent::MediaSelection {
            selection: selection.clone(),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], "mediaSelection");
        let request = ViewRequest {
            action: "summary".into(),
            event: serde_json::from_value(json).unwrap(),
            ..Default::default()
        };
        let mut response = ViewResponse::default();
        response.label("Ready");
        response.validate(&request, &m.permissions).unwrap();
        assert!(
            response
                .validate(&request, &[Permission::NativeView])
                .is_err()
        );
        response.save = Some("stored".into());
        let mut permissions = m.permissions.clone();
        permissions.push(Permission::Storage);
        assert!(response.validate(&request, &permissions).is_err());
        response.save = None;
        response.command = Some(ViewCommand::WriteClipboard {
            content: openplayer_plugin_sdk::ClipboardContent::Text {
                text: "copy".into(),
            },
        });
        permissions.push(Permission::ClipboardWrite);
        assert!(response.validate(&request, &permissions).is_err());
        assert!(
            matches!(request.event, ViewEvent::MediaSelection { selection: actual } if actual == selection)
        );
    }
}
