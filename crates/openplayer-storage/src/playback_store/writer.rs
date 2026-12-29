//! Local playback updates are visible immediately. Only the writer touches
//! redb, and a late write can never replace a newer in-memory snapshot.
use super::{helpers::*, *};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Default)]
struct Queue {
    pending: HashMap<String, PlaybackHistoryEntry>,
    running: bool,
    finish: bool,
}

pub struct HistoryWriter {
    path: PathBuf,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl HistoryWriter {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            queue: Arc::default(),
            worker: None,
        }
    }

    /// A recent entry can be newer than the last committed transaction.
    /// A miss on a full list is inconclusive. Speculative opens can skip
    /// that case without waiting for a flush or touching the database.
    pub fn cached_resume_position(recent: &[PlaybackHistoryEntry], path: &str) -> Option<f64> {
        let key = store_key_for_path(path);
        if let Some(entry) = recent
            .iter()
            .find(|e| e.path == path || store_key_for_path(&e.path) == key)
        {
            return Some(resume_position_for_entry(entry.position, entry.duration));
        }
        (recent.len() < HISTORY_LIST_LIMIT).then_some(0.)
    }

    pub fn resume_position(
        &mut self,
        recent: &[PlaybackHistoryEntry],
        path: &str,
    ) -> Result<f64, String> {
        if let Some(position) = Self::cached_resume_position(recent, path) {
            return Ok(position);
        }
        self.flush();
        PlaybackStore::open(self.path.clone())?.resume_position(path)
    }

    pub fn remember(
        &mut self,
        recent: &mut Vec<PlaybackHistoryEntry>,
        update: PlaybackHistoryUpdate,
    ) -> Result<(), String> {
        let entry = normalize_update(update)?;
        let key = store_key_for_path(&entry.path);
        let (lock, wake) = &*self.queue;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !queue.running || self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            let shared = self.queue.clone();
            let path = self.path.clone();
            self.worker = Some(
                thread::Builder::new()
                    .name("playback-history".into())
                    .spawn(move || run(path, shared))
                    .map_err(|err| err.to_string())?,
            );
            queue.running = true;
            queue.finish = false;
        }
        queue.pending.insert(key.clone(), entry.clone());
        drop(queue);
        wake.notify_one();

        if let Some(i) = recent
            .iter()
            .position(|e| e.path == entry.path || store_key_for_path(&e.path) == key)
        {
            recent.remove(i);
        }
        recent.insert(0, entry);
        recent.truncate(HISTORY_LIST_LIMIT);
        Ok(())
    }

    /// Barrier before clearing history, accessing the same file or exiting.
    pub fn flush(&mut self) {
        if let Some(worker) = self.worker.take() {
            let (lock, wake) = &*self.queue;
            lock.lock().unwrap_or_else(|e| e.into_inner()).finish = true;
            wake.notify_one();
            if worker.join().is_err() {
                eprintln!("OpenPlayer history worker interrupted");
            }
        }
    }
}

impl Drop for HistoryWriter {
    fn drop(&mut self) {
        self.flush();
    }
}

fn run(path: PathBuf, shared: Arc<(Mutex<Queue>, Condvar)>) {
    let (lock, wake) = &*shared;
    loop {
        let queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut queue, _) = wake
            .wait_timeout_while(queue, Duration::from_secs(7), |q| {
                !q.finish && q.pending.is_empty()
            })
            .unwrap_or_else(|e| e.into_inner());
        if queue.pending.is_empty() {
            // Retire under the queue lock so a concurrent enqueue starts a
            // replacement instead of sending work to a departing thread.
            queue.running = false;
            return;
        }
        let batch = std::mem::take(&mut queue.pending);
        drop(queue);
        if let Err(error) = PlaybackStore::open(path.clone())
            .and_then(|mut db| db.remember_entries(batch.into_values()))
        {
            eprintln!("OpenPlayer history: {error}");
        }
    }
}
