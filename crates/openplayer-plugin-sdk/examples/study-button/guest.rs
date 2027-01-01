//! A native-view button can request its own host operation without AI access.
use openplayer_plugin_sdk::{
    PlaybackContext, ToolRequest, ViewCommand, ViewEvent, ViewRequest, ViewResponse, export_plugin,
    export_view,
};
use serde_json::json;

fn invoke(action: u32, _: PlaybackContext) -> Option<u32> {
    // The guest must accept the declared action. Redirecting is not permitted.
    (action < 2).then_some(action)
}

fn render(request: ViewRequest) -> ViewResponse {
    let mut view = ViewResponse::default();
    let zh = request.chinese;
    view.button(
        "larger",
        if zh { "字幕 125%" } else { "Subtitles 125%" },
        true,
    );
    view.button(
        "normal",
        if zh { "字幕 100%" } else { "Subtitles 100%" },
        false,
    );
    match request.event {
        ViewEvent::Click { id } => {
            let scale = match id.as_str() {
                "larger" => 1.25,
                "normal" => 1.,
                _ => return view,
            };
            view.command = Some(ViewCommand::InvokeTool {
                request: ToolRequest {
                    tool: "study-size".into(),
                    input: json!({"scale": scale}),
                },
            });
        }
        ViewEvent::Completed { .. } => view.label(if zh {
            "已调整字幕大小"
        } else {
            "Subtitle size updated"
        }),
        ViewEvent::Cancelled => view.label(if zh { "已取消" } else { "Cancelled" }),
        ViewEvent::Failed => view.label(if zh {
            "无法调整字幕大小"
        } else {
            "Could not update subtitle size"
        }),
        _ => {}
    }
    view
}

export_plugin!(invoke);
export_view!(render);
