//! Optional local speech models. Neither API credentials nor media are used here.
use super::PlayerView;
mod cleanup;
mod ranges;
use crate::player::updates::DownloadProgress;
pub(super) use cleanup::purge;
#[cfg(windows)]
mod offline;
use anyhow::{Result, ensure};
use gpui::Context;
#[cfg(windows)]
pub(super) use offline::needs_msvc;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) const MODELS: [(&str, u64, &str); 9] = [
    (
        "ggml-tiny-q5_1.bin",
        32152673,
        "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
    ),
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
    (
        "ggml-medium-q5_0.bin",
        539212467,
        "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
    ),
    (
        "ggml-medium.bin",
        1533763059,
        "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
    ),
    (
        "ggml-large-v3-turbo-q5_0.bin",
        574041195,
        "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    ),
    (
        "ggml-large-v3-turbo.bin",
        1624555275,
        "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
    ),
    (
        "ggml-large-v3-q5_0.bin",
        1081140203,
        "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
    ),
    (
        "ggml-large-v3.bin",
        3095033483,
        "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
    ),
];

pub(super) fn model_label(name: &str) -> String {
    match name {
        "ggml-tiny-q5_1.bin" => "Tiny Q5",
        "ggml-base.bin" => "Base",
        "ggml-small.bin" => "Small",
        "ggml-medium-q5_0.bin" => "Medium Q5",
        "ggml-medium.bin" => "Medium",
        "ggml-large-v3-turbo-q5_0.bin" => "Large v3 Turbo Q5",
        "ggml-large-v3-turbo.bin" => "Large v3 Turbo",
        "ggml-large-v3-q5_0.bin" => "Large v3 Q5",
        "ggml-large-v3.bin" => "Large v3",
        custom => custom.trim_start_matches("ggml-").trim_end_matches(".bin"),
    }
    .into()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Asset {
    Model,
    Cpu,
    Cuda,
}

pub(super) struct Transfer {
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    pub progress: DownloadProgress,
    pub name: &'static str,
    pub kind: Asset,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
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
    let url = format!(
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/{}",
        entry.0
    );
    std::fs::create_dir_all(dir)?;
    let license = dir.join("model-license");
    if !license.exists() {
        let mut notice = tempfile::NamedTempFile::new_in(dir)?;
        notice.write_all(include_bytes!("models/model-license.txt"))?;
        notice.persist_noclobber(license)?;
    }
    fetch_asset(dir, entry, &url, progress, cancel)
}

fn fetch_asset(
    dir: &Path,
    entry: (&str, u64, &str),
    url: &str,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    ensure!(!dir.join(entry.0).exists(), "File already exists");
    interruptible(cancel, async {
        let client = reqwest::Client::builder()
            .https_only(true)
            .read_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(15))
            .build()?;
        ranges::download(&client, url, dir, entry, progress, cancel).await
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
        ensure!(total <= size, "Download too large");
        hash.update(&data);
        staged.write_all(&data)?;
        progress.store(total, Ordering::Relaxed);
    }
    ensure!(
        total == size && hex::encode(hash.finalize()) == sha,
        "Download checksum mismatch"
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
        if !self.plugins.studio.open {
            return;
        }
        self.start_transfer(entry, Asset::Model, cx);
    }

    #[cfg(windows)]
    pub(super) fn request_runtime(&mut self, kind: Asset, cx: &mut Context<Self>) {
        let entry = match kind {
            Asset::Cpu => offline::CPU,
            Asset::Cuda => offline::CUDA,
            Asset::Model => return,
        };
        self.start_transfer(entry, kind, cx);
    }

    fn start_transfer(
        &mut self,
        entry: (&'static str, u64, &'static str),
        kind: Asset,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.model_transfer.is_some() {
            return;
        }
        let root = self.controller.plugin_directory().with_file_name("speech");
        self.plugins.studio.download_failed = false;
        let cancel = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        let mut progress = DownloadProgress::new(entry.1);
        progress.sample(0, Instant::now());
        self.plugins.model_transfer = Some(Transfer {
            cancel: cancel.clone(),
            bytes: bytes.clone(),
            progress,
            name: entry.0,
            kind,
        });
        let check = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            #[cfg(windows)]
            if kind != Asset::Model {
                return offline::install(&root, kind, &bytes, &check);
            }
            fetch(&root, entry, &bytes, &check)
        });
        let check = cancel.clone();
        cx.spawn(async move |owner, cx| {
            while !check.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if owner
                    .update(cx, |v, cx| {
                        if check.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Some(t) = &mut v.plugins.model_transfer {
                            t.progress
                                .sample(t.bytes.load(Ordering::Relaxed), Instant::now());
                        }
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
                if result.is_ok() {
                    if kind == Asset::Model {
                        v.select_downloaded_model(entry.0, cx);
                    }
                } else {
                    v.plugins.studio.download_failed = true;
                }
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
        let entry = *MODELS.iter().find(|m| m.0 == "ggml-base.bin").unwrap();
        fetch(dir.path(), entry, &progress, &AtomicBool::new(false)).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), entry.1);
        assert!(dir.path().join(entry.0).is_file());
    }
}
