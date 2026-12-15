//! Generic one-shot Service action. The same permission-checked worker also drives streaming captions.
use super::PlayerView;
use anyhow::{Context as _, Result, ensure};
use gpui::Context;
use openplayer_plugin_sdk::{
    Permission,
    service::{MediaInfo, PROTOCOL, Request},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) struct Task {
    pub id: String,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
impl PlayerView {
    pub(super) fn launch_service(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let registry = self.plugins.registry.clone().context("Plugin registry")?;
        let spec = registry.plugin(id).context("Missing service")?;
        if spec.permissions.contains(&Permission::SubtitleWrite) {
            self.open_service(id, cx);
            return Ok(());
        }
        if self
            .plugins
            .service_job
            .as_ref()
            .is_some_and(|t| t.id == id)
        {
            self.plugins.service_job = None;
            self.plugins.message = None;
            return Ok(());
        }
        let key = registry
            .approval_key(id)
            .context("Missing approval")?
            .to_owned();
        let media = if spec.permissions.contains(&Permission::MediaInfo) {
            self.controller.plugin_media().map(|(mpv, _)| MediaInfo {
                duration_ms: (self.ui.duration * 1000.) as u64,
                width: mpv.get_property::<i64>("width").unwrap_or_default() as u32,
                height: mpv.get_property::<i64>("height").unwrap_or_default() as u32,
                audio_track: mpv.get_property::<i64>("aid").unwrap_or_default(),
                subtitle_track: mpv.get_property::<i64>("sid").unwrap_or_default(),
            })
        } else {
            None
        };
        let position_ms = if spec.permissions.contains(&Permission::PlaybackRead) {
            (self.ui.position * 1000.) as u64
        } else {
            0
        };
        let req = Request {
            protocol: PROTOCOL,
            id: 1,
            position_ms,
            media,
            action: spec.actions[0].id.clone(),
            cues: vec![],
            options: super::forms::preferences(&self.controller, spec),
            pcm: None,
            credential: None,
        };
        let id = id.to_owned();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.plugins.service_job = Some(Task {
            id: id.clone(),
            cancelled: cancelled.clone(),
        });
        self.plugins.message = Some(self.ui.label("plugins.working").to_string());
        let flag = cancelled.clone();
        let work = cx.background_executor().spawn(async move {
            ensure!(!flag.load(Ordering::Relaxed), "Cancelled");
            let mut w = registry.start_service(&id, &key)?;
            w.submit(req)?;
            while !flag.load(Ordering::Relaxed) {
                if let Some(reply) = w.poll()? {
                    if let Some(error) = reply.error {
                        anyhow::bail!("{}", error)
                    }
                    return Ok::<_, anyhow::Error>(reply.message.unwrap_or_default());
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Ok(String::new())
        });
        cx.spawn(async move |owner, cx| {
            let result = work.await;
            let _ = owner.update(cx, |v, cx| {
                if !cancelled.load(Ordering::Relaxed) {
                    v.plugins.message = Some(
                        result
                            .unwrap_or_else(|e| e.to_string())
                            .chars()
                            .take(1024)
                            .collect(),
                    );
                    v.plugins.service_job = None;
                    cx.notify()
                }
            });
        })
        .detach();
        Ok(())
    }
}
