//! Count file types in memory. Neither paths nor file contents are persisted.
use openplayer_plugin_sdk::{
    PlaybackContext, ViewEvent, ViewRequest, ViewResponse, export_plugin, export_view,
};
use std::collections::BTreeMap;

fn invoke(action: u32, _: PlaybackContext) -> Option<u32> {
    (action == 0).then_some(action)
}

fn render(input: ViewRequest) -> ViewResponse {
    let mut view = ViewResponse::default();
    if let ViewEvent::MediaSelection { selection } = input.event {
        let mut counts = BTreeMap::new();
        for path in selection.paths {
            let ext = path
                .rsplit(['/', '\\'])
                .next()
                .and_then(|file| file.rsplit_once('.'))
                .map(|(_, ext)| ext)
                .filter(|ext| {
                    (1..=12).contains(&ext.len()) && ext.bytes().all(|c| c.is_ascii_alphanumeric())
                })
                .unwrap_or("…");
            *counts.entry(ext.to_ascii_uppercase()).or_insert(0usize) += 1;
        }
        for (ext, count) in counts {
            view.label(format!("{ext} × {count}"));
        }
    } else {
        view.label(if input.chinese {
            "请在媒体浏览器或播放列表中右键选择文件。"
        } else {
            "Right-click files in the media browser or playlist."
        });
    }
    view
}

export_plugin!(invoke);
export_view!(render);
