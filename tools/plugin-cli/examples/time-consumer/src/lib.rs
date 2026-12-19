//! Enter a millisecond count. No playback or storage permissions are needed.
use openplayer_plugin_sdk::{
    CapabilityRequest, PlaybackContext, ViewCommand, ViewEvent, ViewRequest, ViewResponse,
    export_plugin, export_view,
};
use serde_json::{Value, json};

fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}

fn render(request: ViewRequest) -> ViewResponse {
    let mut view = ViewResponse::default();
    let zh = request.chinese;
    let input = request
        .fields
        .get("milliseconds")
        .map_or("83000", String::as_str);
    view.input(
        "milliseconds",
        if zh { "毫秒" } else { "Milliseconds" },
        input,
    );
    view.button("format", if zh { "换算" } else { "Convert" }, true);
    match request.event {
        ViewEvent::Click { id } if id == "format" => {
            if let Ok(ms) = input.parse::<u64>() {
                view.command = Some(ViewCommand::CallCapability {
                    request: CapabilityRequest {
                        capability: "example.time.format".into(),
                        provider: None,
                        input: json!({ "milliseconds": ms }),
                    },
                });
            } else {
                view.label(if zh {
                    "请输入非负整数"
                } else {
                    "Enter a nonnegative integer."
                });
            }
        }
        ViewEvent::Completed { text } => {
            if let Ok(output) = serde_json::from_str::<Value>(&text)
                && let Some(time) = output["time"].as_str()
                && time.len() <= 24
                && time.bytes().all(|b| b.is_ascii_digit() || b == b':')
            {
                view.label(time);
            } else {
                view.label(if zh {
                    "无法读取结果"
                } else {
                    "Invalid result."
                });
            }
        }
        ViewEvent::Cancelled => view.label(if zh { "已取消" } else { "Cancelled" }),
        ViewEvent::Failed => view.label(if zh {
            "请检查时间格式化服务"
        } else {
            "Check the Time formatter plugin."
        }),
        _ => view.label(if zh {
            "需要启用时间格式化服务"
        } else {
            "Enable the Time formatter plugin to convert."
        }),
    }
    view
}
export_plugin!(invoke);
export_view!(render);

#[test]
fn click_calls_provider_and_completion_only_renders() {
    assert!(render(ViewRequest::default()).command.is_none());
    let call = render(ViewRequest {
        event: ViewEvent::Click {
            id: "format".into(),
        },
        ..Default::default()
    });
    let Some(ViewCommand::CallCapability { request }) = call.command else {
        panic!("missing call")
    };
    assert_eq!(request.input, json!({"milliseconds":83000}));
    let result = render(ViewRequest {
        event: ViewEvent::Completed {
            text: json!({"time":"01:23"}).to_string(),
        },
        ..Default::default()
    });
    assert!(result.command.is_none());
    assert!(
        matches!(result.components.last(), Some(openplayer_plugin_sdk::Component::Label { text }) if text == "01:23")
    );
}
