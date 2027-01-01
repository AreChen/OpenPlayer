use super::{
    Controller,
    preferences::{ACCESS_NOTICE, MEDIA_ACCESS},
};
use anyhow::Result;
use openplayer_isolation::{AccessMode, access_mode, configure_access};
use std::collections::BTreeMap;

// An unrecognized or missing preference always selects the sandbox. Version
// the acknowledgement independently so reading a notice cannot grant access.
const ACCEPTED: &str = "full-access-v1";
const SEEN: &str = "1";

#[derive(Default)]
pub(in crate::player) struct MediaAccess {
    next: AccessMode,
    blocked: bool,
    pub(in crate::player) notice: bool,
    pub(in crate::player) save_failed: bool,
    pub(in crate::player) restart_failed: bool,
}

impl MediaAccess {
    pub(super) fn restore(&mut self, stored: &BTreeMap<&str, String>) {
        self.next = if !crate::distribution::current().requires_media_sandbox()
            && stored.get(MEDIA_ACCESS).is_some_and(|s| s == ACCEPTED)
        {
            AccessMode::FullAccess
        } else {
            AccessMode::Sandbox
        };
        self.notice = !self.full_requested() && stored.get(ACCESS_NOTICE).is_none_or(|s| s != SEEN);
    }

    pub(in crate::player) fn full_requested(&self) -> bool {
        self.next == AccessMode::FullAccess
    }

    pub(in crate::player) fn status(&self) -> Option<&'static str> {
        if self.save_failed {
            return Some("settings.access.saveFailed");
        }
        if self.restart_failed {
            return Some("settings.access.restartFailed");
        }
        self.mode_status(access_mode())
    }

    fn mode_status(&self, active: AccessMode) -> Option<&'static str> {
        use AccessMode::*;
        match (active, self.next) {
            (Sandbox, FullAccess) if self.blocked => Some("settings.access.blocked"),
            (Sandbox, FullAccess) => Some("settings.access.sandboxActive"),
            (FullAccess, Sandbox) => Some("settings.access.fullActive"),
            (FullAccess, FullAccess) => Some("settings.access.fullWarning"),
            (Sandbox, Sandbox) => None,
        }
    }
}

impl Controller {
    pub(in crate::player) fn configure_media_access(&mut self) -> Result<()> {
        if let Err(error) = configure_access(self.media_access.next) {
            // A refusal may only leave us running with the stricter policy.
            configure_access(AccessMode::Sandbox)?;
            eprintln!("OpenPlayer media access: {error:#}");
            self.media_access.blocked = true;
            self.media_access.notice = true;
        } else if self.media_access.full_requested() {
            eprintln!("OpenPlayer media access: full access enabled for local media workers");
        }
        Ok(())
    }

    pub(in crate::player) fn dismiss_access_notice(&mut self) {
        self.media_access.notice = false;
        if !self.media_access.blocked {
            self.preferences.set(ACCESS_NOTICE, Some(SEEN.to_owned()));
            self.schedule_settings();
        }
    }

    /// Called exclusively from native settings. Never forward a string command
    /// from an extension, the CLI or MCP into this consent path.
    pub(in crate::player) fn save_media_access(&mut self, mode: AccessMode) -> bool {
        let value = (mode == AccessMode::FullAccess).then(|| ACCEPTED.to_owned());
        if let Err(error) = self.preferences.commit_access(value) {
            self.media_access.save_failed = true;
            eprintln!("OpenPlayer media access preference: {error:#}");
            return false;
        }
        self.media_access.next = mode;
        self.media_access.blocked = false;
        self.media_access.save_failed = false;
        self.media_access.restart_failed = false;
        self.dismiss_access_notice();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_access_requires_explicit_consent_even_after_notice() {
        for value in ["", "1", "true", "full", "full-access-v2", "full-access-v1 "] {
            let mut state = MediaAccess::default();
            state.restore(&BTreeMap::from([
                (MEDIA_ACCESS, value.to_owned()),
                (ACCESS_NOTICE, SEEN.to_owned()),
            ]));
            assert!(!state.full_requested());
            assert!(!state.notice);
        }
        let mut state = MediaAccess::default();
        state.restore(&BTreeMap::new());
        assert!(!state.full_requested());
        assert!(state.notice);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn copied_windows_profile_does_not_grant_linux_access() {
        let mut state = MediaAccess::default();
        state.restore(&BTreeMap::from([
            ("windowsMediaAccess", ACCEPTED.into()),
            ("windowsSandboxNotice", SEEN.into()),
        ]));
        assert!(!state.full_requested());
        assert!(state.notice);
    }

    #[test]
    fn media_access_failed_write_never_queues_consent() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut c = Controller::with_storage(directory.path().into(), vec![]);
        // Point at a directory so the immediate database transaction fails.
        c.preferences = super::super::preferences::Preferences::new(directory.path().into());
        assert!(!c.save_media_access(AccessMode::FullAccess));
        assert!(!c.media_access.full_requested());
        assert!(!c.preferences.pending.contains_key(MEDIA_ACCESS));
        assert_eq!(c.media_access.status(), Some("settings.access.saveFailed"));
        Ok(())
    }

    #[test]
    fn media_access_round_trips_and_reports_the_running_policy() -> Result<()> {
        use AccessMode::*;
        let directory = tempfile::tempdir()?;
        let open = || Controller::with_storage(directory.path().into(), vec![]);
        let mut c = open();
        c.dismiss_access_notice();
        c.preferences.flush()?;
        assert!(!open().media_access.notice);
        assert!(!open().media_access.full_requested());
        assert!(c.save_media_access(FullAccess));
        let mut saved = open();
        let mode = &mut saved.media_access;
        assert!(mode.full_requested());
        assert_eq!(
            mode.mode_status(Sandbox),
            Some("settings.access.sandboxActive")
        );
        assert_eq!(
            mode.mode_status(FullAccess),
            Some("settings.access.fullWarning")
        );
        mode.blocked = true;
        assert_eq!(mode.mode_status(Sandbox), Some("settings.access.blocked"));
        assert!(saved.save_media_access(Sandbox));
        assert_eq!(
            saved.media_access.mode_status(FullAccess),
            Some("settings.access.fullActive")
        );
        assert_eq!(open().media_access.mode_status(Sandbox), None);
        Ok(())
    }
}
