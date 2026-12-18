use super::*;

pub(super) struct Registered<'a>(&'a Store, String);
impl Drop for Registered<'_> {
    fn drop(&mut self) {
        if let Ok(mut jobs) = self.0.jobs.lock() {
            jobs.remove(&self.1);
        }
    }
}
pub(super) fn register<'a>(
    store: &'a Store,
    action: &CatalogAction,
    job: &Arc<Work>,
) -> Result<Option<Registered<'a>>> {
    use CatalogAction::*;
    let label = match action {
        Scan { .. } | PickFolder | Refresh { .. } | ImportRemote { .. } => "scan",
        AutoMatch { .. } => "match",
        Export { .. } | Restore => "backup",
        _ => return Ok(None),
    };
    let mut jobs = store.jobs.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(jobs.is_empty(), "Another library job is active");
    jobs.insert(label.into(), Arc::downgrade(job));
    Ok(Some(Registered(store, label.into())))
}
pub(super) fn pause_point(store: &Store, cancelled: &AtomicBool) {
    let job = store
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .find_map(|w| {
            w.upgrade()
                .filter(|w| std::ptr::eq(cancelled, w.cancelled.as_ref()))
        });
    if let Some(job) = job {
        while job.paused.load(Ordering::Acquire) && !cancelled.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(75));
        }
    }
}
pub(super) fn control(store: &Store, id: &str, command: &str) -> Result<()> {
    let job = store
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .and_then(|w| w.upgrade())
        .context("Unknown task")?;
    match command {
        "cancel" => job.cancelled.store(true, Ordering::Release),
        "resume" | "pause" => job.paused.store(command == "pause", Ordering::Release),
        _ => anyhow::bail!("Invalid task command"),
    }
    Ok(())
}
pub(super) fn list(store: &Store) -> Vec<CatalogItem> {
    store
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|(id, w)| {
            let job = w.upgrade()?;
            Some(CatalogItem {
                id: id.clone(),
                title: id.clone(),
                position: job.progress.load(Ordering::Acquire) as u64,
                watched: job.paused.load(Ordering::Acquire),
                ..Default::default()
            })
        })
        .collect()
}
