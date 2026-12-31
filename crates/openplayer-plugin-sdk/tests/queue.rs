#![cfg(feature = "queue")]
use openplayer_plugin_sdk::{
    Permission::{self, *},
    PluginManifest, QueueChange, QueueRequest, QueueSort, ViewCommand, ViewEvent, ViewRequest,
    ViewResponse,
};
use serde_json::{Value, json};

#[test]
fn queue_grants_require_explicit_api_3_approval_and_a_4_2_view() {
    let example = json!({
        "id":"example.queue", "apiVersion":3, "version":"1.0.0", "name":{"en":"Queue"},
        "runtime":"wasm", "minimumHostVersion":"4.2.0", "ai":{"supported":false},
        "permissions":["nativeView","queueRead","queueWrite"],
        "actions":[{"id":"manage","label":{"en":"Manage"},"command":{
            "type":"openView","view":{"minimumHostVersion":"4.2.0"}
        }}]
    });
    let check = |value: &Value| PluginManifest::from_json(&serde_json::to_vec(value).unwrap());
    check(&example).unwrap();
    for (path, value) in [
        ("/apiVersion", json!(2)),
        ("/minimumHostVersion", json!("4.1.0")),
        ("/actions/0/command/view/minimumHostVersion", json!("4.1.0")),
        ("/permissions", json!(["nativeView", "queueWrite"])),
        ("/permissions", json!(["queueRead", "queueWrite"])),
    ] {
        let mut bad = example.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(check(&bad).is_err(), "{path}");
    }
}

fn valid(request: QueueRequest, grants: &[Permission], event: ViewEvent) -> bool {
    let response = ViewResponse {
        command: Some(ViewCommand::Queue { request }),
        ..Default::default()
    };
    response
        .validate(
            &ViewRequest {
                event,
                ..Default::default()
            },
            grants,
        )
        .is_ok()
}

fn edit(change: QueueChange) -> QueueRequest {
    QueueRequest::Edit {
        queue_revision: 42,
        change,
    }
}

#[test]
fn separate_read_write_history_and_snapshot_grants_are_click_scoped() {
    let read = QueueRequest::List {
        offset: 100,
        upcoming: true,
    };
    let change = edit(QueueChange::Move { id: 3, to: 0 });
    let click = ViewEvent::Click { id: "apply".into() };
    let mut p = vec![NativeView, QueueRead];
    assert!(valid(read.clone(), &p, click.clone()));
    assert!(!valid(read.clone(), &[NativeView], click.clone()));
    assert!(!valid(change.clone(), &p, click.clone()));
    p.push(QueueWrite);
    assert!(valid(change.clone(), &p, click.clone()));
    for event in [
        ViewEvent::Open,
        ViewEvent::Completed { text: "{}".into() },
        ViewEvent::LanguageChanged,
    ] {
        assert!(!valid(read.clone(), &p, event.clone()));
        assert!(!valid(change.clone(), &p, event));
    }
    let history = edit(QueueChange::Sort {
        by: QueueSort::Unplayed,
        descending: false,
    });
    let save = edit(QueueChange::Save {});
    assert!(!valid(history.clone(), &p, click.clone()));
    assert!(!valid(save.clone(), &p, click.clone()));
    p.extend([PlaybackRead, Storage]);
    assert!(valid(history, &p, click.clone()));
    assert!(valid(save, &p, click));
}

#[test]
fn append_requires_library_ids_and_rejects_paths_or_unbounded_batches() {
    let p = [
        NativeView,
        QueueRead,
        QueueWrite,
        MediaList,
        Storage,
        BrowserSelection,
    ];
    let append = |ids: Vec<String>, grants: &[Permission]| {
        valid(
            edit(QueueChange::Append { ids }),
            grants,
            ViewEvent::Click {
                id: "append".into(),
            },
        )
    };
    assert!(append(vec!["m-123".into()], &p));
    assert!(!append(vec!["m-123".into()], &p[..5]));
    for invalid in [
        vec![],
        vec!["m".into(); 257],
        vec!["../file".into()],
        vec!["C:\\file.mp4".into()],
        vec!["https://server".into()],
    ] {
        assert!(!append(invalid, &p));
    }
}

#[test]
fn changes_require_revision_and_only_the_declared_fields() {
    let req = edit(QueueChange::PlayNext { id: 17 });
    assert_eq!(
        json!(req),
        json!({"type":"edit","queueRevision":42,"change":{"action":"playNext","id":17}})
    );
    for bad in [
        json!({"type":"edit","change":{"action":"playNext","id":17}}),
        json!({"type":"edit","queueRevision":10,"change":{"action":"save","path":"file"}}),
        json!({"type":"edit","queueRevision":10,"change":{"action":"mode","shuffle":true,"end":"other"}}),
    ] {
        assert!(serde_json::from_value::<QueueRequest>(bad).is_err());
    }
    for sort in QueueSort::ALL {
        assert_eq!(json!(sort), sort.key());
        let change = edit(QueueChange::Sort {
            by: sort,
            descending: true,
        });
        assert_eq!(
            serde_json::from_value::<QueueRequest>(json!(change)).unwrap(),
            change
        );
    }
}
