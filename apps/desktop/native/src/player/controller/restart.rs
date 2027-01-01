//! One-shot playback handoff and optional non-private startup snapshot.
//! The live handoff can carry a private session. Disk persistence cannot.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

const LIMIT: u64 = 1024 * 1024;
mod startup;

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(in crate::player) struct ResumePlayback {
    paths: Vec<String>,
    selected: usize,
    position: f64,
    paused: bool,
    private: bool,
}

impl ResumePlayback {
    pub(in crate::player) fn read(reader: impl Read) -> Option<Option<Self>> {
        let mut bytes = Vec::new();
        reader.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > LIMIT {
            return None;
        }
        // The final newline is sent only after rechecking live tasks.
        if bytes.pop() != Some(b'\n') {
            return None;
        }
        let state: Option<Self> = serde_json::from_slice(&bytes).ok()?;
        if let Some(s) = &state
            && (s.position < 0.
                || !s.position.is_finite()
                || s.selected >= s.paths.len()
                || !s.paths.iter().all(|p| local(p)))
        {
            return None;
        }
        Some(state)
    }

    pub(in crate::player) fn send(
        state: Option<Self>,
        writer: &mut impl Write,
    ) -> std::io::Result<()> {
        let mut bytes = serde_json::to_vec(&state)?;
        if bytes.len() as u64 >= LIMIT {
            // Bound the handoff even for a very large library.
            if let Some(mut s) = state {
                s.paths = vec![s.paths.swap_remove(s.selected)];
                s.selected = 0;
                bytes = serde_json::to_vec(&s)?;
            }
        }
        writer.write_all(&bytes)
    }
}

fn local(path: &str) -> bool {
    let p = Path::new(path);
    #[cfg(windows)]
    let absolute = crate::media_paths::disk_letter(p).is_some();
    #[cfg(unix)]
    let absolute = p.is_absolute() && !path.starts_with("//");
    absolute && crate::media_paths::is_supported_media_path(p) && !path.contains('\0')
}

impl Controller {
    pub(in crate::player) fn restart_snapshot(&self) -> Option<ResumePlayback> {
        let media = self.current.as_ref()?;
        if media.network || !local(&media.source) || self.session.ended() {
            return None;
        }
        let mut paths = Vec::new();
        let mut selected = None;
        for (index, item) in self.queue.entries().iter().enumerate() {
            if !item.network && local(&item.source) {
                if self.queue.selected() == Some(index) && item.source == media.source {
                    selected = Some(paths.len());
                }
                paths.push(item.source.clone());
            }
        }
        let selected = selected.unwrap_or_else(|| {
            paths = vec![media.source.clone()];
            0
        });
        Some(ResumePlayback {
            paths,
            selected,
            position: self.ui.position.max(0.),
            paused: self.ui.loaded && !self.ui.playing && self.first_frame_deadline.is_none(),
            private: self.control_blocked(),
        })
    }

    pub(in crate::player) fn flush_for_restart(&mut self) {
        self.persist_history();
        self.history_writer.flush();
        self.preferences.finish_directory();
        self.flush_settings();
    }

    pub(in crate::player) fn resume_after_restart(&mut self, state: ResumePlayback) -> Result<()> {
        // Recheck drives after the handoff. A mapped network drive is not
        // eligible for automatic playback, even with a local drive letter.
        #[cfg(windows)]
        let mut disks = std::collections::HashMap::new();
        let mut selected = None;
        let mut items = Vec::new();
        for (index, path) in state.paths.into_iter().enumerate() {
            #[cfg(windows)]
            {
                let p = Path::new(&path);
                let Some(letter) = crate::media_paths::disk_letter(p) else {
                    continue;
                };
                if !*disks
                    .entry(letter)
                    .or_insert_with(|| crate::media_paths::local_disk_path(p))
                {
                    continue;
                }
            }
            if index == state.selected {
                selected = Some(items.len());
            }
            items.push(Media::local(path));
        }
        let Some(selected) = selected else {
            return Ok(());
        };
        let active = items[selected].clone();
        let previous = self.ui.incognito;
        self.ui.incognito |= state.private;
        let result = self.load_at(active, state.position);
        self.ui.incognito = previous;
        result?;
        self.resume_paused = state.paused;
        self.private_queue = previous || state.private;
        self.queue = PlaybackQueue::new(items);
        self.queue.select(selected);
        self.refresh_queue_items();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_preserves_private_queue_without_persisting_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut original = Controller::with_storage(dir.path().into(), vec![]);
        original.ui.incognito = true;
        let paths =
            ["a.mp4", "b.mp4"].map(|name| dir.path().join(name).to_string_lossy().into_owned());
        original.open_ordered(paths.into(), false)?;
        original.open_index(1, false)?;
        original.ui.loaded = true;
        original.ui.playing = false;
        original.ui.position = 13.25;
        let mut bytes = vec![];
        ResumePlayback::send(original.restart_snapshot(), &mut bytes)?;
        assert!(ResumePlayback::read(&bytes[..]).is_none());
        bytes.push(b'\n');
        let mut restored = Controller::with_storage(dir.path().into(), vec![]);
        restored.resume_after_restart(ResumePlayback::read(&bytes[..]).unwrap().unwrap())?;
        assert_eq!(restored.queue.selected(), Some(1));
        assert_eq!(restored.pending_resume, Some(13.25));
        assert!(restored.resume_paused && restored.private_session() && restored.control_blocked());
        assert!(!restored.ui.incognito);
        assert!(restored.history.is_empty());
        Ok(())
    }

    #[test]
    fn handoff_rejects_unsupported_inputs() {
        for value in ["", "{}", "null", "{\"access\":true}\n"] {
            assert!(ResumePlayback::read(value.as_bytes()).is_none());
        }
        assert!(ResumePlayback::read(&b"null\n"[..]).unwrap().is_none());
        assert!(!local("https://example.org/file.mp4"));
        assert!(!local(r"C:\Temp\plugin.opplugin"));
        #[cfg(unix)]
        {
            assert!(local("/home/demo/媒体/clip.mp4"));
            assert!(!local("//server/share/clip.mp4"));
            assert!(!local("clip.mp4"));
            assert!(!local("/tmp/plugin.opplugin"));
        }
    }
}
