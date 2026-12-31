//! Queue operations shared by interactive plugin views and the local control service.
use super::*;
use openplayer_control::Reply;
use openplayer_plugin_sdk::{QueueChange, QueueEntry, QueuePage};

const STALE: &str = "Queue changed. Read the queue again.";

fn entry_index(ids: &[u64], id: u64) -> Result<usize, String> {
    ids.iter()
        .position(|&v| v == id)
        .ok_or_else(|| STALE.into())
}

// A stream title may be derived from a signed address. Only expose local basenames.
fn public_title(path: Option<&Path>) -> String {
    let Some(path) = path else {
        return "Stream".into();
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = &name[..name.floor_char_boundary(1024)];
    name.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

impl PlayerView {
    pub(super) fn queue_title(&self, index: usize) -> String {
        public_title(self.controller.playlist_path(false, index))
    }

    pub(in crate::player::player_view) fn check_queue_revision(
        &self,
        expected: u64,
    ) -> Result<(), String> {
        if self.controller.control_blocked() {
            return Err("Private playback".into());
        }
        if self.ui.queue_revision != expected || self.controller.queue_revision() != expected {
            return Err(STALE.into());
        }
        Ok(())
    }

    pub(in crate::player::player_view) fn queue_page(
        &self,
        offset: usize,
        upcoming: bool,
    ) -> Result<QueuePage, String> {
        let ui = &self.ui;
        self.check_queue_revision(ui.queue_revision)?;
        let total = if upcoming {
            ui.upcoming.len()
        } else {
            ui.queue.len()
        };
        let mut entries = Vec::new();
        for row in (offset..total).take(100) {
            let index = if upcoming { ui.upcoming[row] } else { row };
            entries.push(QueueEntry {
                id: *ui.queue_ids.get(index).ok_or(STALE)?,
                index,
                title: self.queue_title(index),
            });
        }
        Ok(QueuePage {
            queue_revision: ui.queue_revision,
            current_id: ui.queue_id(),
            shuffle: ui.shuffle,
            end: serde_json::from_value(json!(ui.loop_mode))
                .map_err(|_| "Unknown playback mode")?,
            sort_pending: self.queue_sort_pending(),
            upcoming,
            offset,
            total,
            entries,
        })
    }

    /// Validate the whole list before writing a snapshot. Never save a partial queue.
    pub(in crate::player::player_view) fn queue_snapshot(&self) -> Result<Vec<String>, String> {
        if self.controller.control_blocked() || !(1..=256).contains(&self.ui.queue.len()) {
            return Err("Expected 1–256 non-private local files".into());
        }
        let paths = self.controller.queue_paths();
        if paths.len() != self.ui.queue.len() || paths.iter().any(|p| p.len() > 8192) {
            return Err("Only available local files can be saved".into());
        }
        Ok(paths)
    }

    /// Check revision and resolve IDs in the same UI dispatch as the mutation.
    pub(in crate::player::player_view) fn edit_queue(
        &mut self,
        revision: u64,
        change: QueueChange,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.check_queue_revision(revision)?;
        let index = |id| entry_index(&self.ui.queue_ids, id);
        let (action, value) = match change {
            QueueChange::Mode { shuffle, end } => ("queueMode", json!([shuffle, end])),
            QueueChange::Select { id } => ("queueItem", json!(index(id)?)),
            QueueChange::PlayNext { id } => ("queuePlayNext", json!(index(id)?)),
            QueueChange::Remove { id } => ("queueRemove", json!(index(id)?)),
            QueueChange::Move { id, to } if to < self.ui.queue.len() => {
                ("queueMove", json!([index(id)?, to]))
            }
            QueueChange::Sort { by, descending } => {
                return self
                    .sort_queue(by, descending, cx)
                    .map_err(|_| "Cannot start queue sort".into());
            }
            _ => return Err("Invalid queue change".into()),
        };
        self.controller
            .control_setting(action, value)
            .map_err(|_| "Queue change rejected".into())
    }

    pub(super) fn control_queue(
        &mut self,
        tool: &str,
        mut args: Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        if matches!(tool, "queue_list" | "queue_upcoming") {
            let offset = match args.get("offset") {
                Some(n) => n.as_u64().ok_or("Invalid queue offset")? as usize,
                None => 0,
            };
            let page = self.queue_page(offset, tool == "queue_upcoming")?;
            let mut data = json!(page);
            // Preserve the names and fields used by older assistants.
            data["items"] = json!(page.entries.iter().map(|e| &e.title).collect::<Vec<_>>());
            data["index"] = json!(self.ui.queue_index);
            data["mediaGeneration"] = json!(self.controller.media_generation());
            return Ok(data);
        }
        let params = args.as_object_mut().ok_or("Expected queue edit")?;
        let revision = params
            .remove("queueRevision")
            .and_then(|v| v.as_u64())
            .ok_or("Missing queueRevision")?;
        self.check_queue_revision(revision)?;
        let name = params.remove("name");
        let change: QueueChange = serde_json::from_value(args).map_err(|_| "Invalid queue edit")?;
        let pending = matches!(
            change,
            QueueChange::Sort { .. } | QueueChange::Select { .. } | QueueChange::Restore {}
        );
        match change {
            QueueChange::Save {} | QueueChange::Restore {} => {
                let name = name
                    .as_ref()
                    .and_then(Value::as_str)
                    .ok_or("Expected playlist name")?;
                if matches!(change, QueueChange::Save {}) {
                    let items = self.queue_snapshot()?;
                    self.plan_call(
                        "playlist.save",
                        json!({"name":name,"items":items}),
                        true,
                        cx,
                    )?;
                } else {
                    self.plan_call("playlist.play", json!({"name":name}), true, cx)?;
                }
            }
            QueueChange::Append { .. } => {
                return Err("Use queue_open with append and local paths".into());
            }
            _ if name.is_some() => return Err("Playlist name is for save or restore only".into()),
            _ => {
                self.edit_queue(revision, change, cx)?;
                self.after_command(cx);
            }
        }
        Ok(json!({"status":if pending {"accepted"} else {"succeeded"},
            "queueRevision":self.ui.queue_revision,"currentId":self.ui.queue_id(),
            "sortPending":self.queue_sort_pending(),"total":self.ui.queue.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_catalog_uses_the_sdk_sort_and_playback_modes() {
        use openplayer_plugin_sdk::{QueueEnd, QueueSort};
        let tools = openplayer_control::catalog::core_tools(true, false);
        let edit = tools.iter().find(|t| t["name"] == "queue_edit").unwrap();
        let props = &edit["inputSchema"]["properties"];
        assert_eq!(props["by"]["enum"], json!(QueueSort::ALL));
        assert_eq!(
            props["by"]["enum"],
            json!(QueueSort::ALL.map(QueueSort::key))
        );
        assert_eq!(
            props["end"]["enum"],
            json!([
                QueueEnd::Through,
                QueueEnd::All,
                QueueEnd::One,
                QueueEnd::Off
            ])
        );
    }

    #[test]
    fn titles_do_not_include_directories_or_network_addresses() {
        assert_eq!(
            public_title(Some(Path::new("folder/subfolder/片名.mp4"))),
            "片名.mp4"
        );
        assert_eq!(public_title(None), "Stream");
    }

    #[test]
    fn ids_survive_reordering_and_never_fall_back_to_positions() {
        assert_eq!(entry_index(&[11, 12, 13], 11), Ok(0));
        assert_eq!(entry_index(&[13, 12, 11], 11), Ok(2));
        assert!(entry_index(&[13, 12, 11], 1).is_err());
    }
}
