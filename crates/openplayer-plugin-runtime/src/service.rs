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
    validate_target(bytes, crate::catalog::current_platform())
}

fn validate_target(bytes: &[u8], target: &str) -> Result<(), String> {
    if target != "windows-x64" {
        let valid = match target {
            "linux-x64" | "linux-arm64" => {
                let machine: u16 = if target == "linux-x64" { 62 } else { 183 };
                bytes.len() >= 64
                    && bytes.starts_with(b"\x7fELF\x02\x01\x01")
                    && matches!(&bytes[16..18], [2 | 3, 0])
                    && bytes[18..20] == machine.to_le_bytes()
            }
            "macos-x64" | "macos-arm64" => {
                let cpu: u32 = if target == "macos-x64" {
                    0x01000007
                } else {
                    0x0100000c
                };
                bytes.len() >= 32
                    && bytes.starts_with(b"\xcf\xfa\xed\xfe")
                    && bytes[4..8] == cpu.to_le_bytes()
                    && bytes[12..16] == 2u32.to_le_bytes()
            }
            _ => false,
        };
        return valid
            .then_some(())
            .ok_or_else(|| format!("Expected a {target} service executable"));
    }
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
        let package = self.packages.get(id).context("Missing service")?;
        ensure!(
            package.approval_key == approved && package.manifest.runtime == Some(Runtime::Service),
            "unapproved service"
        );
        crate::views::check_host(&package.manifest).map_err(anyhow::Error::msg)?;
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
        let path = directory.path().join(if cfg!(windows) {
            "worker.exe"
        } else {
            "worker"
        });
        std::fs::write(&path, &code)?;
        drop(code);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        }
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
            "HOME",
            "TMPDIR",
            "LC_ALL",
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
    #[test]
    fn service_architecture_and_executable_type_are_checked() {
        for (target, machine) in [("linux-x64", 62u16), ("linux-arm64", 183)] {
            let mut elf = [0; 64];
            elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
            elf[16] = 3;
            elf[18..20].copy_from_slice(&machine.to_le_bytes());
            assert!(validate_target(&elf, target).is_ok());
            elf[18] ^= 1;
            assert!(validate_target(&elf, target).is_err());
            assert!(validate_target(&elf[..24], target).is_err());
        }
        for (target, cpu) in [("macos-x64", 0x01000007u32), ("macos-arm64", 0x0100000c)] {
            let mut macho = [0; 32];
            macho[..4].copy_from_slice(b"\xcf\xfa\xed\xfe");
            macho[4..8].copy_from_slice(&cpu.to_le_bytes());
            macho[12] = 2;
            assert!(validate_target(&macho, target).is_ok());
            macho[12] = 6;
            assert!(validate_target(&macho, target).is_err());
        }
    }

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
    #[cfg(unix)]
    #[test]
    #[ignore = "requires a trusted 3.6 service package, a multilingual model and English speech PCM"]
    fn installed_speech_service_recognizes_twice() -> Result<()> {
        let manifest = std::env::var_os("OPENPLAYER_SPEECH_MANIFEST").context("manifest")?;
        let registry = PluginRegistry::load_single(std::path::Path::new(&manifest))
            .map_err(anyhow::Error::msg)?;
        let id = "dev.openplayer.ai.subtitles";
        assert!(registry.start_service(id, "wrong").is_err());
        let mut worker =
            registry.start_service(id, registry.approval_key(id).context("approval")?)?;
        let pcm = std::fs::read(std::env::var("OPENPLAYER_SPEECH_PCM")?)?;
        for number in 1..=2 {
            let start = number * 30000;
            worker.submit(Request {
                protocol: PROTOCOL,
                id: number,
                action: "recognize".into(),
                position_ms: start,
                media: None,
                cues: vec![],
                pcm: Some(hex::encode(&pcm)),
                credential: None,
                options: [
                    ("whisper".into(), "builtin".into()),
                    ("weights".into(), std::env::var("OPENPLAYER_SPEECH_MODEL")?),
                    ("target".into(), "off".into()),
                    ("device".into(), "cpu".into()),
                    ("language".into(), "auto".into()),
                    (STREAM_CUES.into(), "1".into()),
                ]
                .into(),
            })?;
            let deadline = Instant::now() + Duration::from_secs(75);
            let mut recognized = false;
            let mut detected = false;
            while worker.busy() {
                if let Some(reply) = worker.poll()? {
                    assert_eq!(reply.id, number);
                    assert_eq!(reply.error, None);
                    detected |= reply.message.as_deref() == Some("language:en");
                    for cue in reply.cues {
                        assert!(
                            cue.start_ms >= start && cue.end_ms <= start + pcm.len() as u64 / 32
                        );
                        recognized |= !cue.text.is_empty();
                    }
                }
                ensure!(
                    Instant::now() < deadline,
                    "Timed out waiting for recognition"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(recognized && detected);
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
