//! Playback reports arrive in order on the UI thread. Serialize writes per
//! store, independently of network requests, even across a quick reopen.
use super::{PreparedMedia, Provider, Report, Result, Store};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, Weak, mpsc},
};

const MAX_PENDING: usize = 32;

#[derive(Default)]
pub(in super::super) struct ReportQueues {
    local: Mutex<Weak<Worker>>,
    remote: Mutex<Weak<Worker>>,
}

struct Worker {
    pending: Mutex<VecDeque<Message>>,
    wake: mpsc::SyncSender<Arc<Self>>,
}

impl Worker {
    fn acquire(slot: &Mutex<Weak<Self>>, name: &str) -> Result<Arc<Self>> {
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = slot.upgrade() {
            return Ok(worker);
        }
        let (wake, rx) = mpsc::sync_channel::<Arc<Self>>(1);
        let worker = Arc::new(Self {
            pending: Mutex::default(),
            wake,
        });
        // A wake carries a lease, so a final report survives its player.
        // Once idle with no publishers, the sender drops and the thread exits.
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while let Ok(worker) = rx.recv() {
                    loop {
                        let message = worker.pending.lock().unwrap().pop_front();
                        let Some(message) = message else { break };
                        message.deliver();
                    }
                }
            })?;
        *slot = Arc::downgrade(&worker);
        Ok(worker)
    }
}

enum Destination {
    Local {
        store: Arc<Store>,
        id: String,
    },
    Remote {
        provider: Arc<dyn Provider>,
        locator: String,
    },
}

struct Message {
    target: Arc<Destination>,
    start: Option<u64>,
    latest: Report,
    stopped: bool,
}

impl Message {
    fn deliver(self) {
        let report = self.latest;
        match &*self.target {
            Destination::Local { store, id } => {
                let _ = report.save_local(store, id);
            }
            Destination::Remote { provider, locator } => {
                if let Some(position) = self.start {
                    let _ = provider.start(locator, position);
                }
                if self.stopped {
                    let _ = provider.stop(locator, report.position);
                } else if self.start != Some(report.position) || report.paused {
                    let _ = provider.progress(locator, report.position, report.paused);
                }
            }
        }
    }
}

struct Channel {
    worker: Arc<Worker>,
    target: Arc<Destination>,
}

impl Channel {
    fn send(&self, report: &Report, first: bool, stopped: bool) {
        let mut pending = self.worker.pending.lock().unwrap();
        if let Some(message) = pending
            .iter_mut()
            .find(|m| Arc::ptr_eq(&m.target, &self.target))
        {
            let watched = message.latest.done;
            message.latest.clone_from(report);
            message.latest.done |= watched;
            message.stopped |= stopped;
            return;
        }
        if pending.len() == MAX_PENDING {
            // When many items are skipped during a prolonged outage, prefer
            // dropping an unsent session over losing a started session's stop.
            let index = pending.iter().position(|m| m.start.is_some()).unwrap_or(0);
            pending.remove(index);
        }
        pending.push_back(Message {
            target: self.target.clone(),
            start: first.then_some(report.position),
            latest: report.clone(),
            stopped,
        });
        drop(pending);
        // A full signal channel means the worker is already due to drain.
        let _ = self.worker.wake.try_send(self.worker.clone());
    }
}

pub(super) struct Reporter {
    local: Channel,
    remote: Option<Channel>,
    first: bool,
}

impl Reporter {
    pub(super) fn open(media: &PreparedMedia) -> Result<Self> {
        let queues = &media.store.reports;
        let local = Channel {
            worker: Worker::acquire(&queues.local, "library-progress")?,
            target: Arc::new(Destination::Local {
                store: media.store.clone(),
                id: media.record.id.clone(),
            }),
        };
        let remote = if let Some(provider) = &media.provider
            && media.source.sync
            && matches!(
                media.source.protocol.as_str(),
                "jellyfin" | "openlist-media"
            ) {
            Some(Channel {
                worker: Worker::acquire(&queues.remote, "library-sync")?,
                target: Arc::new(Destination::Remote {
                    provider: provider.clone(),
                    locator: media.record.locator.clone(),
                }),
            })
        } else {
            None
        };
        Ok(Self {
            local,
            remote,
            first: true,
        })
    }

    pub(super) fn send(&mut self, report: &Report, stopped: bool) {
        if !report.private {
            self.local.send(report, self.first, stopped);
        }
        // The local privacy switch does not change server-side synchronization.
        if let Some(remote) = &self.remote {
            remote.send(report, self.first, stopped);
        }
        self.first = false;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Record, Source, store};
    use super::*;
    use openplayer_sources as src;
    use std::time::{Duration, Instant};

    const WAIT: Duration = Duration::from_secs(5);

    struct SlowServer {
        events: mpsc::Sender<(&'static str, u64)>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    impl Provider for SlowServer {
        fn list(&self, _: &str, _: usize, _: usize) -> src::Result<src::Page> {
            unreachable!()
        }
        fn metadata(&self, _: &str) -> src::Result<src::Item> {
            unreachable!()
        }
        fn resolve(&self, _: &str, _: bool) -> src::Result<src::Stream> {
            unreachable!()
        }
        fn start(&self, _: &str, pos: u64) -> src::Result<()> {
            self.events.send(("start", pos)).unwrap();
            if pos == 1000 {
                self.release.lock().unwrap().recv_timeout(WAIT).unwrap();
            }
            Ok(())
        }
        fn progress(&self, _: &str, pos: u64, _: bool) -> src::Result<()> {
            self.events.send(("progress", pos)).unwrap();
            Ok(())
        }
        fn stop(&self, _: &str, pos: u64) -> src::Result<()> {
            self.events.send(("stop", pos)).unwrap();
            Ok(())
        }
    }

    #[test]
    fn slow_sync_coalesces_reports_without_rewinding_reopened_media() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::get(&temp.path().join("plugins"), "playback");
        let source = Source {
            id: "one".into(),
            protocol: "jellyfin".into(),
            sync: true,
            ..Default::default()
        };
        let record = Record {
            id: store::key('m', &["one", "test.mkv"]),
            source: source.id.clone(),
            name: "test.mkv".into(),
            locator: "test.mkv".into(),
            ..Default::default()
        };
        store.change(|_, patch| {
            patch
                .config
                .sources
                .insert(source.id.clone(), source.clone());
            patch.put(record.clone());
            Ok(())
        })?;
        let (events, received) = mpsc::channel();
        let (unblock, release) = mpsc::channel();
        let media = PreparedMedia {
            store: store.clone(),
            record,
            source,
            address: String::new(),
            relay: None,
            provider: Some(Arc::new(SlowServer {
                events,
                release: Mutex::new(release),
            })),
            resume: 0,
            next: None,
            queue: None,
            tracks: Default::default(),
            markers: None,
            network: true,
            private: false,
        };
        let report = |position| Report {
            position,
            duration: 60000,
            ..Default::default()
        };
        let mut old = Reporter::open(&media)?;
        old.send(&report(1000), false);
        assert_eq!(received.recv_timeout(WAIT)?, ("start", 1000));
        for pos in 1001..2001 {
            old.send(&report(pos), false);
        }
        old.send(&report(8000), true);
        drop(old);
        let mut new = Reporter::open(&media)?;
        new.send(&report(48000), false);
        new.send(&report(49000), true);
        let worker = &new.remote.as_ref().unwrap().worker;
        assert_eq!(worker.pending.lock().unwrap().len(), 2);
        drop(new);
        let deadline = Instant::now() + WAIT;
        while store.reports.local.lock().unwrap().strong_count() > 0 {
            assert!(Instant::now() < deadline, "Network blocked a local write");
            std::thread::sleep(Duration::from_millis(5));
        }
        let position = || {
            store
                .read()
                .unwrap()
                .entry(&media.record.id)
                .unwrap()
                .position
        };
        assert_eq!(position(), 49000);
        unblock.send(())?;
        for event in [("stop", 8000), ("start", 48000), ("stop", 49000)] {
            assert_eq!(received.recv_timeout(WAIT)?, event);
        }
        assert_eq!(position(), 49000);
        Ok(())
    }
}
