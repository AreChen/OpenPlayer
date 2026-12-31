use super::PlayerView;
use crate::player::queue_sort::{Job, Progress, QueueSort, Request};
use gpui::Context;
use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

impl PlayerView {
    pub(in crate::player) fn queue_sort_pending(&self) -> bool {
        self.queue_sort.job.is_some()
    }
    pub(in crate::player) fn queue_sort_progress(&self) -> Option<(usize, usize)> {
        self.queue_sort
            .job
            .as_ref()
            .map(|j| (j.progress.done.load(Ordering::Relaxed), j.total))
    }
    pub(in crate::player) fn cancel_queue_sort(&mut self, cx: &mut Context<Self>) {
        self.queue_sort.job = None;
        cx.notify();
    }
    pub(in crate::player) fn sort_queue(
        &mut self,
        by: QueueSort,
        descending: bool,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let controller = &self.controller;
        let total = controller.queue_entries().len();
        if total < 2 {
            return Ok(());
        }
        let revision = controller.queue_revision();
        let progress = Arc::new(Progress::default());
        let revoked = self.control.approval_epoch();
        let request = Request {
            entries: controller.queue_entries().to_vec(),
            ids: controller.queue_ids().to_vec(),
            cache: self.queue_sort.cache.clone(),
            progress: progress.clone(),
            revoked: revoked.clone(),
            by,
            descending,
        };
        let recent = matches!(by, QueueSort::Recent | QueueSort::Unplayed)
            .then(|| (controller.queue_history(), controller.queue_history_path()));
        self.queue_sort.job = Some(Job {
            revision,
            progress: progress.clone(),
            total,
        });
        cx.notify();
        let executor = cx.background_executor().clone();
        let monitor = progress.clone();
        cx.spawn(async move |view, cx| {
            while !monitor.cancelled.load(Ordering::Acquire) {
                executor.timer(Duration::from_millis(120)).await;
                if monitor.cancelled.load(Ordering::Acquire)
                    || view.update(cx, |_, cx| cx.notify()).is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let task = cx.background_executor().spawn(async move {
            let mut ranks = HashMap::new();
            if let Some((cached, path)) = recent {
                for (i, e) in cached.iter().enumerate() {
                    ranks.entry(e.path.clone()).or_insert(i);
                }
                if let Some(path) = path
                    && let Ok(older) = crate::playback_store::PlaybackStore::open_read(&path)
                        .and_then(|s| s.list_all_history())
                {
                    for (i, e) in older.into_iter().enumerate() {
                        ranks.entry(e.path).or_insert(i + cached.len());
                    }
                }
            }
            request.run(ranks)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |v, cx| {
                if !v
                    .queue_sort
                    .job
                    .as_ref()
                    .is_some_and(|j| Arc::ptr_eq(&j.progress, &progress))
                {
                    return;
                }
                v.queue_sort.job = None;
                if let Some(indices) = result
                    && !revoked.load(Ordering::Acquire)
                    && v.controller.queue_revision() == revision
                {
                    if let Err(err) = v.controller.apply_permutation(&indices) {
                        v.controller.report_error(err)
                    }
                    v.after_command(cx);
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}
