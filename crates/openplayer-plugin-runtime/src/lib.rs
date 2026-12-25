//! API 2 and 3 package discovery and permission-checked action dispatch.
pub mod cache;
pub mod network;
pub mod service;
pub mod theme;
mod tools;
mod updates;
mod views;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::Path,
    sync::{Arc, OnceLock},
};

pub use openplayer_plugin_sdk::{HostAction, PlaybackContext};
use openplayer_plugin_sdk::{LocalizedText, PluginManifest, Runtime};
use sha2::{Digest, Sha256};
pub use updates::{PluginUpdate, catalog};
use wasmi::{
    Config, EnforcedLimits, Engine, ExternType, Linker, Module, Store, StoreLimitsBuilder, ValType,
};

const PACKAGE_SUFFIX: &str = ".opplugin.json";
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_SKILL: usize = 64 * 1024;
const MAX_SERVICE: usize = 16 * 1024 * 1024;
fn module_limit(runtime: Option<Runtime>) -> usize {
    if matches!(runtime, Some(Runtime::Service | Runtime::Theme)) {
        MAX_SERVICE
    } else {
        MAX_WASM
    }
}
const MAX_WASM: usize = 1024 * 1024;
pub const MAX_USER_PACKAGES: usize = 64;

pub type Builtin = (&'static [u8], Option<&'static [u8]>);

struct Guest {
    view: bool,
    bytes: Vec<u8>,
    module: OnceLock<Result<Module, String>>,
}

impl Guest {
    fn compile(bytes: &[u8], view: bool) -> Result<Module, String> {
        let mut config = Config::default();
        config
            .consume_fuel(true)
            .enforced_limits(EnforcedLimits::strict());
        let engine = Engine::new(&config);
        let module = Module::new(&engine, bytes).map_err(|error| error.to_string())?;
        if module.imports().next().is_some() {
            return Err("SDK 2 guests cannot import external functions or memory".into());
        }
        let Some(ExternType::Func(invoke)) = module.get_export("openplayer_invoke_v2") else {
            return Err("SDK 2 guest is missing its entry point".into());
        };
        let parameters = [
            ValType::I32,
            ValType::I32,
            ValType::I64,
            ValType::I64,
            ValType::F64,
        ];
        if invoke.params() != parameters || invoke.results() != [ValType::I32] {
            return Err("SDK 2 guest entry point has the wrong signature".into());
        }
        if view {
            views::check_exports(&module)?;
        }
        Ok(module)
    }

    fn invoke(&self, action: usize, ctx: PlaybackContext) -> anyhow::Result<Option<usize>> {
        let module = self
            .module
            .get_or_init(|| Self::compile(&self.bytes, self.view))
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(4 * 1024 * 1024)
            .table_elements(1024)
            .memories(1)
            .tables(1)
            .instances(1)
            .build();
        let mut store = Store::new(module.engine(), limits);
        store.limiter(|limits| limits);
        store.set_fuel(100_000)?;
        let instance = Linker::new(module.engine()).instantiate_and_start(&mut store, module)?;
        let run = instance
            .get_typed_func::<(u32, u32, u64, u64, f64), i32>(&store, "openplayer_invoke_v2")?;
        let index = run.call(
            &mut store,
            (
                action as u32,
                ctx.flags(),
                ctx.position_ms,
                ctx.duration_ms,
                ctx.subtitle_scale,
            ),
        )?;
        match index {
            -1 => Ok(None),
            value => Ok(Some(usize::try_from(value)?)),
        }
    }
}

struct Package {
    manifest: PluginManifest,
    skill: Option<String>,
    guest: Option<Guest>,
    native: Option<Arc<[u8]>>,
    theme: Option<Arc<theme::ThemeBundle>>,
    bundled: bool,
    approval_key: String,
}

impl Package {
    fn identity(
        manifest: &PluginManifest,
        module: Option<&[u8]>,
        skill: Option<&str>,
    ) -> Result<String, String> {
        let mut digest = Sha256::new();
        digest.update(manifest.to_json()?.as_bytes());
        digest.update([0]);
        digest.update(module.unwrap_or_default());
        if let Some(text) = skill {
            digest.update(Sha256::digest(text.as_bytes()));
        }
        Ok(format!(
            "{}@{}",
            manifest.id,
            hex::encode(digest.finalize())
        ))
    }

    fn new(
        manifest: PluginManifest,
        wasm: Option<Vec<u8>>,
        skill: Option<String>,
        bundled: bool,
    ) -> Result<Self, String> {
        tools::check_skill(&manifest, skill.as_deref())?;
        if manifest.runtime.is_some() != wasm.is_some() {
            return Err("manifest and guest module disagree".into());
        }
        let approval_key = if bundled {
            manifest.id.clone()
        } else {
            Self::identity(&manifest, wasm.as_deref(), skill.as_deref())?
        };
        let view = views::check_host(&manifest)?;
        let mut wasm = wasm;
        let theme = if manifest.runtime == Some(Runtime::Theme) {
            let bytes = wasm.take().ok_or("Missing theme assets")?;
            Some(Arc::new(
                theme::ThemeBundle::decode(&bytes).map_err(|e| format!("{e:#}"))?,
            ))
        } else {
            None
        };
        let native = if matches!(manifest.runtime, Some(Runtime::Native | Runtime::Service)) {
            let code = wasm.take().ok_or("missing native module")?;
            check_module(&manifest, &code)?;
            Some(Arc::from(code))
        } else {
            None
        };
        let guest = wasm.map(|bytes| Guest {
            view,
            bytes,
            module: OnceLock::new(),
        });
        Ok(Self {
            manifest,
            skill,
            native,
            theme,
            guest,
            bundled,
            approval_key,
        })
    }
}

pub struct PluginAction<'a> {
    pub plugin_id: &'a str,
    pub id: &'a str,
    pub label: &'a LocalizedText,
}

#[derive(Default)]
pub struct PluginRegistry {
    packages: BTreeMap<String, Package>,
    bundled: &'static [Builtin],
    diagnostics: Vec<String>,
    overrides: BTreeSet<String>,
    files: BTreeMap<String, std::path::PathBuf>,
}

impl PluginRegistry {
    pub fn theme(&self, id: &str) -> Option<Arc<theme::ThemeBundle>> {
        self.packages.get(id)?.theme.clone()
    }

    /// Load packaged plugins and take a snapshot of the user directory. Editors
    /// may replace its contents while OpenPlayer is running; a rescan picks up
    /// changes without modifying a previously approved snapshot.
    pub fn load(directory: &Path, bundled: &'static [Builtin]) -> Self {
        let mut registry = Self {
            bundled,
            ..Self::default()
        };
        for &(manifest, wasm) in bundled {
            if let Err(error) = PluginManifest::from_json(manifest)
                .and_then(|manifest| registry.add(manifest, wasm.map(<[u8]>::to_vec), None, true))
            {
                registry
                    .diagnostics
                    .push(format!("Bundled plugin: {error}"));
            }
        }
        if let Err(error) = registry.scan(directory) {
            registry.diagnostics.push(error.to_string());
        }
        for (id, package) in &mut registry.packages {
            match updates::load(directory, package) {
                Ok(Some(replacement)) => {
                    registry.overrides.insert(id.clone());
                    *package = replacement;
                }
                Ok(None) => {}
                Err(error) => registry.diagnostics.push(format!("{id} update: {error:#}")),
            }
        }
        registry
    }

    fn scan(&mut self, directory: &Path) -> io::Result<()> {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut candidates = Candidates::default();
        candidates.collect(entries, true, &mut self.diagnostics);
        if candidates.overflow {
            self.diagnostics.push(format!(
                "Only the first {MAX_USER_PACKAGES} plugin packages by path can be loaded"
            ));
        }
        for (_, path) in candidates.files {
            if let Err(error) = self.load_file(&path) {
                let filename = path.strip_prefix(directory).unwrap_or(&path).display();
                self.diagnostics.push(format!("{filename}: {error}"));
            }
        }
        Ok(())
    }

    fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let catalog::LocalPackage {
            manifest,
            module,
            skill,
        } = read_package(path, false)?;
        let id = manifest.id.clone();
        self.add(manifest, module, skill, false)?;
        // Keep the approved digest, not the executable, while a service is idle.
        if let Some(package) = self.packages.get_mut(&id)
            && package.manifest.runtime == Some(Runtime::Service)
        {
            package.native = None;
        }
        self.files.insert(id, path.into());
        Ok(())
    }

    /// Validate a standalone package, including the Wasm signature, without
    /// scanning sibling packages or trusting approval state.
    pub fn check_file(path: &Path) -> Result<PluginManifest, String> {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("opplugin"))
        {
            return catalog::LocalPackage::read(path)
                .map(|p| p.manifest().clone())
                .map_err(|e| format!("{e:#}"));
        }
        read_package(path, true).map(|package| package.manifest)
    }

    pub fn load_single(path: &Path) -> Result<Self, String> {
        let mut registry = Self::default();
        registry.load_file(path)?;
        Ok(registry)
    }

    fn add(
        &mut self,
        manifest: PluginManifest,
        wasm: Option<Vec<u8>>,
        skill: Option<String>,
        bundled: bool,
    ) -> Result<(), String> {
        if self.packages.contains_key(&manifest.id) {
            return Err(format!("duplicate plugin ID {}", manifest.id));
        }
        let id = manifest.id.clone();
        self.packages
            .insert(id, Package::new(manifest, wasm, skill, bundled)?);
        Ok(())
    }

    pub fn plugins(&self) -> impl Iterator<Item = &PluginManifest> {
        self.packages.values().map(|p| &p.manifest)
    }

    pub fn plugin(&self, id: &str) -> Option<&PluginManifest> {
        self.packages.get(id).map(|package| &package.manifest)
    }

    pub fn actions(&self) -> impl Iterator<Item = PluginAction<'_>> {
        self.plugins().flat_map(|p| {
            p.actions.iter().map(|a| PluginAction {
                plugin_id: &p.id,
                id: &a.id,
                label: &a.label,
            })
        })
    }

    pub fn is_bundled(&self, id: &str) -> bool {
        self.packages.get(id).is_some_and(|p| p.bundled)
    }

    /// Returns only the immutable bytes in the approved snapshot. Discovery never executes DLLs.
    pub fn native_module(&self, id: &str, approved: &str) -> Option<Arc<[u8]>> {
        self.packages
            .get(id)
            .filter(|p| p.manifest.runtime == Some(Runtime::Native) && p.approval_key == approved)?
            .native
            .clone()
    }

    pub fn approval_key(&self, id: &str) -> Option<&str> {
        self.packages.get(id).map(|p| p.approval_key.as_str())
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    /// Resolve a host-only panel without reading the player or executing guest code.
    /// A Wasm guest can redirect even an apparent panel opener to another action.
    pub fn static_panel(
        &self,
        plugin_id: &str,
        action_id: &str,
    ) -> Option<openplayer_plugin_sdk::NativePanel> {
        if self.packages.get(plugin_id)?.guest.is_some() {
            return None;
        }
        self.invoke(plugin_id, action_id, PlaybackContext::default())
            .ok()?
            .panel()
    }

    pub fn invoke(
        &self,
        plugin_id: &str,
        action_id: &str,
        context: PlaybackContext,
    ) -> Result<HostAction, String> {
        self.select(plugin_id, action_id, context)?
            .ok_or_else(|| "plugin has no command for this playback state".to_owned())
    }

    /// Resolve an action without dispatching it. A guest may decline a
    /// particular playback state by returning -1.
    pub fn select(
        &self,
        plugin_id: &str,
        action_id: &str,
        context: PlaybackContext,
    ) -> Result<Option<HostAction>, String> {
        self.resolve(plugin_id, action_id, context)
            .map(|a| a.map(|(_, command)| command))
    }

    pub fn resolve(
        &self,
        plugin_id: &str,
        action_id: &str,
        context: PlaybackContext,
    ) -> Result<Option<(String, HostAction)>, String> {
        let package = self.packages.get(plugin_id).ok_or("unknown plugin")?;
        let manifest = &package.manifest;
        let index = manifest
            .actions
            .iter()
            .position(|a| a.id == action_id)
            .ok_or("unknown plugin action")?;
        let context = if package.guest.as_ref().is_some_and(|g| g.view)
            && !manifest
                .permissions
                .contains(&openplayer_plugin_sdk::Permission::PlaybackRead)
        {
            PlaybackContext::default()
        } else {
            context
        };
        let Some(selected) = (match &package.guest {
            Some(guest) => guest.invoke(index, context).map_err(|e| e.to_string())?,
            None => Some(index),
        }) else {
            return Ok(None);
        };
        let action = manifest
            .actions
            .get(selected)
            .ok_or("guest selected an undeclared command")?;
        if !manifest.permissions.contains(&action.command.permission()) {
            return Err("plugin lacks the required permission".into());
        }
        Ok(Some((action.id.clone(), action.command.clone())))
    }
}

#[derive(Default)]
struct Candidates {
    // Retain the original root-level priority, even at the global package limit.
    files: BTreeSet<(bool, std::path::PathBuf)>,
    overflow: bool,
}

impl Candidates {
    fn collect(&mut self, entries: fs::ReadDir, root: bool, errors: &mut Vec<String>) {
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    errors.push(error.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if package_stem(&path).is_some() {
                self.files.insert((!root, path));
                if self.files.len() > MAX_USER_PACKAGES {
                    self.files.pop_last();
                    self.overflow = true;
                }
            } else if root && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                // Archive tools commonly create a wrapper directory. Only descend once,
                // and never follow a directory symlink or Windows junction.
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const REPARSE_POINT: u32 = 0x400;
                    if !entry
                        .metadata()
                        .is_ok_and(|m| m.file_attributes() & REPARSE_POINT == 0)
                    {
                        continue;
                    }
                }
                match fs::read_dir(&path) {
                    Ok(children) => self.collect(children, false, errors),
                    Err(e) => errors.push(format!("{}: {e}", path.display())),
                }
            }
        }
    }
}

fn package_stem(path: &Path) -> Option<&str> {
    path.file_name()?
        .to_str()?
        .strip_suffix(PACKAGE_SUFFIX)
        .filter(|s| !s.is_empty())
}

fn read_file(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(io::Error::other(
            "expected a regular file within the package size limit",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other("package size limit exceeded"));
    }
    Ok(bytes)
}

fn read_package(path: &Path, validate: bool) -> Result<catalog::LocalPackage, String> {
    let stem = package_stem(path).ok_or("expected a .opplugin.json filename")?;
    let bytes = read_file(path, MAX_MANIFEST).map_err(|e| e.to_string())?;
    let manifest = PluginManifest::from_json(&bytes)?;
    views::check_host(&manifest)?;
    let skill = tools::read_skill(path.parent().unwrap(), &manifest)?;
    let wasm = if let Some(runtime) = manifest.runtime {
        let wasm_path = path.with_file_name(format!("{stem}.{}", runtime.extension()));
        Some(
            read_file(&wasm_path, module_limit(manifest.runtime))
                .map_err(|e| format!("cannot read guest module: {e}"))?,
        )
    } else {
        None
    };
    if validate && let Some(code) = wasm.as_ref() {
        check_module(&manifest, code)?;
    }
    Ok(catalog::LocalPackage {
        manifest,
        module: wasm,
        skill,
    })
}

// Offline package checks deliberately avoid LoadLibrary (even DllMain executes code).
fn check_native(code: &[u8]) -> Result<(), String> {
    let pe = code
        .get(60..64)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()) as usize)
        .ok_or("short PE image")?;
    let header = code
        .get(pe..)
        .and_then(|s| s.get(..26))
        .ok_or("missing PE header")?;
    if !code.starts_with(b"MZ")
        || !header.starts_with(b"PE\0\0\x64\x86")
        || header[23] & 0x20 == 0
        || header[24..26] != [0x0b, 2]
    {
        return Err("expected an x64 PE32+ DLL".into());
    }
    let entry = openplayer_plugin_sdk::native::ENTRY.to_bytes_with_nul();
    if !code.windows(entry.len()).any(|s| s == entry) {
        return Err("missing openplayer_video_v2 symbol".into());
    }
    Ok(())
}

fn check_module(manifest: &PluginManifest, code: &[u8]) -> Result<(), String> {
    match manifest.runtime {
        Some(Runtime::Theme) => theme::ThemeBundle::decode(code)
            .map(|_| ())
            .map_err(|e| format!("{e:#}")),
        Some(Runtime::Native) => check_native(code),
        Some(Runtime::Service) => service::validate(code),
        Some(Runtime::Wasm) => {
            let module = Guest::compile(code, views::check_host(manifest)?)?;
            if manifest
                .media_sources
                .iter()
                .any(|s| s.protocol == openplayer_plugin_sdk::SourceProtocol::Plugin)
                && !matches!(module.get_export("openplayer_source_v3"), Some(ExternType::Func(f)) if f.params()==[ValType::I32] && f.results()==[ValType::I64])
            {
                return Err("Missing or invalid openplayer_source_v3".into());
            }
            Ok(())
        }
        None => Err("unexpected module".into()),
    }
}
