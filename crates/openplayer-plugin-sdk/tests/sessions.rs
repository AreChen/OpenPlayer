#![cfg(feature = "manifest")]
use openplayer_plugin_sdk::{
    MAX_VIDEO_SESSIONS, Permission::*, PlaybackContext, SessionCommand as Cmd,
    ViewCommand as Command, ViewEvent, ViewRequest, ViewResponse,
};
fn response(cmd: Command) -> ViewResponse {
    ViewResponse {
        command: Some(cmd),
        ..Default::default()
    }
}
fn click() -> ViewRequest {
    ViewRequest {
        event: ViewEvent::Click { id: "go".into() },
        playback: Some(PlaybackContext {
            loaded: true,
            duration_ms: 5000,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn sessions_require_consent_and_only_layout_can_initialize() {
    let layout = response(Command::Sessions {
        command: Cmd::Layout { columns: 4 },
    });
    let open = ViewRequest::default();
    assert!(layout.validate(&open, &[VideoSessions]).is_ok());
    assert!(layout.validate(&open, &[NativeView]).is_err());
    let add = response(Command::Sessions {
        command: Cmd::Add {
            urls: vec!["rtsp://camera/live".into()],
        },
    });
    assert!(add.validate(&open, &[VideoSessions, OpenStream]).is_err());
    assert!(add.validate(&click(), &[VideoSessions]).is_err());
    assert!(add.validate(&click(), &[OpenStream]).is_err());
    assert!(add.validate(&click(), &[OpenStream, VideoSessions]).is_ok());
    let serial = serde_json::to_string(&add).unwrap();
    let roundtrip: ViewResponse = serde_json::from_str(&serial).unwrap();
    assert!(
        roundtrip
            .validate(&click(), &[OpenStream, VideoSessions])
            .is_ok()
    );
}

#[test]
fn streams_are_bounded_and_cannot_bypass_local_picker() {
    for bad in [
        "C:\\video.mp4",
        "file:///etc/passwd",
        "http:///tmp/x",
        "rtmp://",
        "https://example.com/a\nb",
        "lavfi://testsrc",
        "edl://file",
    ] {
        assert!(
            Cmd::Add {
                urls: vec![bad.to_string()]
            }
            .validate()
            .is_err()
        );
    }
    for url in [
        "https://example.com/index.m3u8",
        "rtmp://host/channel",
        "rtsp://host/live",
    ] {
        assert!(
            Cmd::Add {
                urls: vec![url.into(); MAX_VIDEO_SESSIONS]
            }
            .validate()
            .is_ok()
        );
        assert!(
            Cmd::Add {
                urls: vec![url.into(); MAX_VIDEO_SESSIONS + 1]
            }
            .validate()
            .is_err()
        );
    }
    assert!(Cmd::Layout { columns: 5 }.validate().is_err());
}

#[test]
fn transcript_and_seek_have_distinct_permissions() {
    let transcript = response(Command::Transcript);
    assert!(transcript.validate(&click(), &[PlaybackRead]).is_err());
    assert!(transcript.validate(&click(), &[SubtitleRead]).is_ok());
    let seek = response(Command::Seek { milliseconds: 3500 });
    assert!(seek.validate(&click(), &[PlaybackRead]).is_err());
    assert!(
        seek.validate(&click(), &[PlaybackRead, PlaybackSeek])
            .is_ok()
    );
    assert!(
        response(Command::Seek { milliseconds: 5001 })
            .validate(&click(), &[PlaybackRead, PlaybackSeek])
            .is_err()
    );
}

#[test]
fn tabs_text_and_layout_are_bounded() {
    use openplayer_plugin_sdk::Component;
    let mut ui = response(Command::Sessions {
        command: Cmd::Configure {
            columns: 2,
            gapless: true,
            statistics: true,
            subscribe: true,
        },
    });
    let req = ViewRequest::default();
    ui.components.push(Component::Tabs {
        items: vec![
            ("sources".into(), "Sources".into()),
            ("layout".into(), "Layout".into()),
        ],
        active: 0,
    });
    ui.components.push(Component::TextBlock {
        id: "help".into(),
        text: "One\nTwo".into(),
    });
    assert!(ui.validate(&req, &[VideoSessions]).is_ok());
    assert!(ui.validate(&req, &[]).is_err());
    ui.button("sources", "collision", false);
    assert!(ui.validate(&req, &[VideoSessions]).is_err());
    ui.components.pop();
    if let Component::Tabs { active, .. } = &mut ui.components[0] {
        *active = 2;
    }
    assert!(ui.validate(&req, &[VideoSessions]).is_err());
    assert!(
        Cmd::Configure {
            columns: 7,
            gapless: false,
            statistics: false,
            subscribe: false
        }
        .validate()
        .is_err()
    );
}

#[test]
fn session_row_requires_session_permission() {
    let mut ui = ViewResponse::default();
    ui.components
        .push(openplayer_plugin_sdk::Component::SessionRow {
            id: "item".into(),
            session: 1,
            detail: "Live".into(),
        });
    assert!(ui.validate(&click(), &[]).is_err());
    assert!(ui.validate(&click(), &[VideoSessions]).is_ok());
}
