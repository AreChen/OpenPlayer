//! A local, click-only playback probe. No paths, timers or AI integration.
use openplayer_plugin_sdk::{
    PlaybackContext, PlaybackDiagnostics, ViewCommand, ViewEvent, ViewRequest, ViewResponse,
    export_plugin, export_view,
};

fn invoke(action: u32, _: PlaybackContext) -> Option<u32> {
    (action == 0).then_some(action)
}

fn render(input: ViewRequest) -> ViewResponse {
    let mut view = ViewResponse::default();
    let (refresh, waiting) = match input.locale.as_deref().unwrap_or("en-US") {
        "zh-CN" => ("读取帧率", "等待采样"),
        "zh-Hant" => ("讀取幀率", "等待取樣"),
        "de-DE" => ("Bildrate abrufen", "Messung läuft"),
        "es-ES" => ("Consultar FPS", "Midiendo"),
        "pt-BR" => ("Ver FPS", "Medindo"),
        "fr-FR" => ("Lire la cadence", "Mesure en cours"),
        "ko-KR" => ("프레임 속도 확인", "측정 중"),
        "ja-JP" => ("フレームレートを確認", "計測中"),
        _ => ("Check frame rate", "Waiting for a sample"),
    };
    view.button("sample", refresh, true);
    match input.event {
        ViewEvent::Click { id } if id == "sample" => {
            view.command = Some(ViewCommand::ReadDiagnostics {});
        }
        ViewEvent::Completed { text } => match serde_json::from_str::<PlaybackDiagnostics>(&text) {
            Ok(PlaybackDiagnostics {
                sampling: false,
                submissions: Some(s),
                ..
            }) => {
                view.label(format!(
                    "{:.2} fps · P95 {:.2} ms · P99 {:.2} ms",
                    s.fps, s.p95_ms, s.p99_ms
                ));
            }
            Ok(_) => view.label(waiting),
            Err(_) => view.label("—"),
        },
        ViewEvent::Failed | ViewEvent::Cancelled => view.label("—"),
        _ => {}
    }
    view
}

export_plugin!(invoke);
export_view!(render);
