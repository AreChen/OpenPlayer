use super::*;
use crate::player::controller::preferences::LAST_QUEUE;

// Unlike the preferences export, this record contains local paths. Only
// request it on a direct, opted-in launch, never for a file association.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    playback: ResumePlayback,
    title: Option<String>,
    changed: bool,
}

impl Controller {
    // A completed or explicitly stopped playlist still belongs to the user.
    // Don't feed EOF back to mpv or start playback again on the next launch.
    fn startup_snapshot(&self) -> Option<ResumePlayback> {
        if self.control_blocked() || self.cleared_at == Some(self.ui.position) {
            return None;
        }
        if self.queue_stopped || (self.ui.loaded && self.session.ended()) {
            let entries = self.queue.entries();
            let selected = self.queue.selected()?;
            entries.get(selected)?;
            if entries.iter().any(|m| m.network || !local(&m.source)) {
                return None;
            }
            return Some(ResumePlayback {
                paths: entries.iter().map(|m| m.source.clone()).collect(),
                selected,
                paused: true,
                position: 0.,
                private: false,
            });
        }
        self.restart_snapshot()
            .filter(|s| self.ui.loaded && !s.private && s.paths.len() == self.queue.entries().len())
    }

    pub(in crate::player::controller) fn remember_last_queue(&mut self) {
        if !self.ui.restore_queue || self.control_blocked() || self.media_generation == 0 {
            return;
        }
        let value = self
            .startup_snapshot()
            .and_then(|playback| {
                serde_json::to_string(&Session {
                    playback,
                    title: self.named_queue.as_ref().map(|q| q.title.clone()),
                    changed: self
                        .named_queue
                        .as_ref()
                        .is_some_and(|q| q.baseline != self.ui.queue_ids),
                })
                .ok()
            })
            .filter(|s| s.len() <= 16 * LIMIT as usize);
        self.preferences.set(LAST_QUEUE, value);
    }

    pub(in crate::player) fn restore_last_queue(&mut self) -> Result<()> {
        if !self.ui.restore_queue || self.control_blocked() || self.current.is_some() {
            return Ok(());
        }
        let Some(raw) = self.preferences.last_queue()? else {
            return Ok(());
        };
        if raw.len() > 16 * LIMIT as usize {
            return Ok(());
        }
        let Session {
            playback,
            title,
            changed,
        } = serde_json::from_str(&raw)?;
        if playback.private
            || !playback.position.is_finite()
            || playback.position < 0.
            || !playback.paths.iter().all(|s| local(s))
            || !playback.paths.get(playback.selected).is_some_and(|p| {
                let p = Path::new(p);
                crate::media_paths::local_disk_path(p) && p.is_file()
            })
        {
            return Ok(());
        }
        self.resume_after_restart(playback)?;
        if self.current.is_some() {
            self.named_queue = title
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
                .map(|title| NamedQueue {
                    title,
                    baseline: if changed {
                        Arc::from([])
                    } else {
                        self.ui.queue_ids.clone()
                    },
                });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_queue_restores_exact_index_position_and_title_only_on_plain_launch() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let new = || Controller::with_storage(dir.path().into(), vec![]);
        let mut app = new();
        assert!(!app.ui.restore_queue);
        let files = (0..12)
            .map(|i| {
                dir.path()
                    .join(format!("{i}.mp4"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        std::fs::write(&files[3], b"")?;
        app.dispatch("restoreQueue", serde_json::json!(true));
        app.open_ordered(files.clone(), false)?;
        app.open_index(3, false)?;
        app.ui.loaded = true;
        app.ui.playing = true;
        app.ui.position = 1221.125;
        app.named_queue = Some(NamedQueue {
            title: "周末".into(),
            baseline: app.ui.queue_ids.clone(),
        });
        drop(app);
        let mut explicit = new();
        explicit.open_ordered(vec![files[1].clone()], false)?;
        explicit.restore_last_queue()?;
        assert_eq!(explicit.queue.entries().len(), 1);
        explicit.ui.incognito = true;
        drop(explicit);
        let mut app = new();
        app.restore_last_queue()?;
        assert_eq!(app.queue.entries().len(), 12);
        assert_eq!(app.queue.selected(), Some(3));
        assert_eq!(app.pending_resume, Some(1221.125));
        assert_eq!(app.named_queue.as_ref().unwrap().title, "周末");
        assert!(!app.resume_paused);
        app.dispatch("restoreQueue", serde_json::json!(false));
        drop(app);
        let mut off = new();
        off.restore_last_queue()?;
        assert!(off.current.is_none());
        assert!(off.preferences.last_queue()?.is_none());
        Ok(())
    }

    #[test]
    fn missing_current_file_can_be_reconnected_and_clear_history_erases_the_session() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("offline.mp4");
        let files = vec![file.to_string_lossy().into_owned()];
        let new = || Controller::with_storage(dir.path().into(), vec![]);
        let mut app = new();
        app.dispatch("restoreQueue", serde_json::json!(true));
        app.open_ordered(files, false)?;
        app.ui.loaded = true;
        app.ui.position = 51.;
        drop(app);

        let mut offline = new();
        offline.restore_last_queue()?;
        assert!(offline.current.is_none());
        drop(offline);

        std::fs::write(&file, b"")?;
        let mut app = new();
        app.restore_last_queue()?;
        assert_eq!(app.pending_resume, Some(51.));
        app.ui.loaded = true;
        app.ui.position = 51.;
        app.action("clearHistory", serde_json::Value::Null)?;
        drop(app);
        assert!(new().preferences.last_queue()?.is_none());
        Ok(())
    }

    #[test]
    fn stopped_and_finished_queues_restore_paused_but_never_after_clear() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let new = || Controller::with_storage(dir.path().into(), vec![]);
        let files: Vec<_> = ["a.mp4", "b.mp4"]
            .map(|name| dir.path().join(name).to_string_lossy().into_owned())
            .into();
        std::fs::write(&files[1], b"")?;
        for stopped in [true, false] {
            let mut app = new();
            app.dispatch("restoreQueue", serde_json::json!(true));
            app.open_ordered(files.clone(), false)?;
            app.open_index(1, false)?;
            app.ui.loaded = true;
            app.ui.position = 80.;
            if stopped {
                app.execute(PlaybackCommand::Stop)?;
            } else {
                app.session.observe_end(true, Repeat::Off, None);
            }
            assert!(app.restart_snapshot().is_none());
            drop(app);
            let mut restored = new();
            restored.restore_last_queue()?;
            assert!(restored.resume_paused);
            assert_eq!(restored.queue.selected(), Some(1));
            assert_eq!(restored.queue.entries().len(), 2);
            assert_eq!(restored.pending_resume.unwrap_or(0.), 0.);
            restored.ui.loaded = true;
            restored.action("clearHistory", serde_json::Value::Null)?;
            restored.execute(PlaybackCommand::Stop)?;
            drop(restored);
            assert!(new().preferences.last_queue()?.is_none());
        }
        Ok(())
    }

    #[test]
    fn private_playback_does_not_write_snapshot_after_leaving_private_mode() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut app = Controller::with_storage(dir.path().into(), vec![]);
        app.dispatch("restoreQueue", serde_json::json!(true));
        app.dispatch("incognito", serde_json::json!(true));
        app.open_ordered(
            vec![
                dir.path()
                    .join("private.mp4")
                    .to_string_lossy()
                    .into_owned(),
            ],
            false,
        )?;
        app.ui.loaded = true;
        app.dispatch("incognito", serde_json::json!(false));
        drop(app);
        let restored = Controller::with_storage(dir.path().into(), vec![]);
        assert!(restored.preferences.last_queue()?.is_none());
        Ok(())
    }
}
