use super::*;
use openplayer_plugin_sdk::{Permission, PluginManifest};

fn click(id: &str) -> ViewEvent {
    ViewEvent::Click { id: id.into() }
}

fn step(request: &mut ViewRequest, event: ViewEvent) -> Option<IndexRequest> {
    request.event = event;
    let view = render(request.clone());
    view.validate(request, &[Permission::Storage, Permission::NativeView])
        .unwrap();
    request.state = view.state;
    view.command.map(|command| match command {
        ViewCommand::Index { request } => *request,
        _ => panic!("unexpected command"),
    })
}

#[test]
fn declared_permissions_and_all_translations_are_usable() {
    let manifest = PluginManifest::from_json(include_bytes!("../manifest.json")).unwrap();
    assert_eq!(
        manifest.permissions,
        [Permission::NativeView, Permission::Storage]
    );
    for lang in [
        "en-US", "zh-CN", "zh-Hant", "ja-JP", "ko-KR", "es-ES", "pt-BR", "fr-FR", "de-DE",
    ] {
        let mut request = ViewRequest {
            locale: Some(lang.into()),
            ..Default::default()
        };
        assert!(matches!(
            step(&mut request, ViewEvent::Open),
            Some(IndexRequest::Query { .. })
        ));
        assert!(matches!(
            step(&mut request, click("seed")),
            Some(IndexRequest::Patch { .. })
        ));
        assert!(matches!(
            step(&mut request, click("erase")),
            Some(IndexRequest::ClearSource { .. })
        ));
        assert!(step(&mut request, ViewEvent::Cancelled).is_none());
        assert!(step(&mut request, ViewEvent::Failed).is_none());
    }
}

#[test]
fn selection_uses_source_and_id_and_never_replays_an_outdated_cursor() {
    let mut request = ViewRequest::default();
    let result = |stale: bool| ViewEvent::Completed {
        text: serde_json::to_string(&IndexResult::Page {
            revision: 4,
            items: vec![IndexHit {
                source: SOURCE.into(),
                id: "frame".into(),
                title: "Keyframe".into(),
                order: 0,
            }],
            cursor: (!stale).then(|| "opaque".into()),
            stale,
        })
        .unwrap(),
    };
    assert!(step(&mut request, result(false)).is_none());
    assert!(matches!(step(&mut request, click("term-0")),
        Some(IndexRequest::Get { id, source, .. }) if id == "frame" && source == SOURCE));
    assert!(matches!(step(&mut request, click("next")),
        Some(IndexRequest::Query { query, .. }) if query.cursor.as_deref() == Some("opaque")));
    request.fields.insert("term".into(), "gjz".into());
    assert!(matches!(step(&mut request, click("next")),
        Some(IndexRequest::Query { query, .. }) if query.cursor.is_none() && query.text == "gjz"));
    assert!(step(&mut request, result(true)).is_none());
    assert!(matches!(step(&mut request, click("search")),
        Some(IndexRequest::Query { query, .. }) if query.cursor.is_none()));
}
