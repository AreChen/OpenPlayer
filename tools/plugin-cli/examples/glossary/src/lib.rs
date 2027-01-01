//! A stand-alone API 3 view. The host stores the terms and owns the query cursor.
use openplayer_plugin_sdk::{
    Component, IndexDocument, IndexHit, IndexQuery, IndexRequest, IndexResult, IndexSort,
    PlaybackContext, ViewCommand, ViewEvent, ViewRequest, ViewResponse, export_plugin, export_view,
    index_limits,
};
use serde::{Deserialize, Serialize};

mod words;
const COLLECTION: &str = "glossary";
const SOURCE: &str = "sample";

#[derive(Default, Serialize, Deserialize)]
struct State {
    query: String,
    items: Vec<IndexHit>,
    cursor: Option<String>,
    detail: Option<IndexDocument>,
}

fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}

fn query(text: &str, cursor: Option<String>) -> IndexRequest {
    IndexRequest::Query {
        collection: COLLECTION.into(),
        query: IndexQuery {
            source: Some(SOURCE.into()),
            text: text.into(),
            sort: IndexSort::Title,
            limit: 3,
            cursor,
            ..Default::default()
        },
    }
}

fn render(request: ViewRequest) -> ViewResponse {
    let lang = request.language_index();
    let mut state = serde_json::from_str::<State>(&request.state).unwrap_or_default();
    let mut view = ViewResponse::default();
    let input = request
        .fields
        .get("term")
        .map_or(&*state.query, String::as_str);
    let mut message = None;
    let op = match &request.event {
        ViewEvent::Open => Some(query("", None)),
        ViewEvent::Click { id } if id == "seed" => Some(IndexRequest::Patch {
            collection: COLLECTION.into(),
            source: SOURCE.into(),
            upserts: words::samples(),
            removals: Vec::new(),
        }),
        ViewEvent::Click { id } if id == "erase" => Some(IndexRequest::ClearSource {
            collection: COLLECTION.into(),
            source: SOURCE.into(),
        }),
        ViewEvent::Click { id } if matches!(id.as_str(), "search" | "find" | "next" | "clear") => {
            let text = if id == "clear" { "" } else { input.trim() };
            if text.len() > index_limits::QUERY {
                message = Some(words::SHORTER[lang]);
                None
            } else {
                let cursor = (id == "next" && text == state.query)
                    .then(|| state.cursor.clone())
                    .flatten();
                state.query = text.into();
                Some(query(&state.query, cursor))
            }
        }
        ViewEvent::Click { id } => id
            .strip_prefix("term-")
            .and_then(|i| i.parse::<usize>().ok())
            .and_then(|i| state.items.get(i))
            .map(|hit| IndexRequest::Get {
                collection: COLLECTION.into(),
                source: hit.source.clone(),
                id: hit.id.clone(),
            }),
        ViewEvent::Completed { text } => {
            match serde_json::from_str::<IndexResult>(text) {
                Ok(IndexResult::Page {
                    items,
                    cursor,
                    stale,
                    ..
                }) => {
                    state.items = items;
                    state.cursor = cursor;
                    state.detail = None;
                    if stale {
                        message = Some(words::RESTART[lang]);
                    } else if state.items.is_empty() {
                        message = Some(words::EMPTY[lang]);
                    }
                }
                Ok(IndexResult::Record { record }) => {
                    state.detail = record;
                    if state.detail.is_none() {
                        message = Some(words::RESTART[lang]);
                    }
                }
                Ok(IndexResult::Updated { .. }) => {
                    state = State::default();
                    message = Some(words::RESTART[lang]);
                }
                Err(_) => message = Some(words::FAILED[lang]),
            }
            None
        }
        ViewEvent::Cancelled => {
            message = Some(words::CANCELLED[lang]);
            None
        }
        ViewEvent::Failed => {
            message = Some(words::FAILED[lang]);
            None
        }
        _ => None,
    };
    view.components.push(Component::Search {
        id: "term".into(),
        label: words::SEARCH[lang].into(),
        value: state.query.clone(),
        submit: "search".into(),
        clear: Some("clear".into()),
    });
    view.button("find", words::SEARCH[lang], true);
    if let Some(message) = message {
        view.label(message);
    }
    for (i, hit) in state.items.iter().enumerate() {
        view.button(&format!("term-{i}"), &hit.title, false);
    }
    if state.cursor.is_some() {
        view.button("next", words::NEXT[lang], false);
    }
    if let Some(term) = &state.detail {
        view.label(&term.title);
        view.label(&term.text);
    }
    view.button("seed", words::ADD[lang], false);
    view.confirm_button("erase", words::ERASE[lang], words::CONFIRM[lang]);
    view.state = serde_json::to_string(&state).unwrap_or_default();
    view.command = op.map(|request| ViewCommand::Index {
        request: Box::new(request),
    });
    view
}

export_plugin!(invoke);
export_view!(render);

#[cfg(test)]
mod tests;
