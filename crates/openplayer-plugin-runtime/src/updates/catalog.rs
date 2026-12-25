//! User-initiated discovery. A catalog is a snapshot of verified stable GitHub release manifests.
use super::*;
use flate2 as _;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

/// One installation or update at a time. Only module and skill payloads count.
#[derive(Default)]
pub struct InstallProgress {
    total: AtomicU64,
    received: AtomicU64,
}

impl InstallProgress {
    pub fn bytes(&self) -> (u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
    pub(super) fn begin(&self, module: Option<&ReleaseAsset>, skill: Option<&ReleaseAsset>) {
        self.received.store(0, Ordering::Relaxed);
        self.total.store(
            module
                .into_iter()
                .chain(skill)
                .map(|a| a.file.size as u64)
                .sum(),
            Ordering::Relaxed,
        );
    }
    pub(super) fn advance(&self, bytes: usize) {
        self.received.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// Validated local package. Only the reviewed bytes may be installed.
pub struct LocalPackage {
    pub(crate) manifest: PluginManifest,
    pub(crate) module: Option<Vec<u8>>,
    pub(crate) skill: Option<String>,
}
// Pretty printing a valid multilingual manifest can expand it past the
// reader's limit. Keep the review identity independent of disk formatting.
fn manifest_bytes(manifest: &PluginManifest) -> Result<Vec<u8>> {
    manifest.validate().map_err(anyhow::Error::msg)?;
    let bytes = serde_json::to_vec(manifest)?;
    ensure!(
        bytes.len() <= MAX_MANIFEST,
        "Plugin manifest exceeds the package size limit"
    );
    Ok(bytes)
}

impl LocalPackage {
    /// Read the single declared guide for a trusted local build.
    pub fn read_guide(root: &Path, manifest: &PluginManifest) -> Result<Option<String>> {
        manifest.validate().map_err(anyhow::Error::msg)?;
        crate::tools::read_skill(root, manifest).map_err(anyhow::Error::msg)
    }

    /// Build a portable .opplugin from an already built manifest and its siblings.
    pub fn pack(path: &Path, destination: &Path) -> Result<()> {
        let files = crate::read_package(path, true).map_err(anyhow::Error::msg)?;
        let mut staged = tempfile::NamedTempFile::new_in(
            destination.parent().context("missing package directory")?,
        )?;
        let mut zip = zip::ZipWriter::new(staged.as_file_mut());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("plugin.opplugin.json", opts)?;
        zip.write_all(&manifest_bytes(&files.manifest)?)?;
        if let (Some(runtime), Some(module)) = (files.manifest.runtime, files.module) {
            zip.start_file(format!("plugin.{}", runtime.extension()), opts)?;
            zip.write_all(&module)?;
        }
        if let (Some(path), Some(text)) = (skill_path(&files.manifest), files.skill) {
            zip.start_file(path, opts)?;
            zip.write_all(text.as_bytes())?;
        }
        zip.finish()?.sync_all()?;
        Self::read(staged.path())?;
        staged.persist_noclobber(destination)?;
        Ok(())
    }

    /// An independent, validated local archive. No guest code or external files.
    pub fn export_theme(
        manifest: &PluginManifest,
        theme: &crate::theme::ThemeBundle,
        path: &Path,
    ) -> Result<()> {
        ensure!(
            manifest.runtime == Some(Runtime::Theme),
            "Expected a theme manifest"
        );
        let data = theme.encode()?;
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().context("Missing destination folder")?)?;
        let mut zip = zip::ZipWriter::new(file.as_file_mut());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("plugin.opplugin.json", opts)?;
        zip.write_all(&manifest_bytes(manifest)?)?;
        zip.start_file("plugin.optheme", opts)?;
        zip.write_all(&data)?;
        zip.finish()?.sync_all()?;
        Self::read(file.path())?;
        file.persist_noclobber(path)?;
        Ok(())
    }

    pub fn theme(&self) -> Result<Option<crate::theme::ThemeBundle>> {
        if self.manifest.runtime != Some(Runtime::Theme) {
            return Ok(None);
        }
        crate::theme::ThemeBundle::decode(self.module.as_deref().context("Missing theme")?)
            .map(Some)
    }

    /// Retain the manifest and content identity instead of every decoded
    /// module when a user drops several packages at once.
    pub fn review(&self) -> Result<String> {
        crate::Package::identity(
            &self.manifest,
            self.module.as_deref(),
            self.skill.as_deref(),
        )
        .map_err(anyhow::Error::msg)
    }

    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }
    pub fn read(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        ensure!(
            file.metadata()?.len() <= 18 * 1024 * 1024,
            "Package too large"
        );
        let mut zip = zip::ZipArchive::new(file)?;
        ensure!(
            (1..=3).contains(&zip.len()),
            "Expected a manifest and optional module and guide"
        );
        let service_target = zip.file_names().find_map(|name| match name.ok()?.as_ref() {
            "plugin.exe" => Some("windows-x64"),
            "plugin.macos-arm64" => Some("macos-arm64"),
            "plugin.macos-x64" => Some("macos-x64"),
            "plugin.linux-arm64" => Some("linux-arm64"),
            "plugin.linux-x64" => Some("linux-x64"),
            _ => None,
        });
        let mut read = |name: &str, limit: usize| -> Result<Vec<u8>> {
            let item = zip.by_name(name)?;
            ensure!(
                item.is_file() && !item.is_symlink() && item.size() <= limit as u64,
                "Invalid entry size"
            );
            let mut buf = Vec::new();
            item.take(limit as u64 + 1).read_to_end(&mut buf)?;
            ensure!(buf.len() <= limit, "Oversized module");
            Ok(buf)
        };
        let m = PluginManifest::from_json(&read("plugin.opplugin.json", MAX_MANIFEST)?)
            .map_err(anyhow::Error::msg)?;
        crate::views::check_host(&m).map_err(anyhow::Error::msg)?;
        let module = if let Some(runtime) = m.runtime {
            // Sideloaded archives contain only one variant of a shared manifest.
            if runtime == Runtime::Service
                && let Some(target) = service_target
            {
                ensure!(
                    target == current_platform(),
                    "Supported platforms: {target}"
                );
            }
            let data = read(
                &format!("plugin.{}", runtime.extension()),
                crate::module_limit(m.runtime),
            )?;
            crate::check_module(&m, &data).map_err(anyhow::Error::msg)?;
            Some(data)
        } else {
            None
        };
        let skill = skill_path(&m)
            .map(|path| -> Result<_> { Ok(String::from_utf8(read(path, MAX_SKILL)?)?) })
            .transpose()?;
        check_skill(&m, skill.as_deref()).map_err(anyhow::Error::msg)?;
        ensure!(
            zip.len() == 1 + usize::from(module.is_some()) + usize::from(skill.is_some()),
            "Unexpected package content"
        );
        Ok(Self {
            manifest: m,
            module,
            skill,
        })
    }
}
use openplayer_plugin_sdk::Runtime;
use std::collections::BTreeSet;

#[derive(Clone)]
pub struct Listing {
    pub manifest: PluginManifest,
    tag: String,
    module: Option<ReleaseAsset>,
    skill: Option<ReleaseAsset>,
    embedded: Option<&'static [u8]>,
}

pub fn source_name(value: &str) -> Result<String> {
    let text = value.trim().trim_end_matches('/');
    let text = text.strip_prefix("https://github.com/").unwrap_or(text);
    let (owner, name) = text.split_once('/').context("Expected owner/repository")?;
    ensure!(
        PluginRepository {
            owner: owner.into(),
            name: name.into(),
            manifest: "example.opplugin.json".into()
        }
        .valid(),
        "Invalid repository name"
    );
    Ok(format!("{owner}/{name}"))
}
pub(super) fn verified(asset: &ReleaseAsset) -> bool {
    asset.file.digest.is_some() || asset.checksum.is_some()
}
pub fn current_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("windows", "aarch64") => "windows-arm64",
        ("macos", "x86_64") => "macos-x64",
        ("macos", "aarch64") => "macos-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => "unknown",
    }
}

impl Listing {
    pub fn compatible(&self) -> bool {
        self.manifest.supports_platform(current_platform())
    }

    pub fn example(bytes: &'static [u8], wasm: &'static [u8]) -> Result<Self> {
        let manifest = PluginManifest::from_json(bytes).map_err(anyhow::Error::msg)?;
        ensure!(
            manifest.runtime == Some(Runtime::Wasm),
            "Expected Wasm example"
        );
        Ok(Self {
            manifest,
            tag: String::new(),
            module: None,
            skill: None,
            embedded: Some(wasm),
        })
    }
    pub fn source(&self) -> String {
        self.manifest
            .repository
            .as_ref()
            .map(|r| format!("{}/{}", r.owner, r.name))
            .unwrap_or_else(|| "OpenPlayer SDK".into())
    }
    fn download(&self, progress: &InstallProgress) -> Result<Option<Vec<u8>>> {
        let Some(asset) = &self.module else {
            return Ok(self.embedded.map(Vec::from));
        };
        let repo = self
            .manifest
            .repository
            .as_ref()
            .context("Missing repository")?;
        Ok(Some(download(
            &github_release_client()?,
            repo,
            &self.tag,
            asset,
            crate::module_limit(self.manifest.runtime),
            Instant::now() + Duration::from_secs(120),
            Some(progress),
        )?))
    }
}
mod index;
pub mod market;

/// Use one snapshot where available. Older sources can still publish individual releases.
pub fn discover(source: &str) -> Result<Vec<Listing>> {
    Ok(discover_all(source)?
        .into_iter()
        .filter(Listing::compatible)
        .collect())
}

/// Include platform-incompatible listings for the optional Discover filter.
/// These entries are still blocked before downloads, installation and loading.
pub fn discover_all(source: &str) -> Result<Vec<Listing>> {
    let source = source_name(source)?;
    let client = github_release_client()?;
    if let Some(items) = index::fetch(&client, &source)? {
        return Ok(items);
    }
    let mut entries = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(120);
    let url = format!("https://api.github.com/repos/{source}/releases?per_page=50");
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()?
        .error_for_status()?;
    let mut releases: Vec<Release> =
        serde_json::from_slice(&small_body(response, RELEASE_LIST_LIMIT)?)?;
    releases.retain(|r| {
        !r.draft
            && !r.prerelease
            && Version::parse(r.tag_name.trim_start_matches('v')).is_ok_and(|v| v.pre.is_empty())
    });
    releases.sort_by_cached_key(|r| {
        std::cmp::Reverse(Version::parse(r.tag_name.trim_start_matches('v')).ok())
    });
    let mut visited = BTreeSet::new();
    let mut unavailable = std::collections::BTreeMap::new();
    let mut failed = None;
    let mut count = 0;
    for release in releases {
        for file in release
            .assets
            .iter()
            .filter(|a| a.name.ends_with(PACKAGE_SUFFIX))
        {
            if visited.contains(&file.name) || count >= 32 {
                continue;
            }
            let Some(asset) = release.asset(&file.name, MAX_MANIFEST).filter(verified) else {
                continue;
            };
            let (owner, name) = source.split_once('/').unwrap();
            let repo = PluginRepository {
                owner: owner.into(),
                name: name.into(),
                manifest: file.name.clone(),
            };
            if !repo.valid() {
                continue;
            }
            count += 1;
            let result = (|| -> Result<Option<Listing>> {
                let bytes = download(
                    &client,
                    &repo,
                    &release.tag_name,
                    &asset,
                    MAX_MANIFEST,
                    deadline,
                    None,
                )?;
                let manifest = PluginManifest::from_json(&bytes).map_err(anyhow::Error::msg)?;
                // An older release may still be compatible with this host or platform.
                if crate::views::check_version(&manifest).is_err() {
                    return Ok(None);
                }
                ensure!(
                    manifest.version == release.tag_name.trim_start_matches('v')
                        && manifest
                            .repository
                            .as_ref()
                            .is_some_and(|r| r.manifest == repo.manifest
                                && r.url().eq_ignore_ascii_case(&repo.url())),
                    "Repository or tag mismatch"
                );
                let module = if let Some(runtime) = manifest.runtime {
                    let stem = file.name.strip_suffix(PACKAGE_SUFFIX).unwrap();
                    Some(
                        release
                            .asset(
                                &format!(
                                    "{stem}.{}",
                                    if runtime == Runtime::Service
                                        && !manifest.supports_platform(current_platform())
                                    {
                                        manifest
                                            .platforms
                                            .first()
                                            .map(String::as_str)
                                            .filter(|target| *target != "windows-x64")
                                            .unwrap_or("exe")
                                    } else {
                                        runtime.extension()
                                    }
                                ),
                                crate::module_limit(Some(runtime)),
                            )
                            .filter(verified)
                            .context("Missing verified module")?,
                    )
                } else {
                    None
                };
                Ok(Some(Listing {
                    skill: release.skill(&manifest)?,
                    manifest,
                    tag: release.tag_name.clone(),
                    module,
                    embedded: None,
                }))
            })();
            match result {
                Ok(None) => continue,
                Ok(Some(item)) if !item.compatible() => {
                    unavailable.entry(file.name.clone()).or_insert(item);
                    continue;
                }
                Ok(Some(item)) => {
                    unavailable.remove(&file.name);
                    entries.push(item);
                }
                Err(error) => failed = Some(error.context(file.name.clone())),
            }
            // Never silently substitute an older version after a failed request.
            visited.insert(file.name.clone());
        }
    }
    if let Some(error) = failed {
        return Err(error);
    }
    entries.extend(unavailable.into_values());
    Ok(entries)
}

impl PluginRegistry {
    /// Convert only a verified release from this installation's own source.
    pub fn catalog_update(&self, listing: &Listing) -> Option<PluginUpdate> {
        let manifest = &listing.manifest;
        let package = self.packages.get(&manifest.id)?;
        if listing.tag.trim_start_matches('v') != manifest.version || listing.embedded.is_some() {
            return None;
        }
        verify_manifest(&package.manifest, manifest).ok()?;
        Some(PluginUpdate {
            version: manifest.version.clone(),
            previous_approval: package.approval_key.clone(),
            tag: listing.tag.clone(),
            manifest: manifest.clone(),
            guest: listing.module.clone(),
            skill: listing.skill.clone(),
        })
    }
}

fn lock_directory(root: &Path) -> Result<File> {
    fs::create_dir_all(root)?;
    let file = File::options()
        .read(true)
        .write(true)
        .truncate(false)
        .create(true)
        .open(root.join(".plugin-updates.lock"))?;
    file.try_lock().context("Plugin changes already running")?;
    Ok(file)
}
pub(super) fn atomic_replace(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(data)?;
    file.as_file_mut().sync_all()?;
    file.persist(path)?;
    Ok(())
}

impl PluginRegistry {
    pub fn updated(&self, id: &str) -> bool {
        self.overrides.contains(id)
    }
    pub fn install(&self, directory: &Path, item: &Listing) -> Result<()> {
        self.install_with_progress(directory, item, &InstallProgress::default())
    }
    pub fn install_with_progress(
        &self,
        directory: &Path,
        item: &Listing,
        progress: &InstallProgress,
    ) -> Result<()> {
        let m = &item.manifest;
        m.validate().map_err(anyhow::Error::msg)?;
        crate::views::check_host(m).map_err(anyhow::Error::msg)?;
        progress.begin(item.module.as_ref(), item.skill.as_ref());
        let skill = download_skill(m, &item.tag, item.skill.as_ref(), progress)?;
        self.install_files(directory, m, item.download(progress)?, skill)
    }
    pub fn check_local_update(&self, candidate: &PluginManifest) -> Result<()> {
        crate::views::check_host(candidate).map_err(anyhow::Error::msg)?;
        if let Some(current) = self.plugin(&candidate.id) {
            verify_manifest(current, candidate)?;
        }
        Ok(())
    }

    pub fn install_local(&self, directory: &Path, package: LocalPackage) -> Result<()> {
        let LocalPackage {
            manifest,
            module,
            skill,
        } = package;
        if let Some(old) = self.packages.get(&manifest.id) {
            verify_manifest(&old.manifest, &manifest)?;
            let update = PluginUpdate {
                version: manifest.version.clone(),
                previous_approval: old.approval_key.clone(),
                tag: format!("v{}", manifest.version),
                manifest,
                guest: None,
                skill: None,
            };
            return store(directory, &update, module, skill, self.bundled);
        }
        self.install_files(directory, &manifest, module, skill)
    }
    fn install_files(
        &self,
        directory: &Path,
        m: &PluginManifest,
        module: Option<Vec<u8>>,
        skill: Option<String>,
    ) -> Result<()> {
        if let Some(bytes) = &module {
            crate::check_module(m, bytes).map_err(anyhow::Error::msg)?;
        }
        Package::new(m.clone(), module.clone(), skill.clone(), false)
            .map_err(anyhow::Error::msg)?;
        let _lock = lock_directory(directory)?;
        let current = PluginRegistry::load(directory, self.bundled);
        ensure!(current.plugin(&m.id).is_none(), "Plugin already installed");
        ensure!(
            current.files.len() < crate::MAX_USER_PACKAGES,
            "Plugin limit reached"
        );
        let manifest = manifest_bytes(m)?;
        let folder = directory.join(format!("package-{}", m.id));
        fs::create_dir(&folder).context("Plugin directory already exists")?;
        let result = (|| -> Result<()> {
            if let (Some(relative), Some(text)) = (skill_path(m), skill) {
                let path = folder.join(relative);
                fs::create_dir_all(path.parent().unwrap())?;
                atomic_replace(&path, text.as_bytes())?;
            }
            if let (Some(runtime), Some(bytes)) = (m.runtime, module) {
                atomic_replace(
                    &folder.join(format!("plugin.{}", runtime.extension())),
                    &bytes,
                )?;
            }
            atomic_replace(&folder.join("plugin.opplugin.json"), &manifest)?;
            Ok(())
        })();
        if result.is_err() {
            if let Some(runtime) = m.runtime {
                let _ = fs::remove_file(folder.join(format!("plugin.{}", runtime.extension())));
            }
            if let Some(relative) = skill_path(m) {
                let path = folder.join(relative);
                let _ = fs::remove_file(&path);
                for dir in path.ancestors().skip(1).take_while(|dir| *dir != folder) {
                    let _ = fs::remove_dir(dir);
                }
            }
            let _ = fs::remove_dir(folder);
        }
        result
    }
    pub fn rollback(&self, root: &Path, id: &str) -> Result<()> {
        let _lock = lock_directory(root)?;
        let fresh = PluginRegistry::load(root, self.bundled);
        ensure!(
            fresh.updated(id) && fresh.approval_key(id) == self.approval_key(id),
            "No matching installed update"
        );
        let previous = root.join(format!(".{id}.previous"));
        let path = update_path(root, id);
        if previous.is_file() {
            let data = read_file(&previous, STORED_UPDATE_LIMIT)?;
            let stored: StoredUpdate = serde_json::from_slice(&data)?;
            stored.manifest.validate().map_err(anyhow::Error::msg)?;
            check_skill(&stored.manifest, stored.skill.as_deref()).map_err(anyhow::Error::msg)?;
            ensure!(
                stored.manifest.id == id
                    && verify_manifest(&stored.manifest, fresh.plugin(id).unwrap()).is_ok(),
                "Previous version is not compatible"
            );
            atomic_replace(&path, &data)?;
            fs::remove_file(previous)?;
        } else {
            fs::remove_file(path)?;
        }
        Ok(())
    }
    pub fn uninstall(&self, root: &Path, id: &str) -> Result<()> {
        let _lock = lock_directory(root)?;
        let fresh = PluginRegistry::load(root, self.bundled);
        ensure!(
            fresh.approval_key(id) == self.approval_key(id),
            "Plugin changed"
        );
        let path = fresh
            .files
            .get(id)
            .context("Bundled plugins can only be disabled")?;
        let folder = path.parent().unwrap();
        let owned =
            folder == root.join(format!("package-{id}")) && path.ends_with("plugin.opplugin.json");
        let archive = root.join(".removed");
        fs::create_dir_all(&archive)?;
        ensure!(
            fs::symlink_metadata(&archive)?.is_dir(),
            "Invalid archive directory"
        );
        let dst = tempfile::Builder::new()
            .prefix("removed-")
            .tempdir_in(archive)?
            .keep();
        if owned {
            fs::rename(folder, dst.join("package"))?;
        } else {
            // Keep adjacent user files untouched when a manual package shares a directory.
            fs::rename(path, dst.join(path.file_name().unwrap()))?;
        }
        for file in [update_path(root, id), root.join(format!(".{id}.previous"))] {
            if file.is_file() {
                fs::rename(&file, dst.join(file.file_name().unwrap()))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_counts_module_and_guide_and_resets_between_plugins() {
        let asset = |size| ReleaseAsset {
            file: Asset {
                name: String::new(),
                state: String::new(),
                size,
                digest: None,
            },
            checksum: None,
        };
        let progress = InstallProgress::default();
        progress.begin(Some(&asset(16385)), Some(&asset(256)));
        progress.advance(16384);
        assert_eq!(progress.bytes(), (16384, 16641));
        progress.advance(1);
        progress.advance(256);
        assert_eq!(progress.bytes(), (16641, 16641));
        progress.begin(None, Some(&asset(126)));
        assert_eq!(progress.bytes(), (0, 126));
    }

    #[test]
    fn multilingual_manifest_survives_pack_install_and_reload() -> Result<()> {
        let root = tempfile::tempdir()?;
        let fixture = include_bytes!("../../tests/fixtures/api2/capture-tools.opplugin.json");
        let mut manifest = PluginManifest::from_json(fixture).map_err(anyhow::Error::msg)?;
        let source = root.path().join("localized.opplugin.json");
        let archive = root.path().join("localized.opplugin");
        let installed = root.path().join("installed");
        fs::create_dir(&installed)?;
        let label = "x".repeat(198);
        let translated = crate::LocalizedText {
            en: label.clone(),
            zh_cn: label.clone(),
            zh_hant: label.clone(),
            ja: label.clone(),
            ko: label.clone(),
            es: label.clone(),
            pt_br: label.clone(),
            fr: label.clone(),
            de: label,
        };
        while manifest.actions.len() < 32 {
            let mut action = manifest.actions[0].clone();
            action.id = format!("action-{}", manifest.actions.len());
            manifest.actions.push(action);
        }
        for action in &mut manifest.actions {
            action.label = translated.clone();
        }
        let compact = serde_json::to_vec(&manifest)?;
        assert!(compact.len() <= MAX_MANIFEST, "{}", compact.len());
        assert!(manifest.to_json().unwrap().len() > MAX_MANIFEST);
        fs::write(&source, compact)?;
        LocalPackage::pack(&source, &archive)?;
        let package = LocalPackage::read(&archive)?;
        let reviewed = package.review()?;
        PluginRegistry::load(&installed, &[]).install_local(&installed, package)?;
        let reloaded = PluginRegistry::load(&installed, &[]);
        assert!(reloaded.diagnostics().is_empty());
        assert_eq!(reloaded.approval_key(&manifest.id), Some(reviewed.as_str()));
        Ok(())
    }

    #[test]
    fn local_package_requires_exact_entries_and_newer_version() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("test.opplugin");
        let bytes = include_bytes!("../../tests/fixtures/api2/capture-tools.opplugin.json");
        let mut m = PluginManifest::from_json(bytes).map_err(anyhow::Error::msg)?;
        let pack = |m: &PluginManifest, extra: bool| -> Result<LocalPackage> {
            let mut zip = zip::ZipWriter::new(File::create(&file)?);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("plugin.opplugin.json", opts)?;
            zip.write_all(m.to_json().map_err(anyhow::Error::msg)?.as_bytes())?;
            if extra {
                zip.start_file("../unexpected", opts)?;
            }
            drop(zip.finish()?);
            LocalPackage::read(&file)
        };
        let path = root.path().join("plugins");
        fs::create_dir(&path)?;
        m.platforms = vec![other_platform().into()];
        assert!(
            pack(&m, false)
                .err()
                .unwrap()
                .to_string()
                .contains(other_platform())
        );
        m.platforms.clear();
        assert!(pack(&m, true).is_err());
        let package = pack(&m, false)?;
        let reviewed = package.review()?;
        PluginRegistry::load(&path, &[]).install_local(&path, package)?;
        let current = PluginRegistry::load(&path, &[]);
        assert_eq!(current.approval_key(&m.id), Some(reviewed.as_str()));
        assert!(current.install_local(&path, pack(&m, false)?).is_err());
        m.version = "2.9.0".into();
        let replacement = pack(&m, false)?;
        assert_ne!(reviewed, replacement.review()?);
        current.install_local(&path, replacement)?;
        let next = PluginRegistry::load(&path, &[]);
        assert_eq!(next.plugin(&m.id).unwrap().version, "2.9.0");
        assert_ne!(next.approval_key(&m.id), current.approval_key(&m.id));
        Ok(())
    }
    fn other_platform() -> &'static str {
        if current_platform() == "macos-arm64" {
            "windows-x64"
        } else {
            "macos-arm64"
        }
    }

    #[test]
    fn catalog_upgrades_are_bound_to_source_version_and_previous_approval() -> Result<()> {
        let bytes = include_bytes!("../../tests/fixtures/api2/capture-tools.opplugin.json");
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("capture.opplugin.json"), bytes)?;
        let registry = PluginRegistry::load(root.path(), &[]);
        let manifest = PluginManifest::from_json(bytes).map_err(anyhow::Error::msg)?;
        let mut item = Listing {
            skill: None,
            tag: format!("v{}", manifest.version),
            manifest,
            module: None,
            embedded: None,
        };
        assert!(registry.catalog_update(&item).is_none());
        item.manifest.version = "2.9.0".into();
        assert!(registry.catalog_update(&item).is_none());
        item.tag = "v2.9.0".into();
        item.manifest.platforms = vec![other_platform().into()];
        assert!(!item.compatible());
        assert!(registry.catalog_update(&item).is_none());
        let empty = tempfile::tempdir()?;
        let fresh = PluginRegistry::load(empty.path(), &[]);
        assert!(
            fresh
                .install(empty.path(), &item)
                .unwrap_err()
                .to_string()
                .contains(other_platform())
        );
        assert_eq!(empty.path().read_dir()?.count(), 0);
        fs::write(
            empty.path().join("unsupported.opplugin.json"),
            item.manifest.to_json().unwrap(),
        )?;
        assert!(
            PluginRegistry::load(empty.path(), &[])
                .plugin(&item.manifest.id)
                .is_none()
        );
        item.manifest.platforms.clear();
        let update = registry.catalog_update(&item).context("expected update")?;
        item.manifest.repository.as_mut().unwrap().owner = "Other".into();
        assert!(registry.catalog_update(&item).is_none());
        registry.install_update(&item.manifest.id, &update, root.path())?;
        let loaded = PluginRegistry::load(root.path(), &[]);
        assert_eq!(loaded.plugin(&item.manifest.id).unwrap().version, "2.9.0");
        assert!(
            loaded
                .install_update(&item.manifest.id, &update, root.path())
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn source_paths() {
        assert_eq!(
            source_name("https://github.com/AreChen/openplayer-plugins/").unwrap(),
            "AreChen/openplayer-plugins"
        );
        for bad in [
            "git://foo/repo",
            "https://github.com/user/repo/tags",
            "foo/../secret",
            "x/@",
        ] {
            assert!(source_name(bad).is_err());
        }
    }
    #[test]
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[ignore = "requires a previous AI Subtitles package and the live release index"]
    fn github_subtitle_upgrade() -> Result<()> {
        let id = "dev.openplayer.ai.subtitles";
        let previous = PathBuf::from(
            std::env::var_os("OPENPLAYER_PREVIOUS_SUBTITLES").context("previous package")?,
        );
        let root = tempfile::tempdir()?;
        let installed = root.path().join(format!("package-{id}"));
        std::fs::create_dir(&installed)?;
        for name in ["plugin.opplugin.json", "plugin.exe"] {
            std::fs::copy(previous.join(name), installed.join(name))?;
        }
        let registry = PluginRegistry::load(root.path(), &[]);
        let old = registry.plugin(id).context("previous service")?;
        let item = index::fetch(&github_release_client()?, "AreChen/openplayer-plugins")?
            .context("missing catalog")?
            .into_iter()
            .find(|e| e.manifest.id == id)
            .context("market listing")?;
        let update = registry
            .catalog_update(&item)
            .context("compatible update")?;
        registry.install_update(id, &update, root.path())?;
        let new = PluginRegistry::load(root.path(), &[]);
        assert_eq!(
            new.plugin(id).context("new service")?.version,
            item.manifest.version
        );
        assert_ne!(registry.approval_key(id), new.approval_key(id));
        assert!(new.catalog_update(&item).is_none());
        new.rollback(root.path(), id)?;
        let restored = PluginRegistry::load(root.path(), &[]);
        assert_eq!(restored.approval_key(id), registry.approval_key(id));
        eprintln!(
            "AI Subtitles {} -> {} -> {}",
            old.version, item.manifest.version, old.version
        );
        Ok(())
    }

    #[test]
    #[ignore = "live official GitHub catalog"]
    fn github_catalog() -> Result<()> {
        let items = index::fetch(&github_release_client()?, "AreChen/openplayer-plugins")?
            .context("missing catalog")?;
        let root = tempfile::tempdir()?;
        let mut ids = vec![
            "dev.openplayer.capture.tools",
            "dev.openplayer.subtitle.typography",
            "dev.openplayer.network.stream",
            "dev.openplayer.iptv",
            "dev.openplayer.segment.export",
        ];
        if cfg!(all(windows, target_arch = "x86_64")) {
            ids.extend([
                "dev.openplayer.ai.subtitles",
                "dev.openplayer.dlssnr",
                "dev.openplayer.xefg",
            ]);
        }
        for id in &ids {
            let item = items
                .iter()
                .find(|l| l.manifest.id == *id)
                .with_context(|| format!("Missing official package {id}"))?;
            eprintln!("Installing {id} {}", item.manifest.version);
            PluginRegistry::load(root.path(), &[]).install(root.path(), item)?;
            let registry = PluginRegistry::load(root.path(), &[]);
            ensure!(
                registry.diagnostics().is_empty(),
                "{:?}",
                registry.diagnostics()
            );
            ensure!(
                !registry.is_bundled(id) && registry.approval_key(id).is_some_and(|key| key != *id),
                "Expected an external package"
            );
            if matches!(item.manifest.runtime, Some(Runtime::Native)) {
                ensure!(
                    registry
                        .native_module(id, registry.approval_key(id).unwrap())
                        .is_some(),
                    "Missing provider DLL"
                );
            }
        }
        for id in ids {
            PluginRegistry::load(root.path(), &[]).uninstall(root.path(), id)?;
            assert!(PluginRegistry::load(root.path(), &[]).plugin(id).is_none());
        }
        Ok(())
    }
}
