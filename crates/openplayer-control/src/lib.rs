//! Local, per-profile request transport. The desktop is the only authority.
//! One connection carries one request. Dropping it also cancels queued work.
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

const FILE: &str = "ai-session.json";
pub const MAX_REQUEST: usize = 1024 * 1024;
const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(120);

/// Only a cache invalidation hint. Every tool request still reads and authenticates
/// against the current session, even when its timestamp hasn't changed.
pub fn tools_revision(profile: &Path) -> Option<SystemTime> {
    fs::metadata(profile.join(FILE)).ok()?.modified().ok()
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
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Address {
    name: String,
    secret: String,
}

fn nonce() -> io::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("no entropy"))?;
    Ok(hex::encode(bytes))
}

impl Address {
    fn read(profile: &Path) -> io::Result<Self> {
        let data = fs::read(profile.join(FILE))?;
        let address: Self = serde_json::from_slice(&data)?;
        if [&address.name, &address.secret]
            .iter()
            .any(|v| v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(address)
    }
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
struct Registration(PathBuf, Address);
impl Drop for Registration {
    fn drop(&mut self) {
        if Address::read(&self.0).as_ref().ok() == Some(&self.1) {
            let _ = fs::remove_file(self.0.join(FILE));
        }
        #[cfg(unix)]
        {
            let path = self.1.endpoint();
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
        fs::create_dir_all(profile)?;
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let guard = runtime.enter();
        let address = Address {
            name: nonce()?,
            secret: nonce()?,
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
        let registration = Registration(profile.to_owned(), address);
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
        temp.write_all(&serde_json::to_vec(&registration.1)?)?;
        temp.persist(profile.join(FILE))?;
        let (changes, changed) = mpsc::channel(1);
        let (stop, mut stopping) = oneshot::channel();
        let (tx, rx) = mpsc::channel(16);
        let worker=thread::Builder::new().name("openplayer-ipc".into()).spawn(move||{
            let registration_guard=registration;
            let secret=registration_guard.1.secret.clone();
            runtime.block_on(async move{
                tokio::spawn(mark_changes(registration_guard.0.join(FILE), registration_guard.1.name.clone(), changed));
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

// A persistent handle would block Windows from replacing the registration on restart.
async fn mark_changes(path: PathBuf, session: String, mut changes: mpsc::Receiver<()>) {
    while changes.recv().await.is_some() {
        if let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(&path)
            && let Ok(address) = serde_json::from_reader::<_, Address>(io::BufReader::new(&file))
            && address.name == session
        {
            let _ = file.set_modified(SystemTime::now());
        }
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
    let reply = if tx.try_send(Call { request, response }).is_err() {
        Err("OpenPlayer is busy".into())
    } else {
        tokio::select! {
            _=stream.read_u8()=>return Ok(()),
            result=rx=>result.unwrap_or_else(|_|Err("Cancelled".into()))
        }
    };
    send(&mut stream, &reply, MAX_RESPONSE).await?;
    // A Windows named pipe can discard buffered writes when the server closes.
    let _ = timeout(Duration::from_secs(2), stream.read_u8()).await;
    Ok(())
}

pub async fn exchange(profile: &Path, request: Request) -> io::Result<Reply> {
    let address = Address::read(profile)?;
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
        send(&mut stream, &(address.secret, request), MAX_REQUEST).await?;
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
        let registration = fs::read(profile.join(FILE)).unwrap();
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
        assert_eq!(registration, fs::read(profile.join(FILE)).unwrap());
        assert!(receiver.try_recv().is_err());
        drop(server);
        assert!(tools_revision(profile).is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn scoped_round_trip_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path();
        assert!(exchange(profile, Request::List).await.is_err());
        let (server, mut receiver) = Server::start(profile).unwrap();
        let (result, ()) = tokio::join!(exchange(profile, Request::List), async {
            let call = receiver.recv().await.unwrap();
            assert!(matches!(call.request, Request::List));
            call.response.send(Ok(Value::Bool(true))).unwrap();
        });
        assert_eq!(result.unwrap().unwrap(), Value::Bool(true));
        let (second, mut other) = Server::start(profile).unwrap();
        drop(server);
        assert!(profile.join(FILE).exists());
        drop(second);
        assert!(other.recv().await.is_none());
        assert!(!profile.join(FILE).exists());
    }
}
