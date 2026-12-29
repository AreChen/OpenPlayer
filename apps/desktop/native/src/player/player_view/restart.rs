use super::*;
use crate::player::controller::ResumePlayback;
use openplayer_isolation::{AccessMode, access_mode};
use std::{
    io::Write,
    process::{ChildStdin, Command, Stdio},
};

#[derive(Default)]
pub(super) struct Restart {
    pending: bool,
    // Hold EOF until this window and its controller are gone. The replacement
    // process cannot start playback while the old process is still playing.
    handoff: Option<ChildStdin>,
}

fn prepare(session: Option<ResumePlayback>, adapter: Option<u32>) -> anyhow::Result<ChildStdin> {
    let executable = std::env::current_exe()?;
    // The AppImage's private mount disappears when the original process exits.
    #[cfg(target_os = "linux")]
    let executable = if std::env::var_os("APPIMAGE").is_some()
        && let Some(crate::unix_package::InstalledPackage::AppImage { path, .. }) =
            crate::unix_package::InstalledPackage::detect()
    {
        path
    } else {
        executable
    };
    let mut command = Command::new(executable);
    command.arg("--resume-local-session").stdin(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    if let Some(adapter) = adapter {
        command.arg("--adapter").arg(adapter.to_string());
    }
    let mut child = command.spawn()?;
    let mut pipe = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("No playback handoff pipe"))?;
    ResumePlayback::send(session, &mut pipe)?;
    Ok(pipe)
}

impl PlayerView {
    fn busy_for_access_restart(&self) -> bool {
        self.controller.recording()
            || self.controller.recording_finalizing()
            || self.exports_block_close()
            || self.plugins.busy
            || matches!(
                self.update_status,
                UpdateStatus::Downloading(_) | UpdateStatus::Installing
            )
    }

    pub(in crate::player) fn restart_for_access(&mut self, cx: &mut Context<Self>) {
        if self.access_restart.pending || access_mode() == AccessMode::FullAccess {
            return;
        }
        self.access_restart.pending = true;
        cx.spawn(async move |owner, cx| {
            loop {
                let Ok(next) = owner.update(cx, |v, _| {
                    if !v.controller.media_access.full_requested() {
                        v.access_restart.pending = false;
                    }
                    if !v.access_restart.pending {
                        return None;
                    }
                    Some((!v.busy_for_access_restart()).then(|| {
                        (
                            v.controller.restart_snapshot(),
                            v.video_adapter,
                            v.controller.media_generation(),
                            v.controller.control_blocked(),
                        )
                    }))
                }) else {
                    return;
                };
                let Some(next) = next else { return };
                if let Some((session, adapter, generation, private)) = next {
                    // Never spawn a process or write a large pipe while GPUI
                    // holds a mutable borrow of the window.
                    let ready = cx
                        .background_executor()
                        .spawn(async move { prepare(session, adapter) })
                        .await;
                    let _ = owner.update(cx, |v, cx| {
                        v.access_restart.pending = false;
                        if !v.controller.media_access.full_requested() {
                            return;
                        }
                        if v.busy_for_access_restart()
                            || generation != v.controller.media_generation()
                            || private != v.controller.control_blocked()
                        {
                            v.restart_for_access(cx);
                            return;
                        }
                        let committed = ready.and_then(|mut pipe| {
                            v.controller.flush_for_restart();
                            pipe.write_all(b"\n")?;
                            Ok(pipe)
                        });
                        match committed {
                            Ok(pipe) => {
                                v.access_restart.handoff = Some(pipe);
                                cx.quit();
                            }
                            Err(error) => {
                                eprintln!("OpenPlayer restart: {error:#}");
                                v.controller.media_access.restart_failed = true;
                                v.preferences.invalidate();
                                cx.notify();
                            }
                        }
                    });
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
        })
        .detach();
    }
}
