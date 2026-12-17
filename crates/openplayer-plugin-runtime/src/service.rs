//! External service workers. No code runs during package discovery.
use super::{PluginRegistry, Runtime};
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_sdk::{Permission, service::*};
use std::{
    io::BufReader,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    time::{Duration, Instant},
};

pub(super) fn validate(bytes: &[u8]) -> Result<(), String> {
    let pe = bytes
        .get(60..64)
        .map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize)
        .and_then(|off| bytes.get(off..))
        .and_then(|header| header.get(..26))
        .ok_or("invalid service executable")?;
    if !bytes.starts_with(b"MZ")
        || !pe.starts_with(b"PE\0\0\x64\x86")
        || pe[23] & 0x20 != 0
        || pe[24..26] != [11, 2]
    {
        return Err("expected a Windows x64 service executable".into());
    }
    Ok(())
}

pub struct Worker {
    child: Option<Child>,
    #[cfg(windows)]
    job: Job,
    directory: Option<tempfile::TempDir>,
    input: SyncSender<Request>,
    output: Receiver<Result<Frame>>,
    pending: Option<(u64, Instant)>,
    permissions: Vec<Permission>,
}

impl PluginRegistry {
    pub fn start_service(&self, id: &str, approved: &str) -> Result<Worker> {
        ensure!(
            cfg!(all(windows, target_arch = "x86_64")),
            "Windows x64 is required"
        );
        let package = self.packages.get(id).context("Missing service")?;
        ensure!(
            package.approval_key == approved && package.manifest.runtime == Some(Runtime::Service),
            "unapproved service"
        );
        let code = if let Some(bytes) = &package.native {
            bytes.clone()
        } else {
            let path = self.files.get(id).context("Service package missing")?;
            let files = super::read_package(path, false).map_err(anyhow::Error::msg)?;
            let checked = super::Package::new(files.manifest, files.module, files.skill, false)
                .map_err(anyhow::Error::msg)?;
            ensure!(
                checked.approval_key == approved,
                "Service changed. Rescan and approve it again."
            );
            checked.native.context("No service program")?
        };
        let directory = tempfile::Builder::new().prefix("op-service-").tempdir()?;
        let path = directory.path().join("worker.exe");
        std::fs::write(&path, &code)?;
        drop(code);
        let mut cmd = Command::new(path);
        cmd.current_dir(directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_clear();
        for name in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "LANG",
            "SystemDrive",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd.spawn().context("Start service")?;
        #[cfg(windows)]
        let job = Job::attach(&mut child).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?;
        let mut writer = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (input, rx) = mpsc::sync_channel::<Request>(1);
        let (tx, output) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            while let Ok(req) = rx.recv() {
                let result = (|| {
                    send(&mut writer, &req, MAX_REQUEST)?;
                    let streaming = req.options.get(STREAM_CUES).is_some_and(|v| v == "1");
                    for n in 0..=MAX_PROGRESS {
                        let frame: Frame =
                            receive(&mut reader, MAX_RESPONSE)?.context("Service exited")?;
                        match &frame {
                            Frame::Complete(reply) => {
                                ensure!(reply.id == req.id, "Unexpected service response ID");
                                return Ok(frame);
                            }
                            Frame::Progress { id, .. } => {
                                ensure!(
                                    streaming && *id == req.id && n < MAX_PROGRESS,
                                    "Unexpected progress frame"
                                );
                                tx.send(Ok(frame))
                                    .map_err(|_| anyhow::anyhow!("Service stopped"))?;
                            }
                        }
                    }
                    bail!("Too many service frames")
                })();
                let stop = result.is_err();
                if tx.send(result).is_err() || stop {
                    break;
                }
            }
        });
        Ok(Worker {
            child: Some(child),
            #[cfg(windows)]
            job,
            directory: Some(directory),
            input,
            output,
            pending: None,
            permissions: package.manifest.permissions.clone(),
        })
    }
}

impl Worker {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn submit(&mut self, req: Request) -> Result<()> {
        ensure!(!self.busy(), "service busy");
        authorize(&self.permissions, &req)?;
        let id = req.id;
        self.input
            .try_send(req)
            .map_err(|_| anyhow::anyhow!("Service unavailable"))?;
        self.pending = Some((id, Instant::now()));
        Ok(())
    }
    pub fn poll(&mut self) -> Result<Option<Reply>> {
        let mut batch: Option<Reply> = None;
        for _ in 0..16 {
            let Some(mut reply) = self.poll_next()? else {
                break;
            };
            if let Some(current) = &mut batch {
                current.cues.append(&mut reply.cues);
                current.message = reply.message;
                current.error = reply.error;
            } else {
                batch = Some(reply);
            }
            if !self.busy() {
                break;
            }
        }
        Ok(batch)
    }
    fn poll_next(&mut self) -> Result<Option<Reply>> {
        match self.output.try_recv() {
            Ok(response) => {
                let reply = match response? {
                    Frame::Complete(reply) => {
                        self.pending = None;
                        reply
                    }
                    Frame::Progress { id, progress } => Reply {
                        id,
                        cues: vec![progress],
                        ..Default::default()
                    },
                };
                ensure!(
                    reply.cues.is_empty() || self.permissions.contains(&Permission::SubtitleWrite),
                    "missing subtitleWrite"
                );
                ensure!(
                    reply.cues.len() <= 128
                        && reply.cues.iter().all(|c| c.start_ms < c.end_ms
                            && c.end_ms - c.start_ms <= 120_000
                            && c.text.len() <= 8192
                            && c.translation.len() <= 8192
                            && c.presentation.as_ref().is_none_or(
                                |v| v.text.len() <= 8192 && v.translation.len() <= 8192
                            )),
                    "invalid cue"
                );
                Ok(Some(reply))
            }
            Err(TryRecvError::Disconnected) => bail!("Service disconnected"),
            Err(TryRecvError::Empty) => {
                ensure!(
                    self.child.as_mut().unwrap().try_wait()?.is_none(),
                    "Service exited"
                );
                ensure!(
                    !self
                        .pending
                        .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(60)),
                    "Service timed out"
                );
                Ok(None)
            }
        }
    }
}
fn authorize(p: &[Permission], req: &Request) -> Result<()> {
    ensure!(
        req.protocol == PROTOCOL && p.contains(&Permission::Service),
        "Invalid service protocol"
    );
    ensure!(
        req.media.is_none() || p.contains(&Permission::MediaInfo),
        "missing mediaInfo"
    );
    ensure!(
        req.cues.is_empty() || p.contains(&Permission::SubtitleRead),
        "missing subtitleRead"
    );
    ensure!(
        req.pcm.is_none() || p.contains(&Permission::AudioRead),
        "missing audioRead"
    );
    ensure!(
        req.credential.is_none() || p.contains(&Permission::Network),
        "missing network"
    );
    ensure!(
        req.position_ms == 0 || p.contains(&Permission::PlaybackRead),
        "missing playbackRead"
    );
    Ok(())
}
impl Drop for Worker {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.job.terminate();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let directory = self.directory.take();
            std::thread::spawn(move || {
                let _ = child.wait();
                drop(directory);
            });
        }
    }
}
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn attach(child: &mut Child) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        // The owned job handle lives until Worker drops. No IPC is sent before attachment.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            ensure!(!handle.is_null(), "Create service job");
            let job = Self(handle);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ensure!(
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32
                ) != 0
                    && AssignProcessToJobObject(handle, child.as_raw_handle()) != 0,
                "Attach service job"
            );
            Ok(job)
        }
    }
    fn terminate(&self) {
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
// Windows job handles can be moved between threads. The handle is exclusively owned.
#[cfg(windows)]
unsafe impl Send for Job {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[ignore = "set OPENPLAYER_TEST_CLOCK to a trusted new-service example manifest"]
    fn clock_service() -> Result<()> {
        let path = std::env::var_os("OPENPLAYER_TEST_CLOCK").unwrap();
        let r =
            PluginRegistry::load_single(std::path::Path::new(&path)).map_err(anyhow::Error::msg)?;
        let name = "example.service";
        let key = r.approval_key(name).unwrap();
        assert!(r.start_service(name, "wrong").is_err());
        let mut w = r.start_service(name, key)?;
        w.submit(Request {
            protocol: PROTOCOL,
            id: 17,
            action: "open".into(),
            position_ms: 4321,
            media: None,
            cues: vec![],
            pcm: None,
            options: Default::default(),
            credential: None,
        })?;
        loop {
            if let Some(msg) = w.poll()? {
                assert_eq!(msg.id, 17);
                assert_eq!(msg.message.as_deref(), Some("4321 ms"));
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
    #[test]
    fn separate_permissions() {
        let mut request = Request {
            protocol: PROTOCOL,
            id: 4,
            action: "test".into(),
            position_ms: 0,
            media: None,
            cues: vec![],
            pcm: None,
            options: Default::default(),
            credential: None,
        };
        let p = &[Permission::Service];
        assert!(authorize(p, &request).is_ok());
        request.pcm = Some("00".into());
        assert!(authorize(p, &request).is_err());
        request.pcm = None;
        request.cues.push(Cue::default());
        assert!(authorize(p, &request).is_err());
        request.cues.clear();
        request.credential = Some("example".into());
        assert!(authorize(p, &request).is_err());
    }
}
