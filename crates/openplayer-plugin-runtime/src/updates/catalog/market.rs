//! A signed root pins the channel, locale pages, details and images.
//! No URL, executable path or trust decision comes from a plugin.
use super::*;
use ring::signature::{ED25519, UnparsedPublicKey};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const MIB: usize = 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Root {
    schema: u8,
    channel: String,
    serial: u64,
    expires: u64,
    pages: Vec<Page>,
    revoked: BTreeSet<String>,
}
#[derive(Deserialize)]
struct Page {
    rows: String,
    locales: BTreeMap<String, String>,
}
#[derive(Clone, Deserialize, Debug)]
pub struct Card {
    pub id: String,
    pub version: String,
    pub source: String,
    pub kind: String,
    pub state: String,
    pub license: String,
    pub author: String,
    pub platforms: Vec<String>,
    pub previews: Vec<String>,
    pub runtime: String,
    pub minimum: String,
    pub listed: String,
    #[serde(default)]
    pub tags: Vec<String>,
    detail: String,
    #[serde(skip)]
    pub name: String,
    #[serde(skip)]
    pub description: String,
}
impl Card {
    pub fn compatible(&self) -> bool {
        (if self.platforms.is_empty() {
            !matches!(self.runtime.as_str(), "native" | "service")
                || current_platform() == "windows-x64"
        } else {
            self.platforms.iter().any(|s| s == current_platform())
        }) && Version::parse(&self.minimum)
            .is_ok_and(|min| min <= Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
    }
}
pub(crate) fn fixture_directory() -> Option<PathBuf> {
    let configured = option_env!("OPENPLAYER_TESTING_DIRECTORY")?;
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("market380")));
    Some(
        bundled
            .filter(|p| p.join("testing.json").is_file())
            .unwrap_or_else(|| configured.into()),
    )
}
fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}
fn key(testing: bool) -> Option<&'static str> {
    if testing {
        option_env!("OPENPLAYER_MARKET_TESTING_KEYS").or(Some(
            "31db1619bff34ded111cee50d7b81c807fe9a32034a245b5279705116db5bec9",
        ))
    } else {
        option_env!("OPENPLAYER_MARKET_STABLE_KEYS").or(Some(
            "c013c4b9a9729fe5cdffbd68c7c86d2432a4f947af65b0ae3ef1b9795f41aa76",
        ))
    }
    .filter(|s| !s.is_empty())
}
pub fn configured(testing: bool) -> bool {
    key(testing).is_some()
}
fn verify(bytes: &[u8], keys: &str, channel: &str, now: u64) -> Result<Root> {
    ensure!(bytes.len() <= MIB, "Market root too large");
    let env: Envelope = serde_json::from_slice(bytes)?;
    let signature = hex::decode(env.signature)?;
    ensure!(
        keys.split(',')
            .filter_map(|s| hex::decode(s.trim()).ok())
            .any(|k| UnparsedPublicKey::new(&ED25519, k)
                .verify(env.payload.as_bytes(), &signature)
                .is_ok()),
        "Invalid market signature"
    );
    let root: Root = serde_json::from_str(&env.payload)?;
    ensure!(
        root.schema == 6
            && root.channel == channel
            && root.serial > 0
            && root.expires > now
            && root.expires <= now + 15 * 86400
            && (1..=521).contains(&root.pages.len()),
        "Invalid or expired market"
    );
    Ok(root)
}
fn remember(path: &Path, serial: u64, digest: &str) -> Result<()> {
    let guard = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    // A batch of update checks may finish on several workers at once.
    guard.lock()?;
    if path.try_exists()? {
        let (old, prior): (u64, String) = serde_json::from_slice(&read_file(path, 256)?)?;
        ensure!(
            serial > old || (serial == old && prior == digest),
            "Market rollback or conflicting serial"
        );
        if serial == old {
            return Ok(());
        }
    }
    let mut next = tempfile::NamedTempFile::new_in(path.parent().context("Missing state")?)?;
    serde_json::to_writer(&mut next, &(serial, digest))?;
    next.as_file().sync_all()?;
    next.persist(path)?;
    Ok(())
}
fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
struct Transport {
    client: Client,
    cache: crate::cache::Cache,
    testing: bool,
}
impl Transport {
    fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>> {
        if self.testing
            && let Some(folder) = fixture_directory()
        {
            return Ok(read_file(&folder.join(name), limit)?);
        }
        let url = format!("https://arechen.github.io/openplayer-market/{name}");
        let response = self
            .client
            .get(url)
            .timeout(Duration::from_secs(15))
            .send()?
            .error_for_status()?;
        small_body(response, limit)
    }
    fn blob(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(hash(id), "Bad market digest");
        let check = |bytes: &[u8]| hex::encode(Sha256::digest(bytes)) == id;
        if let Ok(Some(data)) = self.cache.get(id)
            && check(&data)
        {
            return Ok(data);
        }
        let data = self.fetch(id, 512 * 1024)?;
        ensure!(check(&data), "Market digest mismatch");
        let _ = self.cache.put(id, &data);
        Ok(data)
    }
}
#[derive(Clone)]
pub struct Snapshot {
    transport: Arc<Transport>,
    root: Arc<Root>,
    state: PathBuf,
    identity: String,
}
impl Snapshot {
    pub fn open(dir: &Path, testing: bool) -> Result<Self> {
        let keys = key(testing).context("Market key not configured")?;
        let channel = if testing { "testing" } else { "stable" };
        let transport = Arc::new(Transport {
            client: github_release_client()?,
            cache: crate::cache::Cache::market(dir),
            testing,
        });
        let bytes = transport.fetch(&format!("{channel}.json"), MIB)?;
        let root = Arc::new(verify(&bytes, keys, channel, now()?)?);
        fs::create_dir_all(dir)?;
        let state = dir.join(format!("market-{channel}.serial"));
        let identity = hex::encode(Sha256::digest(&bytes));
        remember(&state, root.serial, &identity)?;
        Ok(Self {
            root,
            transport,
            state,
            identity,
        })
    }
    pub fn find(&self, id: &str) -> Result<Option<Card>> {
        ensure!(!self.revoked(id), "Package withdrawn");
        for page in 0..self.pages() {
            if let Some(card) = self.page(page, "en")?.into_iter().find(|c| c.id == id) {
                return Ok(Some(card));
            }
        }
        Ok(None)
    }
    pub fn current(&self, id: &str) -> Result<Listing> {
        let card = self.find(id)?.context("Plugin not listed")?;
        ensure!(card.state == "active", "Package retired");
        self.listing(&card)
    }
    pub fn check_update(&self, update: &PluginUpdate) -> Result<()> {
        let listing = self.current(&update.manifest.id)?;
        ensure!(
            listing.same_package(&update.manifest, &update.guest, &update.skill),
            "Market changed. Refresh and review again."
        );
        Ok(())
    }
    pub fn check_install(&self, listing: &Listing) -> Result<()> {
        let fresh = self.current(&listing.manifest.id)?;
        ensure!(
            fresh.same_package(&listing.manifest, &listing.module, &listing.skill),
            "Market changed. Refresh and review again."
        );
        Ok(())
    }
    pub fn revoked(&self, id: &str) -> bool {
        self.root.revoked.contains(id)
    }
    pub fn pages(&self) -> usize {
        self.root.pages.len()
    }
    pub fn page(&self, n: usize, lang: &str) -> Result<Vec<Card>> {
        let p = self.root.pages.get(n).context("Missing market page")?;
        let mut cards: Vec<Card> = serde_json::from_slice(&self.transport.blob(&p.rows)?)?;
        let lang = match lang {
            "zh-CN" => "zhCn",
            "zh-Hant" => "zhHant",
            "pt-BR" => "ptBr",
            other => other.split('-').next().unwrap_or("en"),
        };
        let texts: Vec<(String, String)> = serde_json::from_slice(
            &self.transport.blob(
                p.locales
                    .get(lang)
                    .or_else(|| p.locales.get("en"))
                    .context("Missing locale")?,
            )?,
        )?;
        ensure!(
            texts.len() == cards.len() && cards.len() <= 96,
            "Invalid market page"
        );
        for (c, (name, desc)) in cards.iter_mut().zip(texts) {
            ensure!(
                source_name(&c.source)? == c.source
                    && hash(&c.detail)
                    && c.previews.len() <= 6
                    && c.previews.iter().all(|s| hash(s))
                    && matches!(c.state.as_str(), "active" | "deprecated")
                    && !self.revoked(&c.id),
                "Invalid listing"
            );
            c.name = name;
            c.description = desc;
        }
        Ok(cards)
    }
    pub fn listing(&self, c: &Card) -> Result<Listing> {
        ensure!(
            now()? < self.root.expires && !self.revoked(&c.id),
            "Market expired or withdrawn"
        );
        remember(&self.state, self.root.serial, &self.identity)?;
        let mut items = index::parse(&c.source, 5, &self.transport.blob(&c.detail)?)?;
        ensure!(
            items.len() == 1
                && items[0].manifest.id == c.id
                && items[0].manifest.version == c.version,
            "Package identity changed"
        );
        Ok(items.remove(0))
    }
    pub fn image(&self, digest: &str) -> Result<Vec<u8>> {
        let bytes = self.transport.blob(digest)?;
        let format = image::guess_format(&bytes)?;
        ensure!(
            matches!(format, image::ImageFormat::WebP | image::ImageFormat::Png),
            "Unsupported preview"
        );
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(1920);
        limits.max_image_height = Some(1200);
        limits.max_alloc = Some(32 << 20);
        reader.limits(limits);
        let decoded = reader.decode()?.thumbnail(960, 600);
        let mut output = std::io::Cursor::new(Vec::new());
        decoded.write_to(&mut output, image::ImageFormat::Png)?;
        Ok(output.into_inner())
    }
}

impl Listing {
    fn same_package(
        &self,
        manifest: &PluginManifest,
        module: &Option<ReleaseAsset>,
        skill: &Option<ReleaseAsset>,
    ) -> bool {
        serde_json::to_value(&self.manifest)
            .is_ok_and(|m| serde_json::to_value(manifest).is_ok_and(|other| m == other))
            && &self.module == module
            && &self.skill == skill
    }
    pub fn preview_theme(&self) -> Result<crate::theme::ThemeBundle> {
        ensure!(
            self.manifest.runtime == Some(Runtime::Theme),
            "Expected theme"
        );
        crate::theme::ThemeBundle::decode(
            &self
                .download(&InstallProgress::default())?
                .context("Missing theme")?,
        )
    }
    pub fn download_size(&self) -> usize {
        self.module
            .iter()
            .chain(self.skill.iter())
            .map(|a| a.file.size)
            .sum()
    }
}
#[test]
fn signatures_expiration_and_rollback() -> Result<()> {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let pair = Ed25519KeyPair::from_seed_unchecked(&[11; 32]).unwrap();
    let key = hex::encode(pair.public_key());
    let payload = r#"{"schema":6,"channel":"testing","serial":5,"expires":12,"pages":[{"rows":"a","locales":{}}],"revoked":[]}"#;
    let signature = hex::encode(pair.sign(payload.as_bytes()));
    let bytes = serde_json::to_vec(&serde_json::json!({"payload":payload,"signature":signature}))?;
    assert!(verify(&bytes, &key, "testing", 10).is_ok());
    assert!(verify(&bytes, &key, "stable", 10).is_err());
    assert!(verify(&bytes, &key, "testing", 12).is_err());
    assert!(verify(&bytes, "00", "testing", 10).is_err());
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("serial");
    remember(&file, 3, "a")?;
    assert!(remember(&file, 2, "a").is_err());
    assert!(remember(&file, 3, "b").is_err());
    remember(&file, 4, "c")?;
    Ok(())
}
