use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::Context;

use super::PlayerView;
use crate::player::updates::{self, DownloadProgress, SmokeAction, UpdateStatus};

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);

impl PlayerView {
    pub(super) fn start_update_checks(&mut self, cx: &mut Context<Self>) {
        if !crate::distribution::current().direct() {
            if let Some(smoke) = &self.update_smoke {
                smoke.record("managed");
            }
            return;
        }
        if let Some(smoke) = &self.update_smoke {
            smoke.record(&format!("started:{}", env!("CARGO_PKG_VERSION")));
            if !smoke.wait_for_playback && smoke.action != SmokeAction::Playback {
                self.check_for_updates(cx);
            }
            return;
        }
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let mut delay = FIRST_CHECK_DELAY;
            loop {
                executor.timer(delay).await;
                if view.update(cx, PlayerView::check_for_updates).is_err() {
                    break;
                }
                delay = CHECK_INTERVAL;
            }
        })
        .detach();
    }

    pub(super) fn report_smoke_playback(&mut self, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if !self.smoke_presented
            && self.ui.advancing
            && self.ui.position > 0.1
            && let Some(smoke) = &self.update_smoke
            && self
                .renderer
                .as_ref()
                .and_then(|renderer| renderer.frame())
                .is_some()
        {
            smoke.record("presented");
            self.smoke_presented = true;
        }
        let Some(smoke) = self.update_smoke.as_ref().filter(|_| !self.smoke_playing) else {
            return;
        };
        if self.ui.advancing && self.ui.position > 0.1 {
            self.smoke_playing = true;
            smoke.record("playing");
            if smoke.action != SmokeAction::Playback && smoke.wait_for_playback {
                self.check_for_updates(cx);
            }
        } else if let Some(error) = &self.ui.error {
            smoke.record(&format!("error:{error}"));
            self.smoke_playing = true;
        }
    }

    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if !self.update_status.can_check() {
            return;
        }
        self.major_upgrade = None;
        self.update_status = UpdateStatus::Checking;
        cx.notify();
        let check = cx.background_executor().spawn(async { updates::check() });
        cx.spawn(async move |view, cx| {
            let result = check.await;
            let _ = view.update(cx, |view, cx| {
                let smoke = view.update_smoke.as_ref();
                view.update_status = match result.map(|offers| {
                    view.major_upgrade = offers.upgrade;
                    offers.regular
                }) {
                    Ok(Some(update)) => {
                        if let Some(smoke) = smoke {
                            smoke.record(&format!("available:{}", update.version));
                        }
                        UpdateStatus::Available(update, None)
                    }
                    Ok(None) => {
                        if let Some(smoke) = smoke {
                            smoke.record("current");
                        }
                        UpdateStatus::Current
                    }
                    Err(error) => {
                        if let Some(smoke) = smoke {
                            smoke.record(&format!("error:{error:#}"));
                        }
                        UpdateStatus::Failed(format!("{error:#}"))
                    }
                };
                if smoke.is_some_and(|smoke| smoke.action != SmokeAction::Playback) {
                    view.download_update(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn download_update(&mut self, cx: &mut Context<Self>) {
        if !crate::distribution::current().direct() {
            return;
        }
        let UpdateStatus::Available(update, _) = &self.update_status else {
            return;
        };
        let update = update.clone();
        let mut progress = DownloadProgress::new(update.size_bytes());
        progress.sample(0, Instant::now());
        self.update_status = UpdateStatus::Downloading(progress);
        cx.notify();
        // Sample once per UI tick instead of queuing a redraw per network read.
        let received = Arc::new(AtomicU64::new(0));
        let counter = Arc::downgrade(&received);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            loop {
                executor.timer(Duration::from_millis(200)).await;
                let Some(bytes) = counter.upgrade() else {
                    break;
                };
                if view
                    .update(cx, |view, cx| {
                        if let UpdateStatus::Downloading(progress) = &mut view.update_status {
                            progress.sample(bytes.load(Ordering::Relaxed), Instant::now());
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let download = cx.background_executor().spawn(async move {
            let result = updates::download(&update, |n| received.store(n, Ordering::Relaxed));
            (update, result)
        });
        cx.spawn(async move |view, cx| {
            let (update, result) = download.await;
            let _ = view.update(cx, |view, cx| {
                #[cfg(windows)]
                if result.is_err()
                    && let Some(full) = update.full_package()
                {
                    view.update_status = UpdateStatus::Available(full, None);
                    view.download_update(cx);
                    return;
                }
                let smoke = view.update_smoke.as_ref();
                view.update_status = match result {
                    Ok(installer) => {
                        if let Some(smoke) = smoke {
                            smoke.record(&format!("verified:{}", update.version));
                        }
                        UpdateStatus::Ready(update.version, installer, None)
                    }
                    Err(error) => {
                        if let Some(smoke) = smoke {
                            smoke.record(&format!("error:{error:#}"));
                        }
                        UpdateStatus::Available(update, Some(format!("{error:#}")))
                    }
                };
                if smoke.is_none_or(|smoke| {
                    matches!(
                        smoke.action,
                        SmokeAction::Install | SmokeAction::InstallSilent
                    )
                }) {
                    view.install_update(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
        if !crate::distribution::current().direct()
            || !matches!(self.update_status, UpdateStatus::Ready(..))
        {
            return;
        }
        let UpdateStatus::Ready(version, installer, _) =
            mem::replace(&mut self.update_status, UpdateStatus::Installing)
        else {
            unreachable!();
        };
        cx.notify();
        let smoke = self.update_smoke.clone();
        let install = cx.background_executor().spawn(async move {
            let result = updates::install(&installer, &version, smoke.as_ref());
            (version, installer, result)
        });
        cx.spawn(async move |view, cx| {
            let (version, installer, result) = install.await;
            let _ = view.update(cx, |view, cx| {
                view.update_status = match result {
                    #[cfg(windows)]
                    Ok(updates::InstallResult::NeedsFull(full)) => {
                        let _ = installer.remove();
                        view.update_status = UpdateStatus::Available(full, None);
                        view.download_update(cx);
                        return;
                    }
                    #[cfg(windows)]
                    Ok(updates::InstallResult::Ready) => {
                        UpdateStatus::Ready(version, installer, None)
                    }
                    #[cfg(target_os = "macos")]
                    Ok(updates::InstallResult::Opened) => UpdateStatus::Opened(installer),
                    #[cfg(unix)]
                    Ok(updates::InstallResult::Installed(path)) => {
                        let _ = installer.remove();
                        if view.update_smoke.is_none() {
                            cx.set_restart_path(path.clone());
                            cx.restart();
                        }
                        UpdateStatus::Installed(path)
                    }
                    Err(error) => {
                        if let Some(smoke) = &view.update_smoke {
                            smoke.record(&format!("error:{error:#}"));
                        }
                        UpdateStatus::Ready(version, installer, Some(format!("{error:#}")))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Drop for PlayerView {
    fn drop(&mut self) {
        let installer = match mem::take(&mut self.update_status) {
            UpdateStatus::Ready(_, installer, _) => installer,
            #[cfg(target_os = "macos")]
            UpdateStatus::Opened(installer) => installer,
            _ => return,
        };
        if let Err(error) = installer.remove() {
            eprintln!("OpenPlayer update cleanup: {error:#}");
        }
    }
}
