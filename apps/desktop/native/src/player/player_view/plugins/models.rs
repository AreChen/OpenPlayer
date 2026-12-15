//! Optional local speech models. Neither API credentials nor media are used here.
use super::PlayerView;
use anyhow::{Result, ensure};
use gpui::Context;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

pub(super) const MODELS: [(&str, u64, &str); 2] = [
    (
        "ggml-base.bin",
        147951465,
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    ),
    (
        "ggml-small.bin",
        487601967,
        "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    ),
];

pub(super) struct Transfer {
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    total: u64,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Transfer {
    pub fn progress(&self) -> String {
        let bytes = self.bytes.load(Ordering::Relaxed);
        format!(
            "{:.2} / {:.1} MB · {}%",
            bytes as f64 / 1e6,
            self.total as f64 / 1e6,
            100 * bytes / self.total
        )
    }
}
fn interruptible<T>(cancel: &AtomicBool, task: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut task = std::pin::pin!(task);
            loop {
                ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
                if let Ok(result) =
                    tokio::time::timeout(Duration::from_millis(200), task.as_mut()).await
                {
                    return result;
                }
            }
        })
}
fn fetch(
    dir: &Path,
    entry: (&str, u64, &str),
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let name = entry.0;
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(name);
    ensure!(!dest.exists(), "Model already exists");
    interruptible(cancel, async {
        let client = reqwest::Client::builder()
            .https_only(true)
            .read_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(15))
            .build()?;
        let url = format!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/{name}"
        );
        let response = client.get(url).send().await?.error_for_status()?;
        store_model(response, dir, entry, progress, cancel).await
    })
}
async fn store_model(
    mut response: reqwest::Response,
    dir: &Path,
    entry: (&str, u64, &str),
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let (name, size, sha) = entry;
    let dest = dir.join(name);
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    let mut hash = Sha256::new();
    let mut total = 0;
    while let Some(data) = response.chunk().await? {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        total += data.len() as u64;
        ensure!(total <= size, "Model too large");
        hash.update(&data);
        staged.write_all(&data)?;
        progress.store(total, Ordering::Relaxed);
    }
    ensure!(
        total == size && hex::encode(hash.finalize()) == sha,
        "Model checksum mismatch"
    );
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    staged.persist_noclobber(dest)?;
    Ok(())
}
impl PlayerView {
    pub(super) fn request_model(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(&entry) = MODELS.iter().find(|e| e.0 == name) else {
            return;
        };
        if self.plugins.model_transfer.is_some() || self.controller.private_session() {
            return;
        }
        let root = self.controller.plugin_directory().with_file_name("speech");
        let cancel = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        self.plugins.model_transfer = Some(Transfer {
            cancel: cancel.clone(),
            bytes: bytes.clone(),
            total: entry.1,
        });
        let check = cancel.clone();
        let work = cx
            .background_executor()
            .spawn(async move { fetch(&root, entry, &bytes, &check) });
        let check = cancel.clone();
        cx.spawn(async move |owner, cx| {
            while !check.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if owner
                    .update(cx, |v, cx| {
                        if v.plugins.studio.open {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |owner, cx| {
            let result = work.await;
            let _ = owner.update(cx, |v, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                v.plugins.model_transfer = None;
                v.refresh_models();
                v.plugins.studio.notice = result.err().map(|e| e.to_string()).unwrap_or_default();
                cx.notify()
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streaming_hash_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        for valid in [false, true] {
            let flag = AtomicBool::new(false);
            let progress = AtomicU64::new(0);
            let digest = if valid {
                hex::encode(Sha256::digest(b"hello"))
            } else {
                String::new()
            };
            let result = interruptible(&flag, async {
                let response = reqwest::Response::from(http::Response::new("hello"));
                store_model(
                    response,
                    dir.path(),
                    ("test.bin", 5, &digest),
                    &progress,
                    &flag,
                )
                .await
            });
            assert_eq!(result.is_ok(), valid);
            assert_eq!(dir.path().join("test.bin").exists(), valid);
            assert_eq!(progress.load(Ordering::Relaxed), 5);
        }
        let flag = Arc::new(AtomicBool::new(false));
        let next = flag.clone();
        let result: Result<()> = interruptible(&flag, async move {
            next.store(true, Ordering::Relaxed);
            std::future::pending().await
        });
        assert!(result.is_err());
    }
    #[test]
    #[ignore = "downloads the pinned Whisper base model into a temporary directory"]
    fn fetch_base() {
        let dir = tempfile::tempdir().unwrap();
        let progress = AtomicU64::new(0);
        fetch(dir.path(), MODELS[0], &progress, &AtomicBool::new(false)).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), MODELS[0].1);
        assert!(dir.path().join(MODELS[0].0).is_file());
    }
}
