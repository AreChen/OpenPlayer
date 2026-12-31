//! Interactive queue operations. Local paths remain in the host for the view's lifetime.
use super::*;
use crate::media_paths::{is_supported_media_path, local_disk_path};
use openplayer_plugin_sdk::{QueueChange, QueuePage, QueueRequest};
use std::path::Path;

impl PlayerView {
    pub(super) fn guest_queue(
        &mut self,
        request: QueueRequest,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let view = self.plugins.view.as_mut().context("View closed")?;
        let identity = view.identity.clone();
        // after_command can raise a Loaded or Play event. Deliver this reply first.
        view.working = true;
        let result = self.guest_queue_command(request, cx);
        let Some(view) = self
            .plugins
            .view
            .as_mut()
            .filter(|v| Arc::ptr_eq(&v.identity, &identity))
        else {
            return Ok(());
        };
        view.working = false;
        let event = match result {
            Ok(page) => ViewEvent::Completed {
                text: serde_json::to_string(&page)?,
            },
            Err(error) => {
                view.notice = Some(error.to_string());
                ViewEvent::Failed
            }
        };
        self.scoped_guest_event(event, Some(capability::Scope::capture(self)), cx);
        Ok(())
    }

    fn guest_queue_command(
        &mut self,
        request: QueueRequest,
        cx: &mut Context<Self>,
    ) -> Result<QueuePage> {
        let (offset, upcoming) = match request {
            QueueRequest::List { offset, upcoming } => (offset, upcoming),
            QueueRequest::Edit {
                queue_revision,
                change,
            } => {
                self.check_queue_revision(queue_revision)
                    .map_err(anyhow::Error::msg)?;
                let view = self.plugins.view.as_mut().context("View closed")?;
                match change {
                    QueueChange::Append { ids } => {
                        let library = view.library.as_ref().context("Library unavailable")?;
                        let files = ids
                            .iter()
                            .map(|id| {
                                library
                                    .resolve(id)
                                    .map(|path| path.to_string_lossy().into_owned())
                                    .map_err(|_| anyhow::anyhow!("Unavailable library entry"))
                            })
                            .collect::<Result<Vec<_>>>()?;
                        self.controller
                            .open_ordered(files, true)
                            .map_err(|_| anyhow::anyhow!("Unable to append files"))?;
                    }
                    QueueChange::Save {} => {
                        let paths = self.queue_snapshot().map_err(anyhow::Error::msg)?;
                        self.plugins
                            .view
                            .as_mut()
                            .context("View closed")?
                            .queue_snapshot = Some(paths);
                    }
                    QueueChange::Restore {} => {
                        let paths = view
                            .queue_snapshot
                            .as_ref()
                            .context("No saved queue in this view")?;
                        ensure!(
                            paths.iter().all(|raw| {
                                let p = Path::new(raw);
                                local_disk_path(p)
                                    && is_supported_media_path(p)
                                    && p.canonicalize().is_ok_and(|resolved| resolved == p)
                                    && p.is_file()
                            }),
                            "Saved queue unavailable"
                        );
                        self.controller
                            .open_ordered(paths.clone(), false)
                            .map_err(|_| anyhow::anyhow!("Unable to restore queue"))?;
                    }
                    _ => self
                        .edit_queue(queue_revision, change, cx)
                        .map_err(anyhow::Error::msg)?,
                }
                self.after_command(cx);
                (0, false)
            }
        };
        self.queue_page(offset, upcoming)
            .map_err(anyhow::Error::msg)
    }
}
