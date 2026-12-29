use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, Url, blocking::Client, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const RELEASE_PATH: &str = "repos/AreChen/OpenPlayer/releases";
const DOWNLOAD_PATH: &str = "AreChen/OpenPlayer/releases/download";
const PAGE_SIZE: usize = 100;
const RELEASE_LIST_LIMIT: usize = 16 * 1024 * 1024;
const CHECKSUM_LIMIT: u64 = 1024;
const PACKAGE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug)]
pub enum Target {
    #[cfg(any(windows, test))]
    WindowsNsis,
    #[cfg(any(target_os = "macos", test))]
    MacDmg,
    #[cfg(any(target_os = "linux", test))]
    LinuxDeb,
    #[cfg(any(target_os = "linux", test))]
    LinuxAppImage,
}

impl Target {
    fn asset_name(self, version: &str, arch: &str) -> Option<String> {
        let suffix = match (self, arch) {
            #[cfg(any(windows, test))]
            (Self::WindowsNsis, "x86_64") => "x64-setup.exe",
            #[cfg(any(target_os = "macos", test))]
            (Self::MacDmg, "aarch64") => "arm64.dmg",
            #[cfg(any(target_os = "macos", test))]
            (Self::MacDmg, "x86_64") if stable_version(version)?[0] < 4 => "x64.dmg",
            #[cfg(any(target_os = "linux", test))]
            (Self::LinuxDeb, "x86_64") => "amd64.deb",
            #[cfg(any(target_os = "linux", test))]
            (Self::LinuxAppImage, "x86_64") => "amd64.AppImage",
            _ => return None,
        };
        Some(format!("OpenPlayer_{version}_{suffix}"))
    }
}

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    tag: String,
    name: String,
    size: u64,
    checksum_size: u64,
    #[cfg(any(windows, test))]
    fallback: Option<Box<Update>>,
    source: Source,
}

impl Update {
    #[cfg(any(windows, test))]
    pub fn full_package(&self) -> Option<Self> {
        self.fallback.as_deref().cloned()
    }

    #[cfg(any(windows, test))]
    fn prefer_lite(mut self, release: &Release, digest: &str) -> Self {
        let name = format!("OpenPlayer_{}_x64-update-{digest}.exe", self.version);
        if let Some(size) = release.asset_size(&name, self.size.saturating_sub(1))
            && let Some(checksum_size) =
                release.asset_size(&format!("{name}.sha256"), CHECKSUM_LIMIT)
        {
            self.fallback = Some(Box::new(self.clone()));
            self.name = name;
            self.size = size;
            self.checksum_size = checksum_size;
        }
        self
    }

    pub fn is_lightweight(&self) -> bool {
        #[cfg(any(windows, test))]
        {
            self.fallback.is_some()
        }
        #[cfg(not(any(windows, test)))]
        {
            false
        }
    }

    pub fn size_bytes(&self) -> u64 {
        self.size
    }
}

#[derive(Debug)]
pub struct DownloadedUpdate {
    lease: File,
    path: PathBuf,
    size: u64,
    sha256: [u8; 32],
    #[cfg(windows)]
    pub full_package: Option<Update>,
}

impl DownloadedUpdate {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn verify(&self, path: &Path) -> Result<()> {
        let mut file = File::open(path).context("open staged update package")?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() == self.size,
            "update package size does not match the release"
        );
        verify_body(&mut file, &mut io::sink(), self.size, self.sha256, |_| {})
    }

    pub fn remove(self) -> Result<()> {
        fs::remove_file(&self.path).context("remove staged update package")?;
        if let Some(directory) = self.path.parent() {
            drop(self.lease);
            fs::remove_file(directory.join(".owner"))?;
            fs::remove_dir(directory).context("remove update staging directory")?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
}

impl Release {
    fn asset_size(&self, name: &str, limit: u64) -> Option<u64> {
        self.assets
            .iter()
            .find(|asset| asset.name == name && asset.state == "uploaded")
            .map(|asset| asset.size)
            .filter(|size| (1..=limit).contains(size))
    }
}

type Version = [u32; 3];

#[derive(Default)]
pub struct Offers {
    pub regular: Option<Update>,
    pub upgrade: Option<Update>,
}

pub fn check(target: Target) -> Result<Option<Update>> {
    Ok(check_offers(target)?.regular)
}

pub fn check_offers(target: Target) -> Result<Offers> {
    let current = stable_version(env!("CARGO_PKG_VERSION")).context("unsupported app version")?;
    offers_from(
        current,
        target,
        std::env::consts::ARCH,
        Source::configured()?,
    )
}

pub fn test_updates_enabled() -> bool {
    matches!(Source::configured(), Ok(Source::Local(_)))
}

#[cfg(test)]
fn check_from(
    current: Version,
    target: Target,
    arch: &str,
    source: Source,
) -> Result<Option<Update>> {
    Ok(offers_from(current, target, arch, source)?.regular)
}

fn offers_from(current: Version, target: Target, arch: &str, source: Source) -> Result<Offers> {
    // Package availability can depend on the version (Intel Macs through 3.x).
    // Candidates::include keeps regular offers on the running major.
    let [major, minor, patch] = current;
    if major < 2
        || target
            .asset_name(&format!("{major}.{minor}.{patch}"), arch)
            .is_none()
    {
        return Ok(Offers::default());
    }
    let client = source.client()?;
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let mut offers = Candidates::default();
    for page in 1.. {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "update check timed out");
        let mut url = source.url("api.github.com", RELEASE_PATH)?;
        url.query_pairs_mut()
            .append_pair("per_page", &PAGE_SIZE.to_string())
            .append_pair("page", &page.to_string());
        let response = client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .timeout(remaining)
            .send()
            .context("fetch update release list")?;
        let body = small_body(response, RELEASE_LIST_LIMIT)?;
        let releases: Vec<Release> =
            serde_json::from_slice(&body).context("invalid update release list")?;
        let last_page = releases.len() < PAGE_SIZE;
        offers.include(&releases, current, target, arch, &source);
        if last_page {
            break;
        }
    }
    Ok(offers.finish())
}

#[cfg(any(windows, test))]
fn runtime_digest(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || !(1..=PACKAGE_LIMIT).contains(&metadata.len()) {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut block = vec![0; 256 * 1024];
    loop {
        let n = file.read(&mut block).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&block[..n]);
    }
    Some(hex::encode(hasher.finalize()))
}

#[derive(Default)]
struct Candidates {
    regular: Option<(Version, Update)>,
    upgrade: Option<(Version, Update)>,
}

impl Candidates {
    fn include(
        &mut self,
        page: &[Release],
        current: Version,
        target: Target,
        arch: &str,
        source: &Source,
    ) {
        let consider = |slot: &mut Option<(Version, Update)>, major| {
            if let Some(item) = latest_update(page, current, major, target, arch, source)
                && slot.as_ref().is_none_or(|old| old.0 < item.0)
            {
                *slot = Some(item);
            }
        };
        consider(&mut self.regular, current[0]);
        if current[0] == 2 && current >= [2, 5, 1] {
            consider(&mut self.upgrade, 3);
        }
    }

    fn finish(self) -> Offers {
        Offers {
            regular: self.regular.map(|(_, update)| update),
            upgrade: self.upgrade.map(|(_, update)| update),
        }
    }
}

fn latest_update(
    releases: &[Release],
    current: Version,
    major: u32,
    target: Target,
    arch: &str,
    source: &Source,
) -> Option<(Version, Update)> {
    #[cfg(any(windows, test))]
    let digest = std::sync::OnceLock::new();
    releases
        .iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| {
            let version = stable_version(release.tag_name.strip_prefix('v')?)?;
            if version[0] != major || version <= current {
                return None;
            }
            let [major, minor, patch] = version;
            let version_text = format!("{major}.{minor}.{patch}");
            let name = target.asset_name(&version_text, arch)?;
            let size = release.asset_size(&name, PACKAGE_LIMIT)?;
            let checksum_size = release.asset_size(&format!("{name}.sha256"), CHECKSUM_LIMIT)?;
            let full = Update {
                version: version_text,
                tag: release.tag_name.clone(),
                name,
                size,
                checksum_size,
                #[cfg(any(windows, test))]
                fallback: None,
                source: source.clone(),
            };
            #[cfg(any(windows, test))]
            if major == current[0]
                && matches!(target, Target::WindowsNsis)
                && release
                    .assets
                    .iter()
                    .any(|a| a.name.contains("_x64-update-"))
                && let Some(hash) = digest.get_or_init(|| {
                    runtime_digest(&std::env::current_exe().ok()?.with_file_name("libmpv-2.dll"))
                })
            {
                return Some((version, full.prefer_lite(release, hash)));
            }
            Some((version, full))
        })
        .max_by_key(|(version, _)| *version)
}

fn stable_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let mut next = || {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        part.parse::<u32>().ok()
    };
    let version = [next()?, next()?, next()?];
    parts.next().is_none().then_some(version)
}

pub fn download(update: &Update, staging_directory: &Path) -> Result<DownloadedUpdate> {
    download_with_progress(update, staging_directory, |_| {})
}

/// Reports cumulative bytes written. Only a successful return means the package is verified.
pub fn download_with_progress(
    update: &Update,
    staging_directory: &Path,
    progress: impl FnMut(u64),
) -> Result<DownloadedUpdate> {
    let client = update.source.client()?;
    let asset = format!("{DOWNLOAD_PATH}/{}/{}", update.tag, update.name);
    let checksum_url = update
        .source
        .url("github.com", &format!("{asset}.sha256"))?;
    let checksum_body = small_body(
        client
            .get(checksum_url)
            .timeout(CHECK_TIMEOUT)
            .send()
            .context("fetch update checksum")?,
        CHECKSUM_LIMIT as usize,
    )?;
    ensure!(
        checksum_body.len() as u64 == update.checksum_size,
        "update checksum size does not match the release"
    );
    let sha256 = parse_checksum(&checksum_body, &update.name)?;

    fs::create_dir_all(staging_directory).context("create update cache")?;
    let directory = tempfile::Builder::new()
        .prefix("download-")
        .tempdir_in(staging_directory)
        .context("create update staging directory")?;
    let mut lease = File::create_new(directory.path().join(".owner"))?;
    lease.try_lock()?;
    std::io::Write::write_all(&mut lease, update.name.as_bytes())?;
    let path = directory.path().join(&update.name);
    let mut file = File::create_new(path).context("create staged update package")?;
    let url = update.source.url("github.com", &asset)?;
    let mut response = client
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .context("download update package")?;
    require_ok(&response)?;
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size == update.size),
        "update package size does not match the release"
    );
    verify_body(&mut response, &mut file, update.size, sha256, progress)?;
    file.sync_all().context("sync staged update package")?;
    drop(file);

    Ok(DownloadedUpdate {
        lease,
        path: directory.keep().join(&update.name),
        size: update.size,
        #[cfg(windows)]
        full_package: update.full_package(),
        sha256,
    })
}

mod cleanup;
pub use cleanup::clean_staging;

pub fn parse_checksum(bytes: &[u8], name: &str) -> Result<[u8; 32]> {
    let line = std::str::from_utf8(bytes).context("invalid update checksum text")?;
    let mut fields = line.trim_end_matches(['\r', '\n']).split_ascii_whitespace();
    let digest = fields.next().context("missing update checksum")?;
    let file = fields.next().context("missing update checksum filename")?;
    ensure!(
        file.strip_prefix('*').unwrap_or(file) == name
            && fields.next().is_none()
            && line.lines().count() == 1,
        "update checksum names a different package"
    );
    let mut sha256 = [0; 32];
    hex::decode_to_slice(digest, &mut sha256).context("invalid update SHA-256")?;
    Ok(sha256)
}

fn verify_body(
    input: &mut impl Read,
    output: &mut impl Write,
    size: u64,
    sha256: [u8; 32],
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut bounded = input.take(size + 1);
    let mut hasher = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    let mut total = 0;
    loop {
        let count = bounded.read(&mut buffer).context("read update package")?;
        if count == 0 {
            break;
        }
        total += count as u64;
        ensure!(total <= size, "update package exceeds the declared size");
        hasher.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .context("write staged update package")?;
        progress(total);
    }
    ensure!(total == size, "update package download is incomplete");
    ensure!(
        hasher.finalize().as_slice() == sha256,
        "update package SHA-256 does not match the release"
    );
    Ok(())
}

fn require_ok(response: &reqwest::blocking::Response) -> Result<()> {
    ensure!(
        response.status() == StatusCode::OK,
        "update server returned HTTP {}",
        response.status()
    );
    Ok(())
}

pub fn small_body(response: reqwest::blocking::Response, limit: usize) -> Result<Vec<u8>> {
    small_body_with_progress(response, limit, |_| {})
}

/// Report payload bytes as they arrive, retaining the response size bound.
pub fn small_body_with_progress(
    response: reqwest::blocking::Response,
    limit: usize,
    mut received: impl FnMut(usize),
) -> Result<Vec<u8>> {
    require_ok(&response)?;
    let mut reader = response.take(limit.saturating_add(1) as u64);
    let mut body = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let size = reader
            .read(&mut chunk)
            .context("read update server response")?;
        if size == 0 {
            return Ok(body);
        }
        ensure!(
            size <= limit - body.len(),
            "update server response is too large"
        );
        body.extend_from_slice(&chunk[..size]);
        received(size);
    }
}

pub fn github_release_client() -> Result<Client> {
    Source::GitHub.client()
}

#[derive(Clone, Debug)]
enum Source {
    GitHub,
    Local(Url),
}

impl Source {
    fn configured() -> Result<Self> {
        if option_env!("OPENPLAYER_ENABLE_TEST_UPDATES") == Some("1")
            && let Some(origin) = std::env::var_os("OPENPLAYER_TEST_UPDATE_ORIGIN")
        {
            return Self::local(origin.to_str().context("invalid test update origin")?);
        }
        Ok(Self::GitHub)
    }

    fn local(origin: &str) -> Result<Self> {
        let origin = Url::parse(origin).context("invalid test update origin")?;
        ensure!(
            origin.scheme() == "http"
                && matches!(origin.host_str(), Some("127.0.0.1" | "[::1]"))
                && origin.port().is_some()
                && origin.path() == "/"
                && origin.query().is_none()
                && origin.fragment().is_none()
                && origin.username().is_empty()
                && origin.password().is_none(),
            "test update origin must be a literal loopback HTTP origin with a port"
        );
        Ok(Self::Local(origin))
    }

    fn url(&self, host: &str, path: &str) -> Result<Url> {
        match self {
            Self::GitHub => Ok(Url::parse(&format!("https://{host}/{path}"))?),
            Self::Local(origin) => Ok(origin.join(path)?),
        }
    }

    fn client(&self) -> Result<Client> {
        let source = self.clone();
        let builder = Client::builder()
            .user_agent(concat!("OpenPlayer/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(8))
            .referer(false)
            .redirect(Policy::custom(move |attempt| {
                if attempt.previous().len() < 5 && source.allows(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("unexpected update download redirect")
                }
            }));
        let builder = match self {
            Self::GitHub => builder.https_only(true),
            Self::Local(_) => builder.no_proxy(),
        };
        builder.build().context("initialize update HTTP client")
    }

    fn allows(&self, url: &Url) -> bool {
        match self {
            Self::GitHub => {
                url.scheme() == "https"
                    && url.port_or_known_default() == Some(443)
                    && matches!(
                        url.host_str(),
                        Some(
                            "api.github.com"
                                | "github.com"
                                | "objects.githubusercontent.com"
                                | "release-assets.githubusercontent.com"
                        )
                    )
                    && url.username().is_empty()
                    && url.password().is_none()
            }
            Self::Local(origin) => url.origin() == origin.origin(),
        }
    }
}

#[cfg(test)]
mod tests;
