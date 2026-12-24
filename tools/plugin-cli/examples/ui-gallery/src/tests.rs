use super::*;
use openplayer_plugin_sdk::{PageLayout, Permission, PosterDensity};
use std::{collections::HashSet, mem::discriminant};

// Mirror the host. Every click receives the previous state, visible form
// fields and current control values. Validate the response before using it.
fn event(zh: bool, prev: &ViewResponse, id: &str, values: &[(&str, &str)]) -> ViewResponse {
    let mut req = ViewRequest {
        action: "gallery".into(),
        chinese: zh,
        state: prev.state.clone(),
        event: if id.is_empty() {
            ViewEvent::Open
        } else {
            ViewEvent::Click { id: id.into() }
        },
        ..Default::default()
    };
    for c in &prev.components {
        if let Some((id, text)) = c.input() {
            req.fields.insert(id.into(), text.into());
        }
        if let C::Control(c) = c
            && let Some(value) = c.value()
        {
            req.fields.insert(c.id.clone(), value);
        }
    }
    for &(id, value) in values {
        *req.fields.get_mut(id).expect("field must be visible") = value.into();
    }
    let out = render(req.clone());
    out.validate(&req, &[Permission::NativeView]).unwrap();
    assert!(out.command.is_none() && out.save.is_none() && out.result.is_none());
    out
}

fn scope(out: &ViewResponse) -> &str {
    out.components
        .iter()
        .find_map(|c| match c {
            C::FormScope { id } => Some(id.as_str()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn both_locales_exercise_every_general_component_and_widget() {
    for zh in [false, true] {
        let mut components = HashSet::new();
        let mut widgets = HashSet::new();
        let mut out = ViewResponse::default();
        for (id, values) in [
            ("", &[][..]),
            ("open-0", &[]),
            ("play-0", &[]),
            ("back", &[]),
            ("layout", &[]),
            ("form", &[]),
            ("find", &[("q", "夜行")]),
            ("apply", &[("note", "")]),
            ("video", &[]),
            ("clip", &[]),
        ] {
            out = event(zh, &out, id, values);
            for c in &out.components {
                assert!(!matches!(c, C::SessionRow { .. }));
                components.insert(discriminant(c));
                if let C::Control(c) = c {
                    widgets.insert(discriminant(&c.widget));
                }
            }
        }
        // SessionRow alone requires real video sessions and a sidebar.
        assert_eq!(components.len(), 18);
        assert_eq!(widgets.len(), 11);
    }
}

#[test]
fn thumbnail_details_and_quick_play_use_distinct_routes() {
    let home = event(false, &ViewResponse::default(), "", &[]);
    let mut shelves = Vec::new();
    for c in &home.components {
        let sample = match c {
            C::Shelf {
                landscape, items, ..
            } => {
                assert!(items.len() >= 12);
                shelves.push(*landscape);
                items.last().unwrap()
            }
            C::Spotlight { item, .. } => item,
            _ => continue,
        };
        assert!(sample.image.is_none());
        let open = event(false, &home, sample.page.as_ref().unwrap(), &[]);
        let play = event(false, &home, sample.play.as_ref().unwrap(), &[]);
        for (expected, view) in [(0, &open), (1, &play)] {
            assert!(
                view.components
                    .iter()
                    .any(|c| matches!(c, C::Tabs { active, .. } if *active == expected))
            );
            assert!(view.components.iter().any(
                |c| matches!(c, C::TextBlock { text, .. } if text.starts_with(&sample.title))
            ));
            assert_eq!(scope(&event(false, view, "back", &[])), "cards");
        }
        let next = open
            .components
            .iter()
            .find_map(|c| match c {
                C::Choices { items, .. } => Some(items[0].id.as_str()),
                _ => None,
            })
            .unwrap();
        assert_ne!(scope(&event(false, &open, next, &[])), scope(&open));
    }
    assert_eq!(shelves, [true, false]);
}

#[test]
fn layout_and_density_survive_card_navigation() {
    let mut out = event(true, &ViewResponse::default(), "layout", &[]);
    out = event(true, &out, "density", &[("density", "1")]);
    let density = PosterDensity::Compact;
    for (mode, layout) in [
        ("0", PageLayout::Posters { density }),
        ("1", PageLayout::Landscape { density }),
        ("2", PageLayout::Grid { columns: 4 }),
        ("3", PageLayout::List {}),
        ("0", PageLayout::Posters { density }),
    ] {
        out = event(true, &out, "mode", &[("mode", mode)]);
        out = event(true, &out, "open-1", &[]);
        out = event(true, &out, "back", &[]);
        assert!(out.components.iter().any(|c| matches!(c, C::Page { page } if page.layout == layout && page.items.len()==cards::TITLES.len())));
    }
}

#[test]
fn search_clear_keeps_the_draft_and_errors_are_recoverable() {
    let mut out = event(false, &ViewResponse::default(), "form", &[]);
    out = event(
        false,
        &out,
        "find",
        &[("q", "NIGHT TRAIN"), ("note", "更新\nDraft")],
    );
    assert!(
        out.components
            .iter()
            .any(|c| matches!(c, C::Row { id, .. } if id=="open-0"))
    );
    out = event(false, &out, "open-0", &[]);
    out = event(false, &out, "back", &[]);
    out = event(false, &out, "clear", &[]);
    assert!(out.components.iter().any(|c| c.input() == Some(("q", ""))));
    assert!(
        out.components
            .iter()
            .any(|c| c.input() == Some(("note", "更新\nDraft")))
    );
    out = event(false, &out, "apply", &[("note", " ")]);
    assert!(
        out.components
            .iter()
            .any(|c| matches!(c, C::FieldError { field, .. } if field=="note"))
    );
    out = event(false, &out, "apply", &[("note", "OK")]);
    assert!(
        !out.components
            .iter()
            .any(|c| matches!(c, C::FieldError { .. }))
    );
}

#[test]
fn picture_controls_preview_and_reset_only_their_own_values() {
    let mut out = event(false, &ViewResponse::default(), "layout", &[]);
    out = event(false, &out, "mode", &[("mode", "3")]);
    out = event(false, &out, "video", &[]);
    for (id, value, amount) in [("factor", "25", 25), ("on", "false", 0), ("reset", "", 70)] {
        out = event(
            false,
            &out,
            id,
            &if value.is_empty() {
                vec![]
            } else {
                vec![(id, value)]
            },
        );
        assert!(out.components.iter().any(|c| matches!(c, C::Control(Control { widget: Widget::Progress { percent }, .. }) if *percent == amount)));
    }
    out = event(false, &out, "layout", &[]);
    assert!(
        out.components
            .iter()
            .any(|c| matches!(c, C::Page { page } if page.layout==PageLayout::List {}))
    );
}

#[test]
fn range_rechecks_the_duration_without_exporting() {
    let out = event(false, &ViewResponse::default(), "clip", &[]);
    for (end, expected) in [
        ("1.1", "100 ms"),
        ("11", "Invalid range"),
        ("0.25", "Invalid range"),
    ] {
        let checked = event(false, &out, "apply", &[("end", end)]);
        assert!(
            checked
                .components
                .iter()
                .any(|c| matches!(c, C::Label {text} if text.ends_with(expected)))
        );
    }
}
