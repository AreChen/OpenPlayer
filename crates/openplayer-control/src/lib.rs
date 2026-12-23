//! Local, per-profile request transport. The desktop is the only authority.
//! One connection carries one request. Dropping it also cancels queued work.
pub mod catalog;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    runtime::Builder,
    sync::{mpsc, oneshot},
    time::timeout,
};

const SESSIONS: &str = "ai-sessions";
const REVISION: &str = "ai-tools.revision";
pub const MAX_REQUEST: usize = 1024 * 1024;
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(120);

/// Launch needs an explicit saved opt-in even when no desktop is listening.
/// The desktop still checks every request, including private playback.
pub fn launch_enabled(profile: &Path) -> bool {
    #[derive(Deserialize)]
    struct Policy {
        enabled: bool,
    }
    fs::read(profile.join("control.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<Policy>(&data).ok())
        .is_some_and(|policy| policy.enabled)
}

/// Only a cache invalidation hint. Every tool request still reads and authenticates
/// against the current session, even when its timestamp hasn't changed.
pub fn tools_revision(profile: &Path) -> Option<SystemTime> {
    fs::metadata(profile.join(REVISION)).ok()?.modified().ok()
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "method", deny_unknown_fields)]
pub enum Request {
    List,
    Call { name: String, arguments: Value },
}
pub type Reply = Result<Value, String>;
pub struct Call {
    pub request: Request,
    pub response: oneshot::Sender<Reply>,
    /// A close must not tear down IPC before the bridge acknowledges the reply.
    pub delivered: Option<oneshot::Receiver<()>>,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Address {
    name: String,
    secret: String,
    pid: u32,
}

fn nonce() -> io::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("no entropy"))?;
    Ok(hex::encode(bytes))
}

impl Address {
    #[cfg(windows)]
    fn endpoint(&self) -> String {
        format!(r"\\.\pipe\OpenPlayer-{}", self.name)
    }
    #[cfg(unix)]
    fn endpoint(&self) -> PathBuf {
        Path::new("/tmp")
            .join(format!("OpenPlayer-{}", &self.name[..32]))
            .join("ipc")
    }
}
/// Instance IDs are public routing keys, independent of IPC endpoint credentials.
/// Never construct a path from a client-supplied ID.
pub struct Session {
    pub id: String,
    address: Address,
}
impl Session {
    pub fn pid(&self) -> u32 {
        self.address.pid
    }
    pub fn list(profile: &Path) -> io::Result<Vec<Self>> {
        let dir = match fs::read_dir(profile.join(SESSIONS)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            other => other?,
        };
        let mut sessions = Vec::new();
        for entry in dir {
            let entry = entry?;
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if id.len() != 32
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let file = match fs::File::open(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                other => other?,
            };
            // The owner holds a shared lock from publication until exit. A crash
            // releases it too, without needing PID reuse or process-name guesses.
            match file.try_lock() {
                Ok(()) => {
                    let _ = fs::remove_file(path);
                    continue;
                }
                Err(fs::TryLockError::WouldBlock) => {}
                Err(fs::TryLockError::Error(e)) => return Err(e),
            }
            let address: Address = serde_json::from_reader(io::Read::take(file, 4096))?;
            if [&address.name, &address.secret]
                .iter()
                .any(|v| v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            sessions.push(Self {
                id: id.to_owned(),
                address,
            });
        }
        sessions.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(sessions)
    }

    pub async fn exchange(&self, request: Request) -> io::Result<Reply> {
        exchange(&self.address, request).await
    }
}

struct Registration {
    profile: PathBuf,
    path: PathBuf,
    address: Address,
    _lease: fs::File,
}
impl Drop for Registration {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        touch(&self.profile);
        #[cfg(unix)]
        {
            let path = self.address.endpoint();
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir(path.parent().unwrap());
        }
    }
}

pub struct Server {
    stop: Option<oneshot::Sender<()>>,
    changes: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
impl Server {
    /// Coalesce changes without doing any filesystem work on the caller's thread.
    pub fn tools_changed(&self) {
        let _ = self.changes.try_send(());
    }

    pub fn start(profile: &Path) -> io::Result<(Self, mpsc::Receiver<Call>)> {
        fs::create_dir_all(profile.join(SESSIONS))?;
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let guard = runtime.enter();
        let address = Address {
            name: nonce()?,
            secret: nonce()?,
            pid: std::process::id(),
        };
        let endpoint = address.endpoint();
        #[cfg(windows)]
        let listener = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(true)
            .create(&endpoint)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(endpoint.parent().unwrap())?;
        }
        #[cfg(unix)]
        let listener = UnixListener::bind(&endpoint)?;
        drop(guard);
        let mut temp = tempfile::NamedTempFile::new_in(profile)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        temp.write_all(&serde_json::to_vec(&address)?)?;
        temp.as_file().lock_shared()?;
        let path = profile
            .join(SESSIONS)
            .join(format!("{}.json", &nonce()?[..32]));
        let registration = Registration {
            profile: profile.to_owned(),
            address,
            _lease: temp.persist_noclobber(&path)?,
            path,
        };
        touch(profile);
        let (changes, changed) = mpsc::channel(1);
        let (stop, mut stopping) = oneshot::channel();
        let (tx, rx) = mpsc::channel(16);
        let worker=thread::Builder::new().name("openplayer-ipc".into()).spawn(move||{
            let registration_guard=registration;
            let secret=registration_guard.address.secret.clone();
            runtime.block_on(async move{
                tokio::spawn(mark_changes(registration_guard.profile.clone(), changed));
                let slots=std::sync::Arc::new(tokio::sync::Semaphore::new(16));
                #[cfg(windows)]
                let mut listener=listener;
                loop{
                    #[cfg(unix)]
                    let stream=tokio::select!{
                        _=&mut stopping=>break,
                        result=listener.accept()=>match result { Ok((stream,_))=>stream,Err(_)=>break }
                    };
                    #[cfg(windows)]
                    let stream={
                        tokio::select!{
                            _=&mut stopping=>break,
                            result=listener.connect()=>if result.is_err(){break}
                        }
                        let Ok(next)=ServerOptions::new().reject_remote_clients(true).create(&endpoint) else {break};
                        std::mem::replace(&mut listener,next)
                    };
                    let Ok(permit)=slots.clone().try_acquire_owned() else{continue};
                    let secret=secret.clone();
                    let sender=tx.clone();
                    tokio::spawn(async move{
                        let _permit=permit;
                        let _=timeout(WAIT,serve(stream,secret,sender)).await;
                    });
                }
            });
        })?;
        Ok((
            Self {
                stop: Some(stop),
                changes,
                worker: Some(worker),
            },
            rx,
        ))
    }
}

fn touch(profile: &Path) {
    if let Ok(file) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(profile.join(REVISION))
    {
        let _ = file.set_modified(SystemTime::now());
    }
}
async fn mark_changes(profile: PathBuf, mut changes: mpsc::Receiver<()>) {
    while changes.recv().await.is_some() {
        touch(&profile);
    }
}

async fn receive<T: serde::de::DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> io::Result<T> {
    let size = stream.read_u32().await? as usize;
    if size > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
async fn send(
    stream: &mut (impl AsyncWrite + Unpin),
    data: &impl Serialize,
    max: usize,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    if bytes.len() > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await
}

async fn serve(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    secret: String,
    tx: mpsc::Sender<Call>,
) -> io::Result<()> {
    let (token, request): (String, Request) =
        timeout(Duration::from_secs(4), receive(&mut stream, MAX_REQUEST)).await??;
    if token != secret {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (response, rx) = oneshot::channel();
    let (ack, delivered) = if matches!(&request,Request::Call{name,..} if name=="player_close") {
        let (tx, rx) = oneshot::channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };
    let reply = if tx
        .try_send(Call {
            request,
            response,
            delivered,
        })
        .is_err()
    {
        Err("OpenPlayer is busy".into())
    } else {
        tokio::select! {
            _=stream.read_u8()=>return Ok(()),
            result=rx=>result.unwrap_or_else(|_|Err("Cancelled".into()))
        }
    };
    send(&mut stream, &reply, MAX_RESPONSE).await?;
    // A Windows named pipe can discard buffered writes when the server closes.
    if let Ok(Ok(1)) = timeout(Duration::from_secs(2), stream.read_u8()).await
        && let Some(ack) = ack
    {
        let _ = ack.send(());
    }
    Ok(())
}

async fn exchange(address: &Address, request: Request) -> io::Result<Reply> {
    let endpoint = address.endpoint();
    timeout(WAIT, async move {
        #[cfg(windows)]
        let mut stream = {
            let mut tries = 0;
            loop {
                match ClientOptions::new().open(&endpoint) {
                    Ok(pipe) => break pipe,
                    Err(e) if e.raw_os_error() == Some(231) && tries < 50 => {
                        tries += 1;
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        #[cfg(unix)]
        let mut stream = UnixStream::connect(endpoint).await?;
        send(&mut stream, &(&address.secret, request), MAX_REQUEST).await?;
        let response = receive(&mut stream, MAX_RESPONSE).await?;
        let _ = stream.write_u8(1).await;
        Ok(response)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn tool_changes_are_visible_without_requests_or_replacing_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        assert!(tools_revision(profile).is_none());
        let (server, mut receiver) = Server::start(profile).unwrap();
        let registration = Session::list(profile).unwrap().remove(0).id;
        let initial = tools_revision(profile).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        server.tools_changed();
        timeout(Duration::from_secs(3), async {
            while tools_revision(profile) == Some(initial) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(registration, Session::list(profile).unwrap().remove(0).id);
        assert!(receiver.try_recv().is_err());
        drop(server);
        assert!(Session::list(profile).unwrap().is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn scoped_round_trip_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        assert!(Session::list(profile).unwrap().is_empty());
        let (server, mut receiver) = Server::start(profile).unwrap();
        let first = Session::list(profile).unwrap().remove(0);
        let (result, ()) = tokio::join!(first.exchange(Request::List), async {
            let call = receiver.recv().await.unwrap();
            assert!(matches!(call.request, Request::List));
            call.response.send(Ok(Value::Bool(true))).unwrap();
        });
        assert_eq!(result.unwrap().unwrap(), Value::Bool(true));
        let (second, mut other) = Server::start(profile).unwrap();
        assert_eq!(Session::list(profile).unwrap().len(), 2);
        drop(server);
        let remaining = Session::list(profile).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_ne!(remaining[0].id, first.id);
        drop(second);
        assert!(other.recv().await.is_none());
        assert!(Session::list(profile).unwrap().is_empty());
    }
}
