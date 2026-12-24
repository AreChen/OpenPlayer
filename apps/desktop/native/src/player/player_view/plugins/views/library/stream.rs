//! One short-lived loopback listener per active stream. Only the player sees
//! its capability URL. The upstream credentials and signed URLs stay here.
use anyhow::{Context, Result, anyhow, ensure};
use openplayer_sources::Stream;
use reqwest::{
    Client, Method, StatusCode, Url,
    header::{self, HeaderMap, HeaderName, HeaderValue},
    redirect,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
    task::JoinSet,
    time::timeout,
};

const MAX_PLAYLIST: usize = 4 * 1024 * 1024;
const MAX_ROUTES: usize = 65_536;
const MAX_REQUEST: usize = 16 * 1024;

/// Only a live media-library relay can issue a speech input. Never accept a
/// URL supplied by a guest or infer trust from a loopback hostname.
#[derive(Clone)]
pub(in crate::player::player_view::plugins) struct AudioRelay(String);

impl AudioRelay {
    pub(in crate::player::player_view::plugins) fn url(&self) -> &str {
        &self.0
    }
}

pub(in crate::player::player_view::plugins) struct Relay {
    url: String,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Relay {
    pub fn start(stream: Stream) -> Result<Self> {
        let url = Url::parse(&stream.url).map_err(|_| anyhow!("Invalid stream address"))?;
        ensure!(valid(&url), "Invalid stream address");
        let mut auth = HeaderMap::new();
        for (key, value) in stream.headers {
            let name = HeaderName::from_bytes(key.as_bytes())?;
            ensure!(
                matches!(
                    name.as_str(),
                    "authorization" | "cookie" | "x-emby-token" | "x-mediabrowser-token"
                ),
                "Invalid stream header"
            );
            let mut value = HeaderValue::from_str(&value)?;
            value.set_sensitive(true);
            auth.insert(name, value);
        }
        let protected = !auth.is_empty();
        let origin = url.origin();
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(45))
            .referer(false)
            .redirect(redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() > 5
                    || !valid(attempt.url())
                    || (protected && attempt.url().origin() != origin)
                {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|_| anyhow!("Cannot initialize stream client"))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let host = listener.local_addr()?.to_string();
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(|_| anyhow!("Stream token unavailable"))?;
        let prefix = format!("/{}/", hex::encode(secret));
        let name = format!("media.{}", extension(&url));
        let local = format!("http://{host}{prefix}{name}");
        let state = Arc::new(Session {
            host,
            prefix,
            auth,
            client,
            routes: Mutex::new(Routes::new(name, url)),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let listener = {
            let _guard = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let (stop, mut stopped) = oneshot::channel();
        let worker = thread::Builder::new()
            .name("media-relay".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let mut connections = JoinSet::new();
                    loop {
                        tokio::select! {
                            biased;
                            _ = &mut stopped => break,
                            _ = connections.join_next(), if !connections.is_empty() => {},
                            accepted = listener.accept(), if connections.len() < 24 => {
                                let Ok((socket, _)) = accepted else { break };
                                let state = state.clone();
                                connections.spawn(async move { state.serve(socket).await });
                            }
                        }
                    }
                    // Dropping the JoinSet cancels in-flight reads and pending writes.
                });
                runtime.shutdown_background();
            })?;
        Ok(Self {
            url: local,
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    pub fn audio(&self) -> AudioRelay {
        AudioRelay(self.url.clone())
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn valid(url: &Url) -> bool {
    url.as_str().len() <= 8192
        && matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn extension(url: &Url) -> &str {
    let ext = url.path().rsplit('.').next().unwrap_or("");
    if matches!(
        ext.to_ascii_lowercase().as_str(),
        "m3u8"
            | "ts"
            | "m4s"
            | "m4a"
            | "mp4"
            | "mpeg"
            | "mkv"
            | "vtt"
            | "aac"
            | "ac3"
            | "webm"
            | "mp3"
            | "mov"
            | "flac"
            | "key"
    ) {
        ext
    } else {
        "bin"
    }
}

struct Session {
    host: String,
    prefix: String,
    client: Client,
    auth: HeaderMap,
    routes: Mutex<Routes>,
}

struct Routes {
    root: Arc<str>,
    entries: HashMap<Arc<str>, Url>,
    windows: HashMap<Arc<str>, Window>,
}

#[derive(Default)]
struct Window {
    current: HashSet<Arc<str>>,
    previous: HashSet<Arc<str>>,
}

impl Routes {
    fn new(name: String, url: Url) -> Self {
        let root: Arc<str> = name.into();
        Self {
            entries: HashMap::from([(root.clone(), url)]),
            root,
            windows: HashMap::new(),
        }
    }

    // Publish a complete, validated playlist atomically. Keep one distinct
    // previous window for late requests. VOD, master playlists, keys and maps
    // remain reachable until the referencing playlists themselves expire.
    fn publish(&mut self, key: &str, urls: HashMap<Arc<str>, Url>) -> Result<()> {
        ensure!(self.entries.contains_key(key), "Expired playlist");
        let old = self.windows.get(key);
        let current = urls.keys().cloned().collect();
        if old.is_some_and(|w| w.current == current) {
            return Ok(());
        }
        let update = Window {
            current,
            previous: old.map(|w| w.current.clone()).unwrap_or_default(),
        };
        // If the grace window would exceed the budget, retry with only the
        // current graph. Invalid or oversized refreshes leave old URLs usable.
        for grace in [true, false] {
            let mut keep = HashSet::new();
            let mut pending = vec![self.root.clone()];
            let mut bytes = 0;
            let mut edges = 0;
            while let Some(id) = pending.pop() {
                if !keep.insert(id.clone()) {
                    continue;
                }
                let url = urls
                    .get(&id)
                    .or_else(|| self.entries.get(&id))
                    .context("Unknown HLS route")?;
                bytes += url.as_str().len();
                let window = if id.as_ref() == key {
                    Some(&update)
                } else {
                    self.windows.get(&id)
                };
                if let Some(w) = window {
                    pending.extend(w.current.iter().cloned());
                    edges += w.current.len();
                    if grace {
                        pending.extend(w.previous.iter().cloned());
                        edges += w.previous.len();
                    }
                }
            }
            if keep.len() > MAX_ROUTES || bytes > MAX_PLAYLIST * 4 || edges > MAX_ROUTES * 2 {
                continue;
            }
            ensure!(keep.contains(key), "Expired playlist");
            self.entries.retain(|k, _| keep.contains(k));
            self.entries.extend(urls);
            self.windows.insert(Arc::from(key), update);
            self.windows.retain(|k, window| {
                if !grace {
                    window.previous = HashSet::new();
                }
                keep.contains(k)
            });
            return Ok(());
        }
        anyhow::bail!("HLS route limit exceeded")
    }
}

struct Request {
    method: Method,
    key: String,
    url: Url,
    range: Option<HeaderValue>,
}

impl Session {
    async fn request(&self, socket: &mut TcpStream) -> Result<Request> {
        let mut buffer = vec![0; MAX_REQUEST];
        let mut len = 0;
        loop {
            let count = socket.read(&mut buffer[len..]).await?;
            ensure!(count > 0, "Incomplete stream request");
            let old = len;
            len += count;
            if buffer[old.saturating_sub(3)..len]
                .windows(4)
                .any(|w| w == b"\r\n\r\n")
            {
                break;
            }
        }
        let mut slots = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut slots);
        ensure!(req.parse(&buffer[..len])?.is_complete());
        let method = match req.method {
            Some("GET") => Method::GET,
            Some("HEAD") => Method::HEAD,
            _ => anyhow::bail!("Invalid stream method"),
        };
        let key = req
            .path
            .and_then(|p| p.strip_prefix(&self.prefix))
            .context("Invalid stream path")?;
        let url = self
            .routes
            .lock()
            .unwrap()
            .entries
            .get(key)
            .cloned()
            .context("Unknown stream")?;
        let mut host = false;
        let mut range = None;
        for h in req.headers {
            if h.name.eq_ignore_ascii_case("Host") {
                ensure!(
                    !host && h.value == self.host.as_bytes(),
                    "Invalid relay host"
                );
                host = true;
            } else if h.name.eq_ignore_ascii_case("Range") {
                let bytes = h.value.strip_prefix(b"bytes=").context("Invalid range")?;
                ensure!(
                    range.is_none()
                        && bytes.len() <= 41
                        && bytes.len() >= 2
                        && bytes.iter().filter(|&&b| b == b'-').count() == 1
                        && bytes.iter().all(|b| b.is_ascii_digit() || *b == b'-')
                );
                range = Some(HeaderValue::from_bytes(h.value)?);
            }
        }
        ensure!(host, "Missing relay host");
        Ok(Request {
            method,
            key: key.to_owned(),
            url,
            range,
        })
    }

    async fn serve(&self, mut socket: TcpStream) {
        let Ok(Ok(req)) = timeout(Duration::from_secs(5), self.request(&mut socket)).await else {
            let _ = socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
            return;
        };
        let head = req.method == Method::HEAD;
        // Never copy upstream errors, URLs, redirects or cookies to the player.
        let Ok((headers, mut response, playlist)) = self.fetch(req).await else {
            let _ = socket
                .write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
            return;
        };
        if socket.write_all(headers.as_bytes()).await.is_err()
            || head
            || !response.status().is_success()
        {
            return;
        }
        if let Some(body) = playlist {
            let _ = socket.write_all(body.as_bytes()).await;
            return;
        }
        while let Ok(Some(data)) = response.chunk().await {
            if socket.write_all(&data).await.is_err() {
                break;
            }
        }
    }

    async fn fetch(&self, req: Request) -> Result<(String, reqwest::Response, Option<String>)> {
        let manifest = extension(&req.url).eq_ignore_ascii_case("m3u8");
        let head = req.method == Method::HEAD;
        let mut upstream = self
            .client
            .request(req.method, req.url)
            .headers(self.auth.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        // Rewritten playlists have a different length and are always sent whole.
        if !manifest && let Some(range) = req.range {
            upstream = upstream.header(header::RANGE, range);
        }
        let mut res = upstream.send().await?;
        let status = res.status();
        ensure!(!status.is_redirection(), "Rejected stream redirect");
        let content_type = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let hls = status.is_success()
            && (manifest
                || extension(res.url()).eq_ignore_ascii_case("m3u8")
                || content_type.to_ascii_lowercase().contains("mpegurl"));
        let mut headers = format!(
            "HTTP/1.1 {}\r\nConnection: close\r\nCache-Control: no-store\r\n",
            if hls { StatusCode::OK } else { status }
        );
        let mut playlist = None;
        if hls {
            headers.push_str("Content-Type: application/vnd.apple.mpegurl\r\n");
            if !head {
                let mut bytes = Vec::new();
                while let Some(chunk) = res.chunk().await? {
                    ensure!(bytes.len() + chunk.len() <= MAX_PLAYLIST);
                    bytes.extend_from_slice(&chunk);
                }
                let body = self.playlist(&req.key, res.url(), std::str::from_utf8(&bytes)?)?;
                headers.push_str(&format!("Content-Length: {}\r\n", body.len()));
                playlist = Some(body);
            }
        } else {
            if status.is_success() {
                for name in [
                    header::CONTENT_TYPE,
                    header::CONTENT_LENGTH,
                    header::ACCEPT_RANGES,
                ] {
                    if let Some(value) = res.headers().get(&name) {
                        headers.push_str(&format!("{name}: {}\r\n", value.to_str()?));
                    }
                }
            } else {
                headers.push_str("Content-Length: 0\r\n");
            }
            if let Some(value) = res.headers().get(header::CONTENT_RANGE) {
                headers.push_str(&format!("Content-Range: {}\r\n", value.to_str()?));
            }
        }
        headers.push_str("\r\n");
        Ok((headers, res, playlist))
    }

    // Return only opaque local paths. A player cannot append an arbitrary
    // relative path to a playlist URL and make an authenticated request.
    fn playlist(&self, key: &str, base: &Url, text: &str) -> Result<String> {
        let mut urls = HashMap::<Arc<str>, Url>::new();
        let mut bytes = 0;
        let mut register = |reference: &str| -> Result<String> {
            ensure!(!reference.is_empty() && reference.len() <= 8192);
            let url = base.join(reference)?;
            ensure!(valid(&url) && (self.auth.is_empty() || url.origin() == base.origin()));
            let id = format!(
                "{}.{}",
                hex::encode(Sha256::digest(url.as_str())),
                extension(&url)
            );
            if !urls.contains_key(id.as_str()) {
                // A small playlist may repeat references against a very long
                // base URL, and live playlists can refresh indefinitely.
                bytes += url.as_str().len();
                ensure!(urls.len() < MAX_ROUTES && bytes <= MAX_PLAYLIST * 4);
                urls.insert(Arc::from(id.as_str()), url);
            }
            Ok(format!("http://{}{}{id}", self.host, self.prefix))
        };
        let text = text.trim_start_matches('\u{feff}');
        ensure!(text.lines().next().map(str::trim) == Some("#EXTM3U"));
        let mut output = String::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('#') {
                let mut tail = line;
                while let Some((tag, rest)) = tail.split_once("URI=") {
                    let (uri, after) = rest
                        .strip_prefix('"')
                        .and_then(|s| s.split_once('"'))
                        .context("Invalid HLS URI")?;
                    output.push_str(tag);
                    output.push_str("URI=\"");
                    output.push_str(&register(uri)?);
                    output.push('"');
                    tail = after;
                }
                output.push_str(tail);
            } else if !line.is_empty() {
                output.push_str(&register(line)?);
            }
            output.push('\n');
            ensure!(output.len() <= MAX_PLAYLIST * 4);
        }
        self.routes.lock().unwrap().publish(key, urls)?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    fn client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap()
    }

    fn session(base: &Url) -> Session {
        Session {
            host: "127.0.0.1:1234".into(),
            prefix: "/test/".into(),
            client: Client::new(),
            auth: HeaderMap::new(),
            routes: Mutex::new(Routes::new("root".into(), base.clone())),
        }
    }

    #[test]
    fn sliding_live_playlist_reclaims_expired_routes() -> Result<()> {
        let base = Url::parse("https://example.invalid/stream/live.m3u8")?;
        let session = session(&base);
        // About 20 MiB of distinct upstream URLs over time. Keeping history
        // would exhaust the 16 MiB session budget at sequence 16357.
        let token = "x".repeat(980);
        for seq in 0..20_000 {
            let mut playlist = format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:{seq}\n");
            for part in seq..seq + 6 {
                playlist.push_str(&format!("#EXTINF:2.0,\n{part}.ts?token={token}\n"));
            }
            session.playlist("root", &base, &playlist)?;
        }
        let routes = session.routes.lock().unwrap();
        assert_eq!(routes.entries.len(), 8); // root, six current and one previous
        assert!(
            routes
                .entries
                .values()
                .any(|u| u.path().ends_with("/19998.ts"))
        );
        Ok(())
    }

    #[test]
    fn live_refresh_keeps_sibling_vod_and_rejects_partial_updates() -> Result<()> {
        let base = Url::parse("https://example.invalid/main.m3u8")?;
        let session = session(&base);
        let main = session.playlist("root", &base, "#EXTM3U\nlive.m3u8\nvod.m3u8")?;
        let keys: Vec<_> = main
            .lines()
            .skip(1)
            .map(|s| s.rsplit('/').next().unwrap())
            .collect();
        session.playlist(keys[1], &base, "#EXTM3U\nstart.ts\nend.ts\n#EXT-X-ENDLIST")?;
        for n in [0, 1, 2, 2] {
            let redirected = base.join(&format!("live.m3u8?expires={n}"))?;
            session.playlist(keys[0], &redirected, &format!(
                "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"{n}.key\"\n{n}.ts"
            ))?;
        }
        assert!(
            session
                .playlist(keys[0], &base, "#EXTM3U\npartial.ts\nfile:///invalid")
                .is_err()
        );
        let routes = session.routes.lock().unwrap();
        let paths: HashSet<_> = routes.entries.values().map(Url::path).collect();
        for path in [
            "/start.ts",
            "/end.ts",
            "/init.mp4",
            "/1.key",
            "/1.ts",
            "/2.key",
            "/2.ts",
        ] {
            assert!(paths.contains(path), "{path}");
        }
        for path in ["/0.ts", "/0.key", "/partial.ts"] {
            assert!(!paths.contains(path), "{path}");
        }
        Ok(())
    }

    #[test]
    fn speech_reads_selected_interval_from_authenticated_relay() -> Result<()> {
        use crate::player::player_view::plugins::speech::{Input, audio};
        use std::sync::atomic::AtomicBool;
        let origin = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let relay = Relay::start(Stream {
            url: format!(
                "http://{}/Videos/id/stream?static=true",
                origin.local_addr()?
            ),
            headers: vec![("X-Emby-Token".into(), "test-session".into())],
        })?;
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let upstream = thread::spawn(move || -> Result<()> {
            let n = 32000u32 * 3;
            let mut wav = b"RIFF".to_vec();
            wav.extend((n + 36).to_le_bytes());
            wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
            wav.extend(n.to_le_bytes());
            wav.resize(44 + 32000, 0);
            wav.resize(44 + 64000, 5);
            wav.resize(44 + n as usize, 0);
            origin.set_nonblocking(true)?;
            // Keep the origin available across the decoder's 15-second deadline.
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            let mut served = false;
            while !finished.load(std::sync::atomic::Ordering::Relaxed)
                && std::time::Instant::now() < deadline
            {
                let (mut socket, _) = match origin.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(Duration::from_secs(2)))?;
                let request = BufReader::new(&socket)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                ensure!(request.starts_with("GET /Videos/id/stream?static=true "));
                ensure!(
                    request
                        .to_ascii_lowercase()
                        .contains("x-emby-token: test-session")
                );
                let start = request
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.strip_suffix('-'))
                    .map(str::parse::<usize>)
                    .transpose()?
                    .unwrap_or(0);
                ensure!(start < wav.len());
                write!(
                    socket,
                    "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Type: audio/wav\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{}/{}\r\nContent-Length: {}\r\n\r\n",
                    wav.len() - 1,
                    wav.len(),
                    wav.len() - start
                )?;
                let _ = socket.write_all(&wav[start..]);
                served = true;
            }
            ensure!(served);
            Ok(())
        });
        let input = Input::Relay(relay.audio());
        let decoded = audio(&input, 1000, 2000, 1, &AtomicBool::new(false));
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        upstream.join().unwrap()?;
        let pcm = decoded?;
        assert!(
            (61000..66000).contains(&pcm.len()),
            "{} hex bytes",
            pcm.len()
        );
        assert!(pcm[16000..48000] == "05".repeat(16000));
        assert!(audio(&input, 0, 1000, 1, &AtomicBool::new(true)).is_err());
        assert!(
            audio(
                &Input::File(relay.url().to_owned()),
                0,
                1000,
                1,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        Ok(())
    }

    fn fixture(path: &str, replies: Vec<String>) -> (Relay, thread::JoinHandle<Vec<String>>) {
        let origin = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = Stream {
            url: format!(
                "http://{}{path}?sig=temporary",
                origin.local_addr().unwrap()
            ),
            headers: vec![("Authorization".into(), "Bearer only-upstream".into())],
        };
        let worker = thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (mut socket, _) = origin.accept().unwrap();
                    let request = BufReader::new(&socket)
                        .lines()
                        .map_while(Result::ok)
                        .take_while(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    socket.write_all(reply.as_bytes()).unwrap();
                    request
                })
                .collect()
        });
        (Relay::start(stream).unwrap(), worker)
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn relay_forwards_head_and_seek_and_closes_on_drop() {
        let (relay, upstream) = fixture("/private/movie.mp4", vec![
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 10\r\nAccept-Ranges: bytes\r\n\r\n".into(),
            "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/10\r\nSet-Cookie: private\r\n\r\n345".into(),
        ]);
        let client = client();
        let url = relay.url().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert!(!url.contains("private") && !url.contains("temporary"));
        assert_eq!(client.post(&url).send().unwrap().status(), 404);
        assert_eq!(
            client.get(format!("{url}/other")).send().unwrap().status(),
            404
        );
        let head = client.head(&url).send().unwrap();
        assert_eq!(head.headers()[header::CONTENT_LENGTH], "10");
        let result = client
            .get(&url)
            .header(header::RANGE, "bytes=3-5")
            .header(header::AUTHORIZATION, "untrusted")
            .send()
            .unwrap();
        assert_eq!(result.status(), 206);
        assert_eq!(result.headers()[header::CONTENT_RANGE], "bytes 3-5/10");
        assert!(!result.headers().contains_key(header::SET_COOKIE));
        assert_eq!(result.text().unwrap(), "345");
        let requests = upstream.join().unwrap();
        assert!(requests[0].starts_with("HEAD /private/movie.mp4?sig=temporary "));
        assert!(requests[1].to_lowercase().contains("range: bytes=3-5"));
        assert!(
            requests
                .iter()
                .all(|s| s.contains("Bearer only-upstream") && !s.contains("untrusted"))
        );
        drop(relay);
        assert!(client.get(url).send().is_err());
    }

    #[test]
    fn dropping_relay_cancels_in_flight_transfer() {
        use std::io::Read;

        let origin = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let relay = Relay::start(Stream {
            url: format!("http://{}/slow", origin.local_addr().unwrap()),
            headers: vec![],
        })
        .unwrap();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = origin.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            for line in BufReader::new(&socket).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\npartial")
                .unwrap();
            let mut buf = [0];
            match socket.read(&mut buf) {
                Ok(0) => (),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
                other => panic!("transfer was not closed: {other:?}"),
            }
        });
        let mut response = client().get(relay.url()).send().unwrap();
        let mut bytes = [0; 7];
        response.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"partial");
        drop(relay);
        upstream.join().unwrap();
    }

    #[test]
    fn relay_rewrites_nested_hls_segments_and_uri_attributes() {
        let (relay, upstream) = fixture(
            "/Videos/master.m3u8",
            vec![
                ok("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\nhls/main.m3u8?token=master\n"),
                ok(
                    "#EXTM3U\n#EXT-X-MAP:URI=\"../init.mp4?token=init\"\n#EXTINF:2,\ns1.m4s?token=segment\n#EXT-X-ENDLIST\n",
                ),
                ok("init"),
                ok("part"),
            ],
        );
        let get = |url: &str| {
            client()
                .get(url)
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .unwrap()
        };
        let master = get(relay.url());
        let list = get(master.lines().last().unwrap());
        for text in [&master, &list] {
            assert!(text.starts_with("#EXTM3U\n"));
            assert!(!text.contains("token") && !text.contains("Videos"));
        }
        assert_eq!(get(list.split('"').nth(1).unwrap()), "init");
        assert_eq!(get(list.lines().nth(3).unwrap()), "part");
        let requests = upstream.join().unwrap();
        assert!(requests[2].starts_with("GET /Videos/init.mp4?token=init "));
        assert!(requests[3].starts_with("GET /Videos/hls/s1.m4s?token=segment "));
        assert!(requests.iter().all(|s| s.contains("Bearer only-upstream")));
    }

    #[test]
    fn authenticated_redirect_and_manifest_cannot_change_origin() {
        let sink = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let foreign = format!("http://{}/stolen", sink.local_addr().unwrap());
        let (relay, upstream) = fixture(
            "/list.m3u8",
            vec![
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: {foreign}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                ),
                ok(&format!("#EXTM3U\n{foreign}\n")),
            ],
        );
        for _ in 0..2 {
            let res = client().get(relay.url()).send().unwrap();
            assert_eq!(res.status(), 502);
            assert!(!res.headers().contains_key(header::LOCATION));
            assert!(res.bytes().unwrap().is_empty());
        }
        upstream.join().unwrap();
        sink.set_nonblocking(true).unwrap();
        assert!(sink.accept().is_err());
    }
}

#[test]
#[ignore = "requires OPENPLAYER_CLIP_SOURCE and FFmpeg"]
fn real_video_export_authenticated_seek() -> Result<()> {
    use crate::player::capture::{Excerpt, export};
    use openplayer_plugin_sdk::{RecordingAcceleration, VideoExport};
    use std::{
        io::{BufRead, BufReader, Write},
        sync::atomic::{AtomicBool, Ordering},
    };
    let video =
        std::fs::read(std::env::var_os("OPENPLAYER_CLIP_SOURCE").context("video required")?)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let relay = Relay::start(Stream {
        url: format!("http://{}/video.mp4", listener.local_addr()?),
        headers: vec![("X-Emby-Token".into(), "test-session".into())],
    })?;
    listener.set_nonblocking(true)?;
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let origin = thread::spawn(move || -> Result<bool> {
        let mut seek = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !finished.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            let Ok((mut socket, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(Duration::from_secs(3)))?;
            socket.set_write_timeout(Some(Duration::from_secs(3)))?;
            let req = BufReader::new(&socket)
                .lines()
                .map_while(Result::ok)
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_ascii_lowercase();
            ensure!(req.contains("x-emby-token: test-session"));
            let offset = req
                .lines()
                .find_map(|l| l.strip_prefix("range: bytes="))
                .and_then(|s| s.split_once('-'))
                .and_then(|(s, _)| s.parse::<usize>().ok())
                .unwrap_or(0);
            ensure!(offset < video.len());
            seek |= offset > 0;
            write!(
                socket,
                "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {offset}-{}/{}\r\nContent-Length: {}\r\n\r\n",
                video.len() - 1,
                video.len(),
                video.len() - offset
            )?;
            let _ = socket.write_all(&video[offset..]);
        }
        Ok(seek)
    });
    let range = Excerpt {
        start_ms: 11000,
        end_ms: 12300,
        progress: Arc::default(),
    };
    let dir = tempfile::tempdir()?;
    let spec = VideoExport {
        acceleration: RecordingAcceleration::Software,
        width: Some(320),
        ..Default::default()
    };
    let probe = crate::player::media_info::probe_relay(relay.url())?;
    ensure!(probe.video.is_some() && probe.duration_seconds.is_some_and(|d| d > 12.3));
    let frame = export::preview(
        export::Input::Relay(relay.url()),
        4300,
        &AtomicBool::new(false),
    )?;
    ensure!(frame.dimensions() == (640, 360) && frame.pixels().any(|p| p.0[0] > 60));
    let result = export::export(
        export::Input::Relay(relay.url()),
        dir.path(),
        &spec,
        &range,
        &export::Control::default(),
    );
    done.store(true, Ordering::Relaxed);
    let seek = origin.join().unwrap()?;
    ensure!(
        result?.metadata()?.len() > 0 && seek,
        "Missing network range request"
    );
    Ok(())
}
