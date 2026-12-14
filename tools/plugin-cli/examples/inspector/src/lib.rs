//! Read-only launch and playback example. Never persists a selection.
use openplayer_plugin_sdk::{
    PlaybackContext, ViewEvent, ViewRequest, ViewResponse, export_plugin, export_view,
};

fn invoke(index: u32, _: PlaybackContext) -> Option<u32> {
    (index == 0).then_some(0)
}
fn render(request: ViewRequest) -> ViewResponse {
    let zh = request.chinese;
    let state = match request.event {
        ViewEvent::BrowserOpen { path, folder } => {
            let kind = match (folder, zh) {
                (true, true) => "文件夹",
                (true, false) => "Folder",
                (false, true) => "媒体",
                (false, false) => "Media",
            };
            format!("{kind}\n{path}")
        }
        ViewEvent::Open => String::new(),
        _ => request.state,
    };
    let mut output = ViewResponse {
        state,
        ..Default::default()
    };
    if !output.state.is_empty() {
        let selection = output.state.clone();
        for line in selection.lines() {
            let text = line
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect::<String>();
            if !text.is_empty() {
                output.label(text);
            }
        }
    }
    let clock = request.playback.unwrap_or_default();
    if clock.loaded {
        let pos = clock.position_ms / 1000;
        let total = clock.duration_ms / 1000;
        output.label(format!(
            "{:02}:{:02} / {:02}:{:02}",
            pos / 60,
            pos % 60,
            total / 60,
            total % 60
        ));
    } else {
        output.label(if zh {
            "暂无播放"
        } else {
            "No media playing"
        });
    }
    output.button("refresh", if zh { "刷新" } else { "Refresh" }, true);
    output
}
export_plugin!(invoke);
export_view!(render);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_survives_refresh_without_being_saved() {
        let view = render(ViewRequest {
            event: ViewEvent::BrowserOpen {
                path: "C:/Sample/example.mov".into(),
                folder: false,
            },
            ..Default::default()
        });
        assert!(view.state.ends_with("example.mov"));
        assert!(view.save.is_none());
        let updated = render(ViewRequest {
            event: ViewEvent::Click {
                id: "refresh".into(),
            },
            state: view.state.clone(),
            ..Default::default()
        });
        assert_eq!(view.state, updated.state);
    }
}
