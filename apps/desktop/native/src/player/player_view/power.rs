//! gpui protects the system against idle sleep. Videos additionally need a display request.
use gpui::{ActivityGuard, App, Task};

use super::PlayerView;

const REASON: &str = "OpenPlayer media playback";

#[derive(Default)]
pub(super) struct PlaybackPower {
    // The task owns its result until dropped, including when the platform returns Task::ready.
    system: Option<Task<anyhow::Result<ActivityGuard>>>,
    display: Option<Task<anyhow::Result<ActivityGuard>>>,
}

impl PlayerView {
    pub(super) fn sync_playback_power(&mut self, cx: &App) {
        let active = self.ui.loaded && self.ui.advancing;
        let video = (active && !self.ui.audio_only) || self.wall_playing();
        self.power.update(active || video, video, cx);
    }
}

impl PlaybackPower {
    fn update(&mut self, active: bool, video: bool, cx: &App) {
        if !video {
            self.display = None;
        }
        if !active {
            self.system = None;
            return;
        }
        self.system
            .get_or_insert_with(|| cx.prevent_idle_sleep(REASON));
        if video {
            self.display.get_or_insert_with(|| display_request(cx));
        }
    }
}

#[cfg(windows)]
fn display_request(_: &App) -> Task<anyhow::Result<ActivityGuard>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::{
        Win32::{
            Foundation::HANDLE,
            System::{
                Power::{
                    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired,
                    PowerSetRequest,
                },
                SystemServices::POWER_REQUEST_CONTEXT_VERSION,
                Threading::{
                    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
                },
            },
        },
        core::PWSTR,
    };
    Task::ready((|| {
        let mut reason = "OpenPlayer video playback"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: PWSTR(reason.as_mut_ptr()),
            },
        };
        // Each player owns a distinct request, independent of thread or window focus.
        let raw = unsafe { PowerCreateRequest(&context)? };
        let handle = unsafe { OwnedHandle::from_raw_handle(raw.0) };
        unsafe { PowerSetRequest(raw, PowerRequestDisplayRequired)? };
        Ok(ActivityGuard::new(move || {
            let _ = unsafe {
                PowerClearRequest(HANDLE(handle.as_raw_handle()), PowerRequestDisplayRequired)
            };
            drop(handle);
            drop(reason);
        }))
    })())
}

#[cfg(target_os = "macos")]
fn display_request(_: &App) -> Task<anyhow::Result<ActivityGuard>> {
    Task::ready(Ok(gpui_apple::AppleActivity::begin(
        REASON,
        objc2_foundation::NSActivityOptions::IdleDisplaySleepDisabled,
    )))
}

#[cfg(target_os = "linux")]
fn display_request(cx: &App) -> Task<anyhow::Result<ActivityGuard>> {
    use ashpd::desktop::inhibit::{InhibitFlags, InhibitOptions, InhibitProxy};
    let executor = cx.background_executor().clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    // Finish an outstanding portal request even if the user has already paused.
    // A dropped receiver immediately drops the late guard and closes the request.
    cx.background_executor()
        .spawn(async move {
            let result = async {
                let proxy = InhibitProxy::new().await?;
                let request = proxy
                    .inhibit(
                        None,
                        InhibitFlags::IDLE,
                        InhibitOptions::default().set_reason(REASON),
                    )
                    .await?;
                request.response()?;
                Ok(ActivityGuard::new(move || {
                    executor
                        .spawn(async move {
                            let _ = request.close().await;
                        })
                        .detach();
                }))
            }
            .await;
            let _ = tx.send(result);
        })
        .detach();
    cx.background_executor().spawn(async move { rx.await? })
}
