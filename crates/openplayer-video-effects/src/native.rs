//! Native code runs only after explicit activation of a trusted package.
//! Copy the immutable approved bytes to a digest path, lock, rehash, then load.
//! Keep one reference per digest for the process lifetime. A provider can have
//! asynchronous driver callbacks and retirement threads after DESTROY.
use anyhow::{Context, Result, bail, ensure};
use openplayer_plugin_sdk::native::{self, Call, Entry, op};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
use windows::core::Interface;
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    Storage::FileSystem::FILE_SHARE_READ,
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

// Until both symbol lookup and DESCRIBE succeed, nobody can own a session or
// depend on a callback from this module.
struct PendingModule(HMODULE);

impl Drop for PendingModule {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

pub struct Provider {
    entry: Option<Entry>,
    module: ApprovedModule,
    stage: u32,
    directory: Vec<u16>,
    pub sequence: bool,
    pub(crate) outputs: u32,
    factors: u32,
}

/// A description is safe to hold in the UI process. All executable entry
/// points, including DESCRIBE, stay on the other side of the worker boundary.
#[derive(Clone, Serialize, Deserialize)]
pub struct ApprovedModule {
    directory: PathBuf,
    path: PathBuf,
    digest: String,
    size: u64,
    stage: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Capabilities {
    sequence: bool,
    outputs: u32,
    factors: u32,
}

impl ApprovedModule {
    pub fn stage(directory: &Path, code: &[u8], stage: u32) -> Result<Self> {
        ensure!(
            matches!(stage, native::FILTER | native::INTERPOLATOR),
            "unknown GPU stage"
        );
        let digest = hex::encode(Sha256::digest(code));
        fs::create_dir_all(directory)?;
        let directory = directory.canonicalize()?;
        let cache = directory
            .parent()
            .context("Missing storage root")?
            .join("providers");
        fs::create_dir_all(&cache)?;
        let path = cache.canonicalize()?.join(format!("op-{digest}.dll"));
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
        ensure!(path.canonicalize()? == path, "invalid GPU provider path");
        Ok(Self {
            directory,
            path,
            digest,
            size: code.len() as u64,
            stage,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    /// Stage only the runtime files needed for this session in a private directory.
    pub fn use_runtime(&mut self, directory: &Path) -> Result<()> {
        self.directory = directory.canonicalize()?;
        Ok(())
    }

    /// # Safety
    /// Only use in a GPU worker. The broker must have confirmed package
    /// approval for this exact digest and selected the runtime directory.
    pub unsafe fn load(&self) -> Result<Provider> {
        unsafe { Provider::open(self.clone()) }
    }

    pub fn remote(self, info: Capabilities) -> Result<Provider> {
        ensure!(
            info.outputs & !native::output::ALL == 0 && info.factors & !0b1111100 == 0,
            "invalid provider description"
        );
        Ok(Provider {
            entry: None,
            stage: self.stage,
            directory: Vec::new(),
            module: self,
            sequence: info.sequence,
            outputs: info.outputs,
            factors: info.factors,
        })
    }
}

impl Provider {
    pub fn approved(&self) -> &ApprovedModule {
        &self.module
    }
    pub fn capabilities(&self) -> Capabilities {
        Capabilities {
            sequence: self.sequence,
            outputs: self.outputs,
            factors: self.factors,
        }
    }
    /// # Safety
    /// The module executes with the player's full privileges. The caller must
    /// verify approval for these exact bytes before loading.
    pub unsafe fn load(directory: &Path, code: &[u8], stage: u32) -> Result<Self> {
        unsafe { Self::open(ApprovedModule::stage(directory, code, stage)?) }
    }

    unsafe fn open(module: ApprovedModule) -> Result<Self> {
        static LOADED: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
        let digest = module.digest.clone();
        let stage = module.stage;
        let directory = &module.directory;
        let registry = || {
            LOADED
                .get_or_init(Default::default)
                .lock()
                .map_err(|_| anyhow::anyhow!("Plugin registry unavailable"))
        };
        let loaded = registry()?;
        let (entry, pending) = if let Some(entry) = loaded.get(&digest) {
            (*entry, None)
        } else {
            let path = module.path.clone();
            let mut file = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&path)?;
            ensure!(
                path.canonicalize()? == path && file.metadata()?.len() == module.size,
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
            let module = PendingModule(module);
            let proc = unsafe { GetProcAddress(module.0, native::ENTRY.as_ptr().cast()) }
                .context("Missing native video entry point")?;
            let entry: Entry = unsafe { std::mem::transmute(proc) };
            (entry, Some(module))
        };
        // Never call a third-party entry point under the registry lock.
        drop(loaded);
        let mut info = Call::new(op::DESCRIBE);
        invoke(entry, &mut info)?;
        ensure!(
            info.stage == stage && info.format == native::RGBA8 && info.abi == native::ABI,
            "Incompatible native video provider"
        );
        if crate::xefg::trace_enabled() {
            eprintln!("Verified {stage} provider");
        }
        if stage == native::INTERPOLATOR {
            ensure!(
                matches!(info.result, 0 | native::TEXTURE_SEQUENCE) && info.value & !0b1111100 == 0,
                "Invalid interpolation capabilities"
            );
        }
        let entry = if let Some(module) = pending {
            // Concurrent verification of the same bytes must retain only one
            // reference. Always use the winning module's address.
            *registry()?.entry(digest).or_insert_with(|| {
                std::mem::forget(module);
                entry
            })
        } else {
            entry
        };
        Ok(Self {
            entry: Some(entry),
            stage,
            sequence: info.result == native::TEXTURE_SEQUENCE,
            outputs: native::output::available(stage, info.result, info.enabled),
            factors: if info.value == 0 {
                0b1010100
            } else {
                info.value
            },
            directory: directory.as_os_str().encode_wide().collect(),
            module,
        })
    }

    pub(crate) fn adapter(&self, source: u64) -> Result<u64> {
        let mut call = Call::new(op::ADAPTER);
        call.stage = self.stage;
        call.parameters = source.to_le_bytes();
        invoke(
            self.entry.context("remote module cannot run in host")?,
            &mut call,
        )?;
        Ok(u64::from_le_bytes(call.parameters))
    }
    pub fn supports_factor(&self, factor: openplayer_plugin_sdk::FrameGenerationFactor) -> bool {
        self.factors & (1 << factor.multiplier()) != 0
    }
    pub(super) fn start(&self, mut call: Call) -> Result<Session> {
        call.stage = self.stage;
        call.directory = self.directory.as_ptr();
        call.directory_len = self.directory.len() as u32;
        let entry = self.entry.context("remote module cannot run in host")?;
        invoke(entry, &mut call)?;
        ensure!(
            !call.session.is_null(),
            "Provider returned an empty session"
        );
        Ok(Session {
            entry,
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    #[test]
    fn missing_native_entry_releases_module_on_every_attempt() -> Result<()> {
        // Windows maps an executable image without executing its entry point.
        // Our own test binary has no provider export and requires no test DLL.
        let code = fs::read(std::env::current_exe()?)?;
        let temp = tempfile::tempdir()?;
        let directory = temp.path().join("runtime");
        let digest = hex::encode(Sha256::digest(&code));
        let name: Vec<_> = format!("op-{digest}.dll\0").encode_utf16().collect();
        for _ in 0..2 {
            let error = unsafe { Provider::load(&directory, &code, native::FILTER) }
                .err()
                .expect("image has no video entry point");
            assert_eq!(error.to_string(), "Missing native video entry point");
            assert!(unsafe { GetModuleHandleW(name.as_ptr()) }.is_null());
        }
        Ok(())
    }
}
