//! Large, digest-pinned assets. Independent HTTP ranges share a single staging
//! file and the same progress counter. Drop all futures before a serial retry.
use super::*;
use reqwest::{Client, Response, StatusCode, header};
use std::io::{Read, Seek, SeekFrom};
use tempfile::NamedTempFile;

#[cfg(not(test))]
const MIN_PART: u64 = 4 * 1024 * 1024;
// Keep four distinct, multi-chunk responses without making loopback tests
// depend on hashing and writing 16 MiB per case before the HTTP deadline.
#[cfg(test)]
const MIN_PART: u64 = 256 * 1024;
pub(super) async fn download(
    client: &Client,
    url: &str,
    dir: &Path,
    entry: (&str, u64, &str),
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let parts = (entry.1 / MIN_PART).min(4);
    if parts > 1 {
        let bytes = entry.1.div_ceil(parts);
        let first = client
            .get(url)
            .header(header::RANGE, format!("bytes=0-{}", bytes - 1))
            .send()
            .await;
        match first {
            Ok(r) if r.status() == StatusCode::OK => {
                return store_model(r, dir, entry, progress, cancel).await;
            }
            Ok(r) if r.status() == StatusCode::PARTIAL_CONTENT => {
                let mut tmp = NamedTempFile::new_in(dir)?;
                if split(client, url, r, &tmp, entry.1, progress).await.is_ok() {
                    #[cfg(test)]
                    eprintln!("Verified HTTP ranges: {parts} parts, {} bytes", entry.1);
                    let mut hash = Sha256::new();
                    let mut buf = vec![0; 256 * 1024];
                    tmp.rewind()?;
                    loop {
                        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
                        let n = tmp.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        hash.update(&buf[..n]);
                    }
                    ensure!(
                        tmp.as_file().metadata()?.len() == entry.1
                            && hex::encode(hash.finalize()) == entry.2,
                        "Download checksum mismatch"
                    );
                    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
                    tmp.persist_noclobber(dir.join(entry.0))?;
                    return Ok(());
                }
            }
            _ => {}
        }
        progress.store(0, Ordering::Relaxed);
    }
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    let response = client.get(url).send().await?.error_for_status()?;
    store_model(response, dir, entry, progress, cancel).await
}
async fn split(
    client: &Client,
    url: &str,
    first: Response,
    tmp: &NamedTempFile,
    total: u64,
    progress: &AtomicU64,
) -> Result<()> {
    let parts = (total / MIN_PART).min(4);
    let bytes = total.div_ceil(parts);
    let etag = first
        .headers()
        .get(header::ETAG)
        .filter(|v| v.as_bytes().starts_with(b"\""))
        .cloned();
    let mut first = Some(first);
    let jobs = (0..parts).map(|index| {
        let initial = first.take();
        let etag = etag.clone();
        async move {
            let start = index * bytes;
            let end = (start + bytes).min(total) - 1;
            let mut response = if let Some(initial) = initial {
                initial
            } else {
                let mut req = client
                    .get(url)
                    .header(header::RANGE, format!("bytes={start}-{end}"));
                if let Some(tag) = etag {
                    req = req.header(header::IF_RANGE, tag);
                }
                req.send().await?
            };
            ensure!(
                response.status() == StatusCode::PARTIAL_CONTENT
                    && response
                        .headers()
                        .get(header::CONTENT_RANGE)
                        .and_then(|h| h.to_str().ok())
                        == Some(format!("bytes {start}-{end}/{total}").as_str()),
                "Unexpected byte range"
            );
            let mut file = tmp.reopen()?;
            file.seek(SeekFrom::Start(start))?;
            let mut left = end - start + 1;
            while let Some(chunk) = response.chunk().await? {
                let n = chunk.len() as u64;
                ensure!(n <= left, "Oversized range");
                file.write_all(&chunk)?;
                progress.fetch_add(n, Ordering::Relaxed);
                left -= n;
            }
            ensure!(left == 0, "Truncated range");
            Ok::<_, anyhow::Error>(())
        }
    });
    futures_util::future::try_join_all(jobs).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };
    // Hold each response body until every Range request has arrived. A serial
    // implementation cannot pass the four-way case.
    fn exercise(parts: u64, malformed: bool, corrupt: bool) -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/model", listener.local_addr()?);
        let total = 4 * MIN_PART;
        let server = thread::spawn(move || -> Result<()> {
            let mut streams = vec![];
            for i in 0..parts {
                let (mut stream, _) = listener.accept()?;
                stream.set_read_timeout(Some(Duration::from_secs(3)))?;
                stream.set_write_timeout(Some(Duration::from_secs(3)))?;
                let mut req = String::new();
                for line in BufReader::new(&stream).lines() {
                    let line = line?;
                    if line.is_empty() {
                        break;
                    }
                    req.push_str(&line.to_lowercase());
                }
                if malformed && i == 0 {
                    write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 9-9/{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )?;
                    continue;
                }
                if parts == 4 {
                    let n = (0..4)
                        .find(|&n| {
                            req.contains(&format!(
                                "range: bytes={}-{}",
                                n * MIN_PART,
                                (n + 1) * MIN_PART - 1
                            ))
                        })
                        .unwrap();
                    if n > 0 {
                        assert!(req.contains("if-range: \"abc\""));
                    }
                    write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{total}\r\nETag: \"abc\"\r\nContent-Length: {MIN_PART}\r\nConnection: close\r\n\r\n",
                        n * MIN_PART,
                        (n + 1) * MIN_PART - 1
                    )?;
                    streams.push((stream, n));
                } else {
                    assert_eq!(req.contains("range: bytes="), !malformed);
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                    )?;
                    for i in 0..4 {
                        stream.write_all(&vec![i; MIN_PART as usize])?;
                    }
                }
            }
            for (mut stream, n) in streams.into_iter().rev() {
                stream.write_all(&vec![n as u8; MIN_PART as usize])?;
            }
            Ok(())
        });
        let mut hash = Sha256::new();
        for n in 0..4 {
            hash.update(vec![n; MIN_PART as usize]);
        }
        let digest = if corrupt {
            String::new()
        } else {
            hex::encode(hash.finalize())
        };
        let dir = tempfile::tempdir()?;
        let progress = AtomicU64::new(0);
        let cancel = AtomicBool::new(false);
        let result = interruptible(&cancel, async {
            let client = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(6))
                .build()?;
            download(
                &client,
                &url,
                dir.path(),
                ("model", total, &digest),
                &progress,
                &cancel,
            )
            .await
        });
        if corrupt {
            assert_eq!(
                result.unwrap_err().to_string(),
                "Download checksum mismatch"
            );
        } else {
            result?;
        }
        server.join().unwrap()?;
        assert_eq!(progress.load(Ordering::Relaxed), total);
        assert_eq!(dir.path().join("model").exists(), !corrupt);
        assert_eq!(
            std::fs::read_dir(dir.path())?.count(),
            usize::from(!corrupt)
        );
        Ok(())
    }
    #[test]
    fn parallel_ranges() -> Result<()> {
        exercise(4, false, false)
    }
    #[test]
    fn ignored_ranges() -> Result<()> {
        exercise(1, false, false)
    }
    #[test]
    fn invalid_range_falls_back() -> Result<()> {
        exercise(2, true, false)
    }
    #[test]
    fn bad_digest_is_not_installed() -> Result<()> {
        exercise(4, false, true)
    }
}
