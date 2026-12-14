//! Native code runs only after explicit activation of a trusted package.
//! Copy the immutable approved bytes to a digest path, lock, rehash, then load.
//! Keep one reference per digest for the process lifetime. A provider can have
//! asynchronous driver callbacks and retirement threads after DESTROY.
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_sdk::native::{self, Call, Entry, op};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
    sync::{Mutex, OnceLock},
};
use windows::core::Interface;
use windows_sys::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

pub struct Provider {
    entry: Entry,
    stage: u32,
    directory: Vec<u16>,
}

impl Provider {
    /// # Safety
    /// The module executes with the player's full privileges. The caller must
    /// verify approval for these exact bytes before loading.
    pub unsafe fn load(directory: &Path, code: &[u8], stage: u32) -> Result<Self> {
        static LOADED: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
        let digest = hex::encode(Sha256::digest(code));
        fs::create_dir_all(directory)?;
        let directory = directory.canonicalize()?;
        let mut loaded = LOADED
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| anyhow::anyhow!("Plugin registry unavailable"))?;
        let entry = if let Some(entry) = loaded.get(&digest) {
            *entry
        } else {
            let cache = directory
                .parent()
                .context("Missing storage root")?
                .join("providers");
            fs::create_dir_all(&cache)?;
            let cache = cache.canonicalize()?;
            let path = cache.join(format!("op-{digest}.dll"));
            match OpenOptions::new()
                .create_new(true)
                .write(true)
                .share_mode(0)
                .open(&path)
            {
                Ok(mut file) => file.write_all(code)?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            let mut file = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&path)?;
            ensure!(
                path.canonicalize()? == path && file.metadata()?.len() == code.len() as u64,
                "Invalid native module path or size"
            );
            let mut hash = Sha256::new();
            let mut block = [0; 16384];
            loop {
                let n = file.read(&mut block)?;
                if n == 0 {
                    break;
                }
                hash.update(&block[..n]);
            }
            ensure!(
                hex::encode(hash.finalize()) == digest,
                "Native module differs from approved bytes"
            );
            let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            if crate::xefg::trace_enabled() {
                eprintln!("Loading {stage} provider {digest}");
            }
            let module = unsafe {
                LoadLibraryExW(
                    path.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            if module.is_null() {
                return Err(io::Error::last_os_error()).context("Load native provider");
            }
            let proc = unsafe { GetProcAddress(module, native::ENTRY.as_ptr().cast()) }
                .context("Missing native video entry point")?;
            let entry: Entry = unsafe { std::mem::transmute(proc) };
            loaded.insert(digest, entry);
            entry
        };
        drop(loaded);
        let mut info = Call::new(op::DESCRIBE);
        invoke(entry, &mut info)?;
        if crate::xefg::trace_enabled() {
            eprintln!("Verified {stage} provider");
        }
        ensure!(
            info.stage == stage && info.format == native::RGBA8 && info.abi == native::ABI,
            "Incompatible native video provider"
        );
        Ok(Self {
            entry,
            stage,
            directory: directory.as_os_str().encode_wide().collect(),
        })
    }

    pub(super) fn start(&self, mut call: Call) -> Result<Session> {
        call.stage = self.stage;
        call.directory = self.directory.as_ptr();
        call.directory_len = self.directory.len() as u32;
        invoke(self.entry, &mut call)?;
        ensure!(
            !call.session.is_null(),
            "Provider returned an empty session"
        );
        Ok(Session {
            entry: self.entry,
            stage: self.stage,
            handle: call.session,
        })
    }
}

fn invoke(entry: Entry, c: &mut Call) -> Result<()> {
    match unsafe { entry(c) } {
        native::OK => Ok(()),
        native::BUSY => Err(super::nr::NeuralRuntimeBusy.into()),
        status => bail!(
            "Native video operation {} failed ({status}) {}",
            c.op,
            c.diagnostic()
        ),
    }
}

pub(super) struct Session {
    entry: Entry,
    stage: u32,
    handle: *mut c_void,
}
// Provider sessions are exclusive, including during asynchronous retirement.
unsafe impl Send for Session {}

impl Session {
    pub(super) fn configure(&self, settings: native::Settings) -> Result<()> {
        let mut call = Call::new(op::CONFIGURE);
        call.settings = settings;
        self.run(call).map(drop)
    }

    pub(super) fn run(&self, mut c: Call) -> Result<Call> {
        c.stage = self.stage;
        c.session = self.handle;
        invoke(self.entry, &mut c)?;
        Ok(c)
    }
    pub(super) fn output<T: Interface>(&self, c: Call) -> Result<T> {
        let output = self.run(c)?.output;
        ensure!(!output.is_null(), "Provider did not return a resource");
        // The provider transfers exactly one COM reference for a successful call.
        Ok(unsafe { T::from_raw(output) })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(error) = self.run(Call::new(op::DESTROY)) {
            eprintln!("Provider cleanup failed: {error:#}");
        }
    }
}
