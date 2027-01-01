use super::*;
use crate::{Permission, ViewCommand, ViewEvent, ViewRequest, ViewResponse};
use serde_json::json;

const GRANTS: [Permission; 2] = [Permission::NativeView, Permission::Storage];

fn response(request: IndexRequest) -> ViewResponse {
    ViewResponse {
        command: Some(ViewCommand::Index {
            request: Box::new(request),
        }),
        ..Default::default()
    }
}

fn patch() -> IndexRequest {
    IndexRequest::Patch {
        collection: "terms".into(),
        source: "common".into(),
        upserts: vec![IndexDocument {
            id: "2".into(),
            title: "关键帧".into(),
            text: "Keyframe".into(),
            ..Default::default()
        }],
        removals: vec!["1".into()],
    }
}

#[test]
fn reads_require_own_storage_and_writes_require_a_click() {
    let read = response(IndexRequest::Query {
        collection: "terms".into(),
        query: IndexQuery::default(),
    });
    let mut write = response(patch());
    let mut event = ViewRequest::default();
    assert!(read.validate(&event, &GRANTS).is_ok());
    assert!(write.validate(&event, &GRANTS).is_err());
    for grant in GRANTS {
        assert!(read.validate(&event, &[grant]).is_err());
    }
    event.event = ViewEvent::Click { id: "save".into() };
    assert!(write.validate(&event, &GRANTS).is_ok());
    assert!(read.validate(&event, &GRANTS).is_ok());
    for grant in GRANTS {
        assert!(write.validate(&event, &[grant]).is_err());
    }
    write.save = Some("another operation".into());
    assert!(write.validate(&event, &GRANTS).is_err());
    write.save = None;
    for next in [
        ViewEvent::Completed {
            text: String::new(),
        },
        ViewEvent::Cancelled,
        ViewEvent::LanguageChanged,
        ViewEvent::Playback {
            event: crate::PlaybackEvent::Loaded,
        },
    ] {
        event.event = next;
        assert!(read.validate(&event, &GRANTS).is_err());
        assert!(write.validate(&event, &GRANTS).is_err());
    }
    event.event = ViewEvent::Tool {
        request: crate::ToolRequest {
            tool: "example.lookup".into(),
            input: json!({}),
        },
    };
    write.result = Some(crate::ToolResult::Accepted);
    assert!(write.validate(&event, &GRANTS).is_err());
}

#[test]
fn wire_contract_never_accepts_owner_or_disk_path() {
    let mut wire = serde_json::to_value(patch()).unwrap();
    assert_eq!(
        serde_json::from_value::<IndexRequest>(wire.clone()).unwrap(),
        patch()
    );
    wire["owner"] = json!("someone.else");
    assert!(serde_json::from_value::<IndexRequest>(wire).is_err());
    let path = json!({"type":"query","collection":"t","query":{"path":"outside.redb"}});
    assert!(serde_json::from_value::<IndexRequest>(path).is_err());
    let query: IndexRequest =
        serde_json::from_value(json!({"type":"query","collection":"t"})).unwrap();
    assert!(query.validate().is_ok());
    for bad in [
        json!({"type":"get","collection":"t","source":"s","id":".."}),
        json!({"type":"patch","collection":"t","source":"s"}),
        json!({"type":"clearSource","collection":"t","source":".." }),
        json!({"type":"patch","collection":"t","source":"s","removals":["a","a"]}),
        json!({"type":"patch","collection":"t","source":"s","upserts":[{"id":"a","title":"a"}],"removals":["a"]}),
        json!({"type":"query","collection":"t","query":{"limit":0}}),
        json!({"type":"query","collection":"t","query":{"limit":101}}),
        json!({"type":"query","collection":"t","query":{"source":"../other"}}),
        json!({"type":"query","collection":"t","query":{"cursor":"x".repeat(2049)}}),
        json!({"type":"query","collection":"t","query":{"text":"查".repeat(86)}}),
    ] {
        assert!(
            serde_json::from_value::<IndexRequest>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}

#[test]
fn batch_is_bounded_by_bytes_and_total_mutations() {
    let mut request = patch();
    let IndexRequest::Patch { removals, .. } = &mut request else {
        unreachable!()
    };
    *removals = (1..index_limits::BATCH)
        .map(|i| format!("drop{i}"))
        .collect();
    assert!(request.validate().is_ok());
    let IndexRequest::Patch { removals, .. } = &mut request else {
        unreachable!()
    };
    removals.push("one-too-many".into());
    assert!(request.validate().is_err());
    let IndexRequest::Patch {
        upserts, removals, ..
    } = &mut request
    else {
        unreachable!()
    };
    removals.clear();
    upserts[0].title = "词".repeat(index_limits::TITLE / 3 + 1);
    assert!(request.validate().is_err());
}
