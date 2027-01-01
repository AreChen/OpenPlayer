use super::*;
use openplayer_plugin_sdk::{IndexQuery, ViewCommand, ViewRequest, ViewResponse, index_limits};

const A: &str = "example.one";
const B: &str = "example.two";

fn query(text: &str, cursor: Option<String>) -> IndexRequest {
    IndexRequest::Query {
        collection: "terms".into(),
        query: IndexQuery {
            text: text.into(),
            tag: Some("demo".into()),
            cursor,
            limit: 1,
            ..Default::default()
        },
    }
}

fn sample() -> IndexRequest {
    IndexRequest::Patch {
        collection: "terms".into(),
        source: "common".into(),
        upserts: [("1", "Épisode"), ("2", "关键帧")]
            .map(|(id, title)| IndexDocument {
                id: id.into(),
                title: title.into(),
                text: "description".into(),
                tags: vec!["demo".into()],
                order: 7,
            })
            .to_vec(),
        removals: Vec::new(),
    }
}

fn detail() -> IndexRequest {
    IndexRequest::Get {
        collection: "terms".into(),
        source: "common".into(),
        id: "2".into(),
    }
}

#[test]
fn sdk_and_storage_quotas_match() {
    assert_eq!(
        [
            index_limits::RECORDS,
            index_limits::BYTES,
            index_limits::BATCH,
            index_limits::PAGE,
            index_limits::TITLE,
            index_limits::TEXT,
            index_limits::TAGS,
            index_limits::TAG,
            index_limits::COLLECTION,
            index_limits::SOURCE,
            index_limits::ID,
            index_limits::QUERY,
            index_limits::CURSOR
        ],
        [
            db::MAX_RECORDS,
            db::MAX_BYTES,
            db::MAX_BATCH,
            db::MAX_PAGE,
            db::MAX_TITLE,
            db::MAX_TEXT,
            db::MAX_TAGS,
            db::MAX_TAG,
            db::MAX_COLLECTION,
            db::MAX_SOURCE,
            db::MAX_ID,
            db::MAX_QUERY,
            db::MAX_CURSOR
        ],
    );
}

#[test]
fn stored_pages_isolate_calls_and_return_only_matching_references() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("plugins");
    let call = |plugin: &str, request| execute(&root, plugin, request, || true);
    let empty = IndexResult::Record { record: None };
    assert_eq!(call(A, detail())?, empty);
    assert!(!database(&root, A).exists());
    for owner in [A, B] {
        assert_eq!(call(owner, detail())?, empty);
        call(owner, sample())?;
    }
    for (text, id) in [("gjz", "2"), ("EPISODE", "1"), ("nomatch", "missing")] {
        let IndexResult::Page { items, .. } = call(A, query(text, None))? else {
            unreachable!()
        };
        assert_eq!(items.first().map_or("missing", |item| &*item.id), id);
    }
    let IndexResult::Page { cursor, .. } = call(A, query("", None))? else {
        unreachable!()
    };
    assert!(cursor.is_some());
    assert!(matches!(
        call(B, query("", cursor.clone()))?,
        IndexResult::Page { stale: true, .. }
    ));
    assert!(matches!(
        call(A, query("", cursor.clone()))?,
        IndexResult::Page {
            stale: false,
            cursor: None,
            ..
        }
    ));
    let clear = IndexRequest::ClearSource {
        collection: "terms".into(),
        source: "common".into(),
    };
    call(A, clear)?;
    assert_eq!(call(A, detail())?, empty);
    assert!(matches!(
        call(A, query("", cursor))?,
        IndexResult::Page { stale: true, .. }
    ));
    purge(&root, A)?;
    assert!(!database(&root, A).exists());
    assert!(matches!(
        call(B, detail())?,
        IndexResult::Record { record: Some(_) }
    ));
    Ok(())
}

#[test]
fn cancelled_before_commit_and_busy_sessions_cannot_write() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("plugins");
    assert!(execute(&root, A, sample(), || false).is_err());
    assert!(!database(&root, A).exists());
    let guard = gate(&database(&root, A));
    let lock = guard.lock().unwrap();
    assert!(execute(&root, A, sample(), || true).is_err());
    assert!(!database(&root, A).exists());
    drop(lock);
    let checks = Cell::new(0);
    assert!(
        execute(&root, A, sample(), || {
            checks.set(checks.get() + 1);
            checks.get() < 3
        })
        .is_err()
    );
    assert!(checks.get() >= 3);
    assert_eq!(
        execute(&root, A, detail(), || true)?,
        IndexResult::Record { record: None }
    );
    Ok(())
}

/// Build tools/plugin-cli/examples/glossary for wasm32-unknown-unknown first.
/// Copies only the synthetic Wasm and manifest, never the installed profile.
#[test]
#[ignore = "needs OPENPLAYER_GLOSSARY_WASM pointing at the stand-alone example build"]
fn independent_wasm_glossary_indexes_without_media_permissions() -> Result<()> {
    let wasm = fs::read(std::env::var_os("OPENPLAYER_GLOSSARY_WASM").context("missing example")?)?;
    let manifest = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/plugin-cli/examples/glossary/manifest.json"
    ));
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("plugins");
    fs::create_dir(&root)?;
    for id in [A, B, "example.no-grant", "example.legacy"] {
        let mut config: serde_json::Value = serde_json::from_str(manifest)?;
        config["id"] = id.into();
        if id == "example.no-grant" {
            config["permissions"] = serde_json::json!(["nativeView"]);
        } else if id == "example.legacy" {
            config["minimumHostVersion"] = "4.3.0".into();
        }
        fs::write(
            root.join(format!("{id}.opplugin.json")),
            serde_json::to_vec(&config)?,
        )?;
        fs::write(root.join(format!("{id}.wasm")), &wasm)?;
    }
    let registry = PluginRegistry::load(&root, &[]);
    let mut view = ViewRequest {
        action: "open".into(),
        locale: Some("zh-CN".into()),
        ..Default::default()
    };
    for id in ["example.no-grant", "example.legacy"] {
        assert!(registry.plugin(id).is_some());
        let key = registry.approval_key(id).unwrap();
        assert!(!authorized(&registry, id, key, true));
        assert!(registry.dispatch_view(id, view.clone()).is_err());
    }
    let click = |id: &str| ViewEvent::Click { id: id.into() };
    let step = |id: &str, view: &mut ViewRequest, event| -> Result<(IndexResult, ViewResponse)> {
        view.event = event;
        let response = registry.dispatch_view(id, view.clone())?;
        let Some(ViewCommand::Index { request }) = response.command else {
            anyhow::bail!("missing index operation");
        };
        let output = execute(&root, id, *request, || true)?;
        view.state = response.state;
        view.event = ViewEvent::Completed {
            text: serde_json::to_string(&output)?,
        };
        let response = registry.dispatch_view(id, view.clone())?;
        assert!(response.command.is_none());
        view.state = response.state.clone();
        Ok((output, response))
    };
    for id in [A, B] {
        let key = registry.approval_key(id).unwrap();
        assert!(authorized(&registry, id, key, true));
        assert!(!authorized(&registry, id, key, false));
        assert!(!authorized(&registry, id, "revoked", true));
        view.state.clear();
        view.fields.clear();
        assert!(
            matches!(step(id,&mut view,ViewEvent::Open)?.0, IndexResult::Page { items, .. } if items.is_empty())
        );
        assert!(matches!(
            step(id, &mut view, click("seed"))?.0,
            IndexResult::Updated { .. }
        ));
        assert!(
            matches!(step(id,&mut view,click("find"))?.0, IndexResult::Page { items, cursor: Some(_), .. } if items.len()==3)
        );
        assert!(
            matches!(step(id,&mut view,click("next"))?.0, IndexResult::Page { items, cursor: None, .. } if items.len()==3)
        );
        view.fields.insert("term".into(), "gjz".into());
        assert!(
            matches!(step(id,&mut view,click("search"))?.0, IndexResult::Page { items, .. } if items.len()==1)
        );
        let (IndexResult::Record { record: Some(term) }, response) =
            step(id, &mut view, click("term-0"))?
        else {
            unreachable!()
        };
        assert_eq!(term.id, "frame");
        assert!(response.components.iter().any(|c| matches!(c, openplayer_plugin_sdk::Component::Label { text } if text.contains("关键帧"))));
    }
    // Reopen with no saved view state, then purge just A's sample source.
    let fresh = ViewRequest {
        action: "open".into(),
        ..Default::default()
    };
    let first_page = |id| -> Result<usize> {
        let (IndexResult::Page { items, .. }, _) = step(id, &mut fresh.clone(), ViewEvent::Open)?
        else {
            anyhow::bail!("missing first page");
        };
        Ok(items.len())
    };
    assert_eq!(first_page(A)?, 3);
    assert!(matches!(
        step(A, &mut fresh.clone(), click("erase"))?.0,
        IndexResult::Updated { .. }
    ));
    assert_eq!(first_page(A)?, 0);
    assert_eq!(first_page(B)?, 3);
    Ok(())
}
