//! Offline SDK 3.5 gallery. No files, media, commands or persistent preferences.
use openplayer_plugin_sdk::{
    Component as C, Control, PlaybackContext, ViewAction, ViewEvent, ViewRequest, ViewResponse,
    ViewTab, Widget, export_plugin, export_view, validate_time_range,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod cards;
#[cfg(test)]
mod tests;

fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}

type Tr = fn(&'static str, &'static str) -> &'static str;

// Each click gets a new Wasm instance. Carry drafts and the return page only
// for the lifetime of this window, including when opening a card from search.
#[derive(Default, Serialize, Deserialize)]
struct Gallery {
    tab: usize,
    selected: Option<usize>,
    preview: bool,
    fields: BTreeMap<String, String>,
}

fn render(r: ViewRequest) -> ViewResponse {
    let tr: Tr = if r.chinese { |_, zh| zh } else { |en, _| en };
    let tabs = [
        ("cards", tr("Cards", "卡片"), "home"),
        ("layout", tr("Layout", "布局"), "category"),
        ("form", tr("Edit", "编辑"), "search"),
        ("video", tr("Image", "画面"), "frames"),
        ("clip", tr("Range", "区间"), "play"),
    ];
    let click = match &r.event {
        ViewEvent::Click { id } => id.as_str(),
        _ => "",
    };
    let mut gallery = serde_json::from_str::<Gallery>(&r.state).unwrap_or_default();
    gallery.fields.extend(r.fields);
    if let Some(tab) = tabs.iter().position(|t| t.0 == click) {
        gallery.tab = tab;
        gallery.selected = None;
    } else {
        match click {
            "clear" => {
                gallery.fields.remove("q");
            }
            "reset" => gallery
                .fields
                .retain(|key, _| !PICTURE_FIELDS.contains(&key.as_str())),
            "back" => gallery.selected = None,
            "info" => gallery.preview = false,
            "preview" => gallery.preview = true,
            _ => {
                if let Some((action @ ("open" | "play"), number)) = click.split_once('-')
                    && let Ok(i) = number.parse::<usize>()
                    && i < cards::TITLES.len()
                {
                    gallery.selected = Some(i);
                    gallery.preview = action == "play";
                }
            }
        }
    }
    let mut out = ViewResponse::default();
    if let Some(i) = gallery.selected.filter(|&i| i < cards::TITLES.len()) {
        cards::detail(&mut out, tr, i, gallery.preview);
    } else {
        gallery.tab = gallery.tab.min(tabs.len() - 1);
        let page = tabs[gallery.tab].0;
        out.components.push(C::IconTabs {
            items: tabs
                .iter()
                .map(|&(id, label, icon)| ViewTab {
                    id: id.into(),
                    label: label.into(),
                    icon: icon.into(),
                })
                .collect(),
            active: gallery.tab,
        });
        if page != "layout" {
            out.components.push(C::FormScope { id: page.into() });
        }
        match page {
            "cards" => cards::shelves(&mut out, tr),
            "layout" => gallery.layouts(&mut out, tr),
            "form" => gallery.form(&mut out, tr, click),
            "video" => gallery.picture(&mut out, tr),
            _ => gallery.range(&mut out, tr, click),
        }
    }
    out.state = serde_json::to_string(&gallery).unwrap_or_default();
    out
}

const PICTURE_FIELDS: &[&str] = &["on", "factor", "count", "tint", "device", "profile"];

impl Gallery {
    fn form(&self, out: &mut ViewResponse, tr: Tr, click: &str) {
        let query = self.fields.get("q").cloned().unwrap_or_default();
        out.components.push(C::Search {
            id: "q".into(),
            label: tr("Search sample titles", "搜索示例影片").into(),
            value: query.clone(),
            submit: "find".into(),
            clear: Some("clear".into()),
        });
        if !query.trim().is_empty() {
            cards::results(out, tr, query.trim());
        } else if click == "find" {
            out.label(tr("Enter part of a title", "请输入部分片名"));
        }
        let note = self
            .fields
            .get("note")
            .cloned()
            .unwrap_or_else(|| tr("First line\nSecond line", "第一段\n第二段").into());
        if click == "apply" {
            if note.trim().is_empty() {
                out.components.push(C::FieldError {
                    field: "note".into(),
                    message: tr("Enter a description", "请填写简介").into(),
                });
            } else {
                out.label(tr("Description validated", "简介校验通过"));
            }
        }
        out.components.push(C::TextArea {
            id: "note".into(),
            label: tr("Description", "简介").into(),
            value: note,
        });
        out.components.push(C::ActionBar {
            items: vec![
                action("apply", tr("Check", "检查")),
                ViewAction {
                    id: "save".into(),
                    label: tr("Save", "保存").into(),
                    primary: false,
                    disabled_reason: Some(
                        tr("Offline demo · no storage", "离线示例不写入磁盘").into(),
                    ),
                },
            ],
        });
    }

    fn control(&self, out: &mut ViewResponse, id: &str, label: &str, widget: Widget) {
        let mut c = Control {
            id: id.into(),
            label: label.into(),
            widget,
            tooltip: String::new(),
        };
        if let Some(value) = self.fields.get(id) {
            c.set_value(value);
        }
        out.components.push(C::Control(c));
    }

    fn picture(&self, out: &mut ViewResponse, tr: Tr) {
        let mut control = |id, label, widget| self.control(out, id, label, widget);
        control(
            "basic",
            tr("Local preview", "仅在展厅内预览"),
            Widget::Group,
        );
        control("on", tr("Enable", "启用"), Widget::Switch { checked: true });
        control(
            "factor",
            tr("Amount", "强度"),
            Widget::Slider {
                min: 0,
                max: 100,
                value: 70,
                step: 1,
            },
        );
        control(
            "profile",
            tr("Profile", "预设"),
            Widget::Select {
                index: 0,
                options: (1..=12)
                    .map(|n| format!("{} {n}", tr("Profile", "预设")))
                    .collect(),
            },
        );
        control(
            "advanced",
            tr("Advanced", "高级选项"),
            Widget::Collapsible { expanded: true },
        );
        control(
            "device",
            tr("Device", "设备"),
            Widget::DevicePicker { index: 0 },
        );
        control(
            "count",
            tr("Frames", "帧数"),
            Widget::NumberInput {
                min: 1,
                max: 24,
                value: 3,
                step: 1,
            },
        );
        control(
            "tint",
            tr("Tint", "颜色"),
            Widget::ColorPicker { rgb: 0xcaa05d },
        );
        control("output", tr("Result", "效果预览"), Widget::Group);
        let enabled = self.fields.get("on").is_none_or(|v| v != "false");
        let amount = self
            .fields
            .get("factor")
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|&v| v <= 100)
            .unwrap_or(70);
        control(
            "status",
            tr("State", "状态"),
            Widget::Status {
                text: if enabled {
                    tr("Enabled", "已启用")
                } else {
                    tr("Disabled", "已关闭")
                }
                .into(),
            },
        );
        control(
            "task",
            tr("Effective amount", "实际强度"),
            Widget::Progress {
                percent: if enabled { amount } else { 0 },
            },
        );
        out.button("reset", tr("Reset picture controls", "重置画面控件"), false);
    }

    fn range(&self, out: &mut ViewResponse, tr: Tr, click: &str) {
        let get = |id: &str, default: &str| {
            self.fields
                .get(id)
                .cloned()
                .unwrap_or_else(|| default.into())
        };
        let start = get("start", "00:00:01.000");
        let end = get("end", "00:00:06.000");
        let duration_ms = 10_000;
        let minimum_ms = 100;
        out.input("start", tr("From", "起点"), start.clone());
        out.input("end", tr("To", "终点"), end.clone());
        out.components.push(C::TimeRange {
            start: "start".into(),
            end: "end".into(),
            submit: "apply".into(),
            duration_ms,
            minimum_ms,
        });
        if click == "apply" {
            match validate_time_range(&start, &end, duration_ms, minimum_ms) {
                Ok((a, b)) => out.label(format!("{} {} ms", tr("Clip length", "片段时长"), b - a)),
                Err(_) => out.label(tr("Invalid range", "区间无效")),
            }
        }
        out.components.push(C::ActionBar {
            items: vec![action("apply", tr("Check range", "检查区间"))],
        });
    }
}

fn action(id: &str, label: &str) -> ViewAction {
    ViewAction {
        id: id.into(),
        label: label.into(),
        primary: true,
        disabled_reason: None,
    }
}

export_plugin!(invoke);
export_view!(render);
