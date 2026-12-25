pub mod catalog;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use openplayer_plugin_sdk::{PluginManifest, PluginRepository};
use reqwest::blocking::Client;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    MAX_MANIFEST, MAX_SKILL, PACKAGE_SUFFIX, Package, PluginRegistry, read_file,
    tools::{check_skill, skill_path},
};
use openplayer_updater::{github_release_client, parse_checksum, small_body};

const RELEASE_PAGE_SIZE: usize = 50;
const RELEASE_LIST_LIMIT: usize = 4 * 1024 * 1024;
const CHECKSUM_LIMIT: usize = 1024;
const STORED_UPDATE_LIMIT: usize = 2 * (MAX_MANIFEST + super::MAX_SERVICE + MAX_SKILL) + 1024;
const NETWORK_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Asset {
    name: String,
    state: String,
    size: usize,
    digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct ReleaseAsset {
    file: Asset,
    checksum: Option<Asset>,
}

impl Release {
    fn skill(&self, manifest: &PluginManifest) -> Result<Option<ReleaseAsset>> {
        let Some(name) = skill_asset_name(manifest) else {
            return Ok(None);
        };
        self.asset(&name, MAX_SKILL)
            .filter(catalog::verified)
            .map(Some)
            .context("Missing verified plugin guide")
    }

    fn asset(&self, name: &str, limit: usize) -> Option<ReleaseAsset> {
        let find = |name: &str, limit| {
            self.assets
                .iter()
                .find(|asset| {
                    asset.name == name
                        && asset.state == "uploaded"
                        && (1..=limit).contains(&asset.size)
                })
                .cloned()
        };
        let file = find(name, limit)?;
        let checksum = if file.digest.is_none() {
            let name = format!("{name}.sha256");
            self.assets
                .iter()
                .find(|asset| asset.name == name && asset.state == "uploaded")
                .cloned()
        } else {
            None
        };
        Some(ReleaseAsset { file, checksum })
    }
}

fn skill_asset_name(manifest: &PluginManifest) -> Option<String> {
    skill_path(manifest)?;
    let stem = manifest
        .repository
        .as_ref()?
        .manifest
        .strip_suffix(PACKAGE_SUFFIX)?;
    Some(format!("{stem}.SKILL.md"))
}

fn download_skill(
    manifest: &PluginManifest,
    tag: &str,
    asset: Option<&ReleaseAsset>,
    progress: &catalog::InstallProgress,
) -> Result<Option<String>> {
    let text = if let Some(asset) = asset {
        let repo = manifest.repository.as_ref().context("Missing repository")?;
        let bytes = download(
            &github_release_client()?,
            repo,
            tag,
            asset,
            MAX_SKILL,
            Instant::now() + NETWORK_TIMEOUT,
            Some(progress),
        )?;
        Some(String::from_utf8(bytes)?)
    } else {
        None
    };
    check_skill(manifest, text.as_deref()).map_err(anyhow::Error::msg)?;
    Ok(text)
}

impl PluginUpdate {
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    pub fn needs_review(&self, current: &PluginManifest, official: &str) -> bool {
        let m = &self.manifest;
        m.repository
            .as_ref()
            .is_none_or(|r| !format!("{}/{}", r.owner, r.name).eq_ignore_ascii_case(official))
            || m.runtime != current.runtime
            || m.permissions
                .iter()
                .any(|p| !current.permissions.contains(p))
            || (m.ai.as_ref().is_some_and(|a| a.supported)
                && !current.ai.as_ref().is_some_and(|a| a.supported))
    }
}

/// A candidate verified against the registered repository and the current package.
#[derive(Clone, Debug)]
pub struct PluginUpdate {
    pub version: String,
    previous_approval: String,
    tag: String,
    manifest: PluginManifest,
    guest: Option<ReleaseAsset>,
    skill: Option<ReleaseAsset>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredUpdate {
    manifest: PluginManifest,
    guest_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skill: Option<String>,
}

impl PluginRegistry {
    pub fn check_update(&self, id: &str) -> Result<Option<PluginUpdate>> {
        let package = self.packages.get(id).context("Unknown plugin")?;
        let Some(repository) = &package.manifest.repository else {
            return Ok(None);
        };
        let client = github_release_client()?;
        let deadline = Instant::now() + NETWORK_TIMEOUT;
        let mut releases = Vec::new();
        for page in 1.. {
            let mut url = reqwest::Url::parse(&format!(
                "https://api.github.com/repos/{}/{}/releases",
                repository.owner, repository.name
            ))?;
            url.query_pairs_mut()
                .append_pair("per_page", &RELEASE_PAGE_SIZE.to_string())
                .append_pair("page", &page.to_string());
            let response = client
                .get(url)
                .header("Accept", "application/vnd.github+json")
                .timeout(remaining_time(deadline)?)
                .send()
                .context("Read plugin GitHub releases")?;
            let batch: Vec<Release> =
                serde_json::from_slice(&small_body(response, RELEASE_LIST_LIMIT)?)
                    .context("Invalid plugin release list")?;
            let last_page = batch.len() < RELEASE_PAGE_SIZE;
            releases.extend(batch);
            if last_page {
                break;
            }
        }
        select_update(package, repository, releases, |tag, asset, limit| {
            download(&client, repository, tag, asset, limit, deadline, None)
        })
    }

    pub fn install_update(&self, id: &str, update: &PluginUpdate, directory: &Path) -> Result<()> {
        self.install_update_with_progress(
            id,
            update,
            directory,
            &catalog::InstallProgress::default(),
        )
    }

    pub fn install_update_with_progress(
        &self,
        id: &str,
        update: &PluginUpdate,
        directory: &Path,
        progress: &catalog::InstallProgress,
    ) -> Result<()> {
        let package = self.packages.get(id).context("Unknown plugin")?;
        check_previous(package, update)?;
        progress.begin(update.guest.as_ref(), update.skill.as_ref());
        let guest = if let Some(asset) = &update.guest {
            let repository = update
                .manifest
                .repository
                .as_ref()
                .context("Missing plugin repository")?;
            let client = github_release_client()?;
            Some(download(
                &client,
                repository,
                &update.tag,
                asset,
                super::module_limit(update.manifest.runtime),
                Instant::now() + NETWORK_TIMEOUT,
                Some(progress),
            )?)
        } else {
            None
        };
        let skill = download_skill(
            &update.manifest,
            &update.tag,
            update.skill.as_ref(),
            progress,
        )?;
        store(directory, update, guest, skill, self.bundled)
    }
}

fn select_update(
    package: &Package,
    repository: &PluginRepository,
    releases: Vec<Release>,
    mut fetch: impl FnMut(&str, &ReleaseAsset, usize) -> Result<Vec<u8>>,
) -> Result<Option<PluginUpdate>> {
    let current = Version::parse(&package.manifest.version)?;
    let mut candidates: Vec<_> = releases
        .into_iter()
        .filter_map(|release| {
            let tag = release
                .tag_name
                .strip_prefix('v')
                .unwrap_or(&release.tag_name);
            let version = Version::parse(tag).ok()?;
            if release.draft || release.prerelease || !newer_stable(&version, &current) {
                return None;
            }
            let manifest = release.asset(&repository.manifest, MAX_MANIFEST)?;
            Some((version, release, manifest))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp_precedence(&a.0));

    let mut first_error = None;
    for (version, release, asset) in candidates {
        let result = (|| {
            let bytes = fetch(&release.tag_name, &asset, MAX_MANIFEST)?;
            let manifest = PluginManifest::from_json(&bytes).map_err(anyhow::Error::msg)?;
            verify_manifest(&package.manifest, &manifest)?;
            ensure!(
                Version::parse(&manifest.version)? == version,
                "Plugin version differs from its release tag"
            );
            let guest = if let Some(runtime) = manifest.runtime {
                let stem = repository
                    .manifest
                    .strip_suffix(PACKAGE_SUFFIX)
                    .context("Invalid plugin manifest filename")?;
                Some(
                    release
                        .asset(
                            &format!("{stem}.{}", runtime.extension()),
                            super::module_limit(Some(runtime)),
                        )
                        .context("Plugin release is missing its runtime module")?,
                )
            } else {
                None
            };
            Ok(PluginUpdate {
                skill: release.skill(&manifest)?,
                version: manifest.version.clone(),
                previous_approval: package.approval_key.clone(),
                tag: release.tag_name,
                manifest,
                guest,
            })
        })();
        match result {
            Ok(candidate) => return Ok(Some(candidate)),
            Err(error) if first_error.is_none() => first_error = Some(error),
            Err(_) => {}
        }
    }
    first_error.map_or(Ok(None), Err)
}

fn remaining_time(deadline: Instant) -> Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    ensure!(!remaining.is_zero(), "Plugin update request timed out");
    Ok(remaining)
}

fn download(
    client: &Client,
    repository: &PluginRepository,
    tag: &str,
    asset: &ReleaseAsset,
    limit: usize,
    deadline: Instant,
    progress: Option<&catalog::InstallProgress>,
) -> Result<Vec<u8>> {
    let get = |asset: &Asset,
               limit: usize,
               progress: Option<&catalog::InstallProgress>|
     -> Result<Vec<u8>> {
        // Acceptance builds may carry a detached folder of release assets.
        // Address them by the reviewed digest, then run the normal hash check below.
        if let Some(dir) = catalog::market::fixture_directory()
            && let Some(hash) = asset
                .digest
                .as_deref()
                .and_then(|d| d.strip_prefix("sha256:"))
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let file = dir.join("assets").join(hash);
            if file.is_file() {
                let bytes = read_file(&file, limit)?;
                ensure!(bytes.len() == asset.size, "Invalid fixture asset size");
                if let Some(p) = progress {
                    p.advance(bytes.len())
                }
                return Ok(bytes);
            }
        }
        let mut url = reqwest::Url::parse("https://github.com/")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid GitHub release URL"))?
            .extend([
                repository.owner.as_str(),
                repository.name.as_str(),
                "releases",
                "download",
                tag,
                &asset.name,
            ]);
        let response = client
            .get(url)
            .timeout(remaining_time(deadline)?)
            .send()
            .with_context(|| format!("Download plugin file {}", asset.name))?;
        let body = openplayer_updater::small_body_with_progress(response, limit, |n| {
            if let Some(p) = progress {
                p.advance(n);
            }
        })?;
        ensure!(
            body.len() == asset.size,
            "Plugin download does not match the release size"
        );
        Ok(body)
    };
    let expected_hash = if let Some(digest) = &asset.file.digest {
        let checksum = digest
            .strip_prefix("sha256:")
            .context("Invalid GitHub asset digest")?;
        let mut hash = [0; 32];
        hex::decode_to_slice(checksum, &mut hash).context("Invalid plugin SHA-256")?;
        Some(hash)
    } else if let Some(checksum) = &asset.checksum {
        Some(parse_checksum(
            &get(checksum, CHECKSUM_LIMIT, None)?,
            &asset.file.name,
        )?)
    } else {
        None
    };
    let body = get(&asset.file, limit, progress)?;
    if let Some(expected_hash) = expected_hash {
        ensure!(
            Sha256::digest(&body).as_slice() == expected_hash,
            "Plugin SHA-256 does not match the release"
        );
    }
    Ok(body)
}

fn newer_stable(candidate: &Version, current: &Version) -> bool {
    candidate.pre.is_empty() && candidate.cmp_precedence(current).is_gt()
}

fn same_repository(a: &PluginManifest, b: &PluginManifest) -> bool {
    a.repository
        .as_ref()
        .zip(b.repository.as_ref())
        .is_some_and(|(a, b)| {
            a.owner.eq_ignore_ascii_case(&b.owner)
                && a.name.eq_ignore_ascii_case(&b.name)
                && a.manifest == b.manifest
        })
}

fn verify_manifest(current: &PluginManifest, candidate: &PluginManifest) -> Result<()> {
    super::views::check_host(candidate).map_err(anyhow::Error::msg)?;
    ensure!(
        candidate.id == current.id,
        "The release belongs to a different plugin"
    );
    ensure!(
        (current.runtime == Some(openplayer_plugin_sdk::Runtime::Theme))
            == (candidate.runtime == Some(openplayer_plugin_sdk::Runtime::Theme))
            && (same_repository(current, candidate)
                || (current.runtime == Some(openplayer_plugin_sdk::Runtime::Theme)
                    && current.repository.is_none()
                    && candidate.repository.is_none())),
        "The plugin repository or release filename changed"
    );
    ensure!(
        newer_stable(
            &Version::parse(&candidate.version)?,
            &Version::parse(&current.version)?
        ),
        "The plugin update must be a newer stable version"
    );
    Ok(())
}

fn check_previous(package: &Package, update: &PluginUpdate) -> Result<()> {
    verify_manifest(&package.manifest, &update.manifest)?;
    ensure!(
        package.approval_key == update.previous_approval,
        "The plugin changed after checking for updates. Check again."
    );
    Ok(())
}

fn update_path(directory: &Path, id: &str) -> PathBuf {
    // The checked dotted ID cannot escape the directory. This filename also
    // does not match the normal manual-package scan.
    directory.join(format!(".{id}.opplugin-update.json"))
}

pub(super) fn load(directory: &Path, current: &Package) -> Result<Option<Package>> {
    if current.manifest.repository.is_none()
        && current.manifest.runtime != Some(openplayer_plugin_sdk::Runtime::Theme)
    {
        return Ok(None);
    }
    let path = update_path(directory, &current.manifest.id);
    let bytes = match read_file(&path, STORED_UPDATE_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Read stored plugin update"),
    };
    let cached: StoredUpdate =
        serde_json::from_slice(&bytes).context("Read stored plugin update")?;
    if verify_manifest(&current.manifest, &cached.manifest).is_err() {
        // A newly bundled version, or a replacement installed by hand, takes precedence.
        return Ok(None);
    }
    cached.manifest.validate().map_err(anyhow::Error::msg)?;
    let guest = cached
        .guest_hex
        .map(|encoded| {
            ensure!(
                encoded.len() <= 2 * super::module_limit(cached.manifest.runtime),
                "Stored guest exceeds the package size limit"
            );
            hex::decode(encoded).context("Read stored module")
        })
        .transpose()?;
    if let Some(bytes) = &guest {
        super::check_module(&cached.manifest, bytes).map_err(anyhow::Error::msg)?;
    }
    // A downloaded override always has a content-bound approval. A locally
    // editable version record cannot inherit the bundled package's approval.
    Package::new(cached.manifest, guest, cached.skill, false)
        .map(Some)
        .map_err(anyhow::Error::msg)
}

fn store(
    directory: &Path,
    update: &PluginUpdate,
    guest: Option<Vec<u8>>,
    skill: Option<String>,
    bundled: &'static [super::Builtin],
) -> Result<()> {
    check_skill(&update.manifest, skill.as_deref()).map_err(anyhow::Error::msg)?;
    ensure!(
        update.manifest.runtime.is_some() == guest.is_some(),
        "Missing plugin runtime files"
    );
    if let Some(bytes) = &guest {
        ensure!(
            bytes.len() <= super::module_limit(update.manifest.runtime),
            "Downloaded guest exceeds the package size limit"
        );
        super::check_module(&update.manifest, bytes).map_err(anyhow::Error::msg)?;
    }
    let snapshot = StoredUpdate {
        skill,
        manifest: update.manifest.clone(),
        guest_hex: guest.map(hex::encode),
    };
    let bytes = serde_json::to_vec(&snapshot)?;
    ensure!(
        bytes.len() <= STORED_UPDATE_LIMIT,
        "Plugin update exceeds the storage limit"
    );

    fs::create_dir_all(directory).context("Create plugin directory")?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".plugin-updates.lock"))
        .context("Open plugin update lock")?;
    lock.try_lock()
        .context("Another plugin update is being installed")?;
    let installed = PluginRegistry::load(directory, bundled);
    let current = installed
        .packages
        .get(&update.manifest.id)
        .context("The plugin was removed")?;
    check_previous(current, update)?;

    // Manifest and guest move together on the same filesystem. A failed
    // write or validation never replaces either of the installed files.
    let path = update_path(directory, &snapshot.manifest.id);
    let previous = directory.join(format!(".{}.previous", snapshot.manifest.id));
    if installed.updated(&snapshot.manifest.id) {
        catalog::atomic_replace(&previous, &read_file(&path, STORED_UPDATE_LIMIT)?)?;
    } else if previous.is_file() {
        fs::remove_file(previous)?;
    }
    let mut staged = tempfile::NamedTempFile::new_in(directory).context("Stage plugin update")?;
    staged.write_all(&bytes).context("Write plugin update")?;
    staged.as_file().sync_all().context("Flush plugin update")?;
    staged.persist(path).context("Install plugin update")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(wasm: bool) -> Result<(PluginManifest, Option<Vec<u8>>)> {
        let (json, guest): super::super::Builtin = if wasm {
            (
                include_bytes!("../tests/fixtures/api2/subtitle-typography.opplugin.json"),
                Some(include_bytes!(
                    "../tests/fixtures/api2/subtitle-typography.wasm"
                )),
            )
        } else {
            (
                include_bytes!("../tests/fixtures/api2/capture-tools.opplugin.json"),
                None,
            )
        };
        let mut manifest = PluginManifest::from_json(json).map_err(anyhow::Error::msg)?;
        manifest.id = "example.repository".into();
        manifest.version = "1.0.0".into();
        manifest.repository = Some(PluginRepository {
            owner: "Example".into(),
            name: "plugins".into(),
            manifest: "subtitles.opplugin.json".into(),
        });
        Ok((manifest, guest.map(<[u8]>::to_vec)))
    }

    fn released(tag: &str, files: &[(&str, usize)]) -> Release {
        Release {
            tag_name: format!("v{tag}"),
            draft: false,
            prerelease: false,
            assets: files
                .iter()
                .map(|(name, size)| Asset {
                    name: (*name).into(),
                    state: "uploaded".into(),
                    size: *size,
                    digest: None,
                })
                .collect(),
        }
    }

    #[test]
    fn selects_the_newest_matching_stable_manifest_by_version() -> Result<()> {
        let (current, _) = sample(false)?;
        let package =
            Package::new(current.clone(), None, None, false).map_err(anyhow::Error::msg)?;
        let repo = current.repository.as_ref().unwrap();
        let files = [(repo.manifest.as_str(), 10)];
        let mut draft = released("3.0.0", &files);
        draft.draft = true;
        let mut prerelease = released("2.0.0", &files);
        prerelease.prerelease = true;
        let mut queried = Vec::new();
        let selection = select_update(
            &package,
            repo,
            vec![
                draft,
                prerelease,
                released("3.0.0-beta.1", &files),
                released("4.0.0", &[]),
                released("1.0.9", &files),
                released("1.0.10", &files),
                released("1.1.0", &files),
            ],
            |tag, _, _| {
                queried.push(tag.to_owned());
                let mut manifest = current.clone();
                manifest.version = tag.trim_start_matches('v').into();
                if tag == "v1.1.0" {
                    manifest.repository.as_mut().unwrap().owner = "OtherPublisher".into();
                }
                Ok(serde_json::to_vec(&manifest)?)
            },
        )?
        .unwrap();
        assert_eq!(selection.version, "1.0.10");
        assert_eq!(queried, ["v1.1.0", "v1.0.10"]);
        Ok(())
    }

    #[test]
    fn loads_or_rejects_a_cached_guest_and_manifest_as_one_package() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (current, guest) = sample(true)?;
        let guest = guest.unwrap();
        let base_manifest = root.path().join("manual.opplugin.json");
        let base_guest = root.path().join("manual.wasm");
        fs::write(&base_manifest, serde_json::to_vec(&current)?)?;
        fs::write(&base_guest, &guest)?;
        let registry = PluginRegistry::load(root.path(), &[]);
        let package = registry.packages.get(&current.id).unwrap();
        let repo = current.repository.as_ref().unwrap();
        let mut next = current.clone();
        next.version = "1.0.1".into();
        let json = serde_json::to_vec(&next)?;
        let files = [
            (repo.manifest.as_str(), json.len()),
            ("subtitles.wasm", guest.len()),
        ];
        assert!(
            select_update(
                package,
                repo,
                vec![released("1.0.1", &files[..1])],
                |_, _, _| Ok(json.clone())
            )
            .is_err()
        );
        let update = select_update(package, repo, vec![released("1.0.1", &files)], |_, _, _| {
            Ok(json.clone())
        })?
        .unwrap();
        assert!(store(root.path(), &update, Some(vec![0]), None, &[]).is_err());
        assert!(!update_path(root.path(), &current.id).exists());
        store(root.path(), &update, Some(guest.clone()), None, &[])?;
        let updated = PluginRegistry::load(root.path(), &[]);
        assert!(updated.diagnostics().is_empty());
        assert_eq!(updated.plugin(&current.id), Some(&next));
        assert_ne!(
            updated.approval_key(&current.id),
            Some(package.approval_key.as_str())
        );
        assert!(!updated.is_bundled(&current.id));
        assert_eq!(fs::read(&base_guest)?, guest);
        assert_eq!(fs::read(&base_manifest)?, serde_json::to_vec(&current)?);
        assert!(store(root.path(), &update, Some(guest), None, &[]).is_err());

        let mut moved = current;
        moved.repository.as_mut().unwrap().name = "new-source".into();
        fs::write(&base_manifest, serde_json::to_vec(&moved)?)?;
        assert_eq!(
            PluginRegistry::load(root.path(), &[]).plugin(&moved.id),
            Some(&moved)
        );
        Ok(())
    }

    #[test]
    fn a_cached_override_does_not_inherit_bundled_approval() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (current, _) = sample(false)?;
        let bundled =
            Package::new(current.clone(), None, None, true).map_err(anyhow::Error::msg)?;
        let mut replacement = current.clone();
        replacement.version = "1.3.0".into();
        let snapshot = StoredUpdate {
            skill: None,
            manifest: replacement,
            guest_hex: None,
        };
        fs::write(
            update_path(root.path(), &current.id),
            serde_json::to_vec(&snapshot)?,
        )?;
        let updated = load(root.path(), &bundled)?.unwrap();
        assert!(!updated.bundled);
        assert_ne!(updated.approval_key, bundled.approval_key);
        assert_eq!(updated.manifest.version, "1.3.0");
        Ok(())
    }

    #[test]
    fn two_updates_and_two_rollbacks_preserve_the_original_package() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let (m, _) = sample(false)?;
        let file = root.join("example.opplugin.json");
        fs::write(&file, serde_json::to_vec(&m)?)?;
        for v in ["1.1.0", "1.2.0"] {
            let registry = PluginRegistry::load(root, &[]);
            let mut next = m.clone();
            next.version = v.into();
            let update = PluginUpdate {
                skill: None,
                manifest: next,
                version: v.into(),
                guest: None,
                tag: format!("v{v}"),
                previous_approval: registry.approval_key(&m.id).unwrap().into(),
            };
            registry.install_update(&m.id, &update, root)?;
        }
        for expected in ["1.1.0", "1.0.0"] {
            PluginRegistry::load(root, &[]).rollback(root, &m.id)?;
            assert_eq!(
                PluginRegistry::load(root, &[])
                    .plugin(&m.id)
                    .unwrap()
                    .version,
                expected
            );
        }
        assert_eq!(fs::read(&file)?, serde_json::to_vec(&m)?);
        Ok(())
    }
}
