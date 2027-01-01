//! The database lives beside plugin data. Only the host ever sees file names,
//! source identifiers, credentials or stream locators in their original form.
use super::*;
use openplayer_catalog::{Entry, Newest, Pages};
use openplayer_metadata::{Kind, Metadata};
use redb::ReadableTableMetadata;
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, RwLock, RwLockReadGuard, Weak},
    time::{SystemTime, UNIX_EPOCH},
};

mod projection;

const RECORDS: TableDefinition<&str, &[u8]> = TableDefinition::new("media");
const SETTINGS: TableDefinition<&str, &[u8]> = TableDefinition::new("preferences");

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn key(prefix: char, parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    format!("{prefix}{}", hex::encode(&hash.finalize()[..16]))
}

pub(super) fn clean(text: &str, max: usize) -> String {
    clean_text(text, max, false)
}

pub(super) fn overview(text: &str) -> String {
    clean_text(text, 1800, true)
}

fn clean_text(text: &str, max: usize, multiline: bool) -> String {
    text[..text.floor_char_boundary(max)]
        .chars()
        .map(|c| {
            if c.is_control() && !(multiline && c == '\n') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Source {
    pub id: String,
    pub label: String,
    pub protocol: String,
    #[serde(default)]
    pub declaration: String,
    pub endpoint: String,
    pub username: String,
    pub account: String,
    #[serde(default)]
    pub authenticated: bool,
    pub root: String,
    pub category: String,
    pub recursive: bool,
    pub sync: bool,
    pub transcode: bool,
    pub status: String,
    pub refreshed: u64,
}

impl Source {
    pub fn local(&self) -> bool {
        self.protocol == "local"
    }
    pub fn connection(&self) -> bool {
        !self.local() && self.account.is_empty()
    }
    pub fn path(&self, item: &Record) -> Result<PathBuf> {
        ensure!(self.local() && self.id == item.source, "Unavailable source");
        let root = Path::new(&self.root);
        let path = root.join(&item.locator);
        ensure!(
            root.is_absolute()
                && path.starts_with(root)
                && path.canonicalize()? == path
                && path.is_file()
                && previews::is_video_file(&path),
            "Unavailable file"
        );
        Ok(path)
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub(super) struct Record {
    pub id: String,
    pub source: String,
    pub locator: String,
    pub name: String,
    pub signature: String,
    pub meta: Metadata,
    pub position: u64,
    pub duration: u64,
    pub added: u64,
    pub played: u64,
    pub watched: bool,
    pub favorite: bool,
    pub missing: bool,
    pub has_poster: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub series_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub season_id: String,
    #[serde(default)]
    pub manual_series: bool,
    pub manual_title: Option<String>,
    pub manual_notes: Option<String>,
    pub ai_title: String,
    pub ai_notes: String,
    pub custom_cover: String,
    pub custom_backdrop: String,
    pub tags: Vec<String>,
    #[serde(skip)]
    pub search: crate::player::search::SearchIndex,
}

#[derive(PartialEq, Eq, Hash)]
pub(super) enum SeriesKey<'a> {
    Provider(&'a str, &'a str),
    Title(&'a str, &'a str),
}

impl Entry for Record {
    fn source(&self) -> &str {
        &self.source
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn added(&self) -> u64 {
        self.added
    }
}

impl Record {
    pub fn title(&self) -> &str {
        if let Some(title) = self.manual_title.as_deref() {
            return title;
        }
        if !self.ai_title.is_empty() && self.meta.tmdb_id.is_none() {
            return &self.ai_title;
        }
        if self.meta.title.is_empty() {
            &self.name
        } else {
            &self.meta.title
        }
    }
    pub fn summary(&self) -> &str {
        self.manual_notes.as_deref().unwrap_or_else(|| {
            if !self.meta.overview.is_empty() {
                &self.meta.overview
            } else {
                &self.ai_notes
            }
        })
    }
    pub fn done(&self) -> bool {
        self.watched
            || (self.duration > 0 && self.position >= self.duration.saturating_mul(95) / 100)
    }
    pub fn in_progress(&self) -> bool {
        self.position > 0 && !self.done() && !self.missing
    }
    pub fn course(&self) -> bool {
        self.meta.kind == Kind::Course
    }
    // Use borrowed keys inside the index. Only materialize opaque IDs at the
    // plugin boundary, rather than hashing each episode on every page.
    pub fn series_key(&self) -> Option<SeriesKey<'_>> {
        if self.meta.series.is_empty() {
            None
        } else if !self.series_id.is_empty() && !self.manual_series {
            Some(SeriesKey::Provider(&self.source, &self.series_id))
        } else {
            Some(SeriesKey::Title(&self.source, &self.meta.series))
        }
    }
    pub fn group(&self) -> String {
        match self.series_key() {
            Some(SeriesKey::Provider(source, id)) => key('g', &[source, "series", id]),
            Some(SeriesKey::Title(source, title)) => key('g', &[source, title]),
            None => String::new(),
        }
    }
    pub fn rebuild(&mut self) {
        let title = self.title();
        self.search = crate::player::search::SearchIndex::new(
            &[
                self.name.as_str(),
                if title == self.name { "" } else { title },
                &self.meta.series,
                &self.meta.original_title,
                &self.meta.collection,
                &self.meta.genres.join(" "),
                &self.meta.cast.join(" "),
                &self.tags.join(" "),
            ],
            self.summary(),
        );
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.id == key('m', &[&self.source, &self.locator]) && !self.locator.contains('\0'),
            "Invalid record"
        );
        Ok(())
    }
}

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Config {
    pub sources: BTreeMap<String, Source>,
    pub collections: BTreeMap<String, Vec<String>>,
    pub options: BTreeMap<String, String>,
    pub excluded: HashSet<String>,
}

// Series are not playable records. Store one projection per server series,
// independently of the episode count and the user's settings.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Show {
    pub meta: Metadata,
    pub tag: String,
}

pub(super) type Shows = HashMap<String, Show>;

#[derive(Default)]
pub(super) struct Index {
    pub shows: HashMap<String, Shows>,
    pub config: Config,
    pub records: HashMap<String, Record>,
    pub newest: Newest,
    pub pages: Pages<CatalogQuery>,
    pub revision: u64,
}

impl Index {
    fn decode(config: &Config, id: &str, data: &[u8]) -> Result<Record> {
        let record: Record = serde_json::from_slice(data)?;
        record.validate()?;
        ensure!(
            id == record.id && config.sources.contains_key(&record.source),
            "Invalid index"
        );
        Ok(record)
    }

    fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let db = openplayer_storage::read_database(path)?;
        let txn = db.begin_read()?;
        let mut index = Self::default();
        let settings = txn.open_table(SETTINGS)?;
        if let Some(data) = settings.get("catalog")? {
            index.config = serde_json::from_slice(data.value())?;
        }
        for source in index
            .config
            .sources
            .values()
            .filter(|s| matches!(s.protocol.as_str(), "jellyfin" | "openlist-media"))
        {
            if let Some(data) = settings.get(format!("shows.{}", source.id).as_str())? {
                index
                    .shows
                    .insert(source.id.clone(), serde_json::from_slice(data.value())?);
            }
        }
        let records = txn.open_table(RECORDS)?;
        let len = records.len()?.try_into()?;
        index.records.reserve(len);
        let decode = |id: &str, data: &[u8]| -> Result<Record> {
            let mut record = Self::decode(&index.config, id, data)?;
            record.rebuild();
            Ok(record)
        };
        if len < 8192
            || openplayer_tasks::BACKGROUND.load() != openplayer_tasks::Load::Idle
            || !std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4)
        {
            for pair in records.iter()? {
                let (id, data) = pair?;
                let record = decode(id.value(), data.value())?;
                index.records.insert(record.id.clone(), record);
            }
        } else {
            // IDs are m followed by hexadecimal hash digits. Split one read
            // snapshot into disjoint ranges, including any invalid keys so a
            // corrupt record still fails validation. Bound temporary storage
            // to batches rather than cloning a complete second catalog.
            let ranges = [records.range(.."m8")?, records.range("m8"..)?];
            std::thread::scope(|scope| -> Result<()> {
                let (tx, rx) = std::sync::mpsc::sync_channel(2);
                let workers = ranges.map(|range| {
                    let tx = tx.clone();
                    scope.spawn(move || -> Result<()> {
                        let mut batch = Vec::with_capacity(128);
                        for pair in range {
                            let (id, data) = pair?;
                            batch.push(decode(id.value(), data.value())?);
                            if batch.len() == 128 {
                                tx.send(batch)
                                    .map_err(|_| anyhow::anyhow!("Catalog closed"))?;
                                batch = Vec::with_capacity(128);
                            }
                        }
                        tx.send(batch)
                            .map_err(|_| anyhow::anyhow!("Catalog closed"))
                    })
                });
                drop(tx);
                for batch in rx {
                    for record in batch {
                        index.records.insert(record.id.clone(), record);
                    }
                }
                for worker in workers {
                    worker
                        .join()
                        .map_err(|_| anyhow::anyhow!("Catalog worker failed"))??;
                }
                Ok(())
            })?;
        }
        index.newest = Newest::build(&index.records);
        Ok(index)
    }
}

pub(super) struct Changes {
    pub shows: Option<(String, Shows)>,
    pub config: Config,
    pub edits: HashMap<String, Option<Record>>,
}
impl Changes {
    pub fn put(&mut self, mut record: Record) {
        record.rebuild();
        self.edits.insert(record.id.clone(), Some(record));
    }
    pub fn remove(&mut self, id: &str) {
        self.edits.insert(id.to_owned(), None);
        for members in self.config.collections.values_mut() {
            members.retain(|m| m != id);
        }
    }
}

/// Keep the searchable projection in memory while the plugin is active. Open
/// redb only for a read or a transactional patch. Never hold a UI lock for I/O.
pub(super) struct Store {
    pub path: PathBuf,
    index: OnceLock<RwLock<Index>>,
    visible: Mutex<Option<projection::Window>>,
    writer: Mutex<()>,
    pub jobs: Mutex<HashMap<String, std::sync::Weak<Work>>>,
    pub reports: playback::ReportQueues,
    pub artwork: Mutex<Option<(u64, openplayer_metadata::ArtworkCache)>>,
    pub remote_paths: Mutex<HashMap<String, (String, String)>>,
    pub sessions: Mutex<HashMap<String, Arc<dyn openplayer_sources::Provider>>>,
}
type Stores = HashMap<PathBuf, Weak<Store>>;
static OPEN: OnceLock<Mutex<Stores>> = OnceLock::new();

impl Store {
    pub fn get(root: &Path, id: &str) -> Arc<Self> {
        let path = database(root, id).with_extension("catalog.redb");
        let mut open = OPEN
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        open.retain(|_, weak| weak.strong_count() > 0);
        if let Some(store) = open.get(&path).and_then(Weak::upgrade) {
            return store;
        }
        let store = Arc::new(Self {
            path: path.clone(),
            index: OnceLock::new(),
            visible: Mutex::new(None),
            writer: Mutex::new(()),
            jobs: Default::default(),
            reports: Default::default(),
            artwork: Default::default(),
            remote_paths: Default::default(),
            sessions: Mutex::new(HashMap::new()),
        });
        open.insert(path, Arc::downgrade(&store));
        store
    }
    fn index(&self) -> Result<&RwLock<Index>> {
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let _guard = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
        if let Some(index) = self.index.get() {
            return Ok(index);
        }
        let loaded = Index::load(&self.path)?;
        self.visible
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        Ok(self.index.get_or_init(|| RwLock::new(loaded)))
    }
    pub fn read(&self) -> Result<RwLockReadGuard<'_, Index>> {
        self.index()?
            .read()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))
    }
    pub fn change(&self, update: impl FnOnce(&Index, &mut Changes) -> Result<()>) -> Result<()> {
        self.change_checked(|| Ok(()), update)
    }
    pub fn change_checked(
        &self,
        check: impl Fn() -> Result<()>,
        update: impl FnOnce(&Index, &mut Changes) -> Result<()>,
    ) -> Result<()> {
        let index = self.index()?;
        let _guard = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
        let old = self.read()?;
        let mut patch = Changes {
            shows: None,
            config: old.config.clone(),
            edits: HashMap::new(),
        };
        update(&old, &mut patch)?;
        let settings = patch.config != old.config;
        if !settings && patch.edits.is_empty() && patch.shows.is_none() {
            return Ok(());
        }
        let removed: Vec<_> = old
            .shows
            .keys()
            .filter(|id| !patch.config.sources.contains_key(*id))
            .cloned()
            .collect();
        fs::create_dir_all(self.path.parent().context("Missing catalog directory")?)?;
        let db = Database::create(&self.path)?;
        let txn = db.begin_write()?;
        if let Some((id, shows)) = &patch.shows {
            txn.open_table(SETTINGS)?.insert(
                format!("shows.{id}").as_str(),
                serde_json::to_vec(shows)?.as_slice(),
            )?;
        }
        for id in &removed {
            txn.open_table(SETTINGS)?
                .remove(format!("shows.{id}").as_str())?;
        }
        if settings {
            txn.open_table(SETTINGS)?
                .insert("catalog", serde_json::to_vec(&patch.config)?.as_slice())?;
        }
        {
            let mut table = txn.open_table(RECORDS)?;
            for (n, (id, record)) in patch.edits.iter().enumerate() {
                if n.is_multiple_of(2048) {
                    check()?;
                }
                if let Some(record) = record {
                    record.validate()?;
                    ensure!(
                        patch.config.sources.contains_key(&record.source),
                        "Unknown source"
                    );
                    table.insert(id.as_str(), serde_json::to_vec(record)?.as_slice())?;
                } else {
                    table.remove(id.as_str())?;
                }
            }
        }
        projection::write(&txn, &old, &patch, projection::Build::Changed)?;
        drop(old);
        // Uninstall, permission changes or a cancelled scan can arrive while
        // preparing a large projection. Never publish part of a cancelled scan.
        check()?;
        txn.commit()?;
        let mut current = index
            .write()
            .map_err(|_| anyhow::anyhow!("Catalog unavailable"))?;
        if let Some((id, shows)) = patch.shows {
            current.shows.insert(id, shows);
        }
        for id in removed {
            current.shows.remove(&id);
        }
        current.config = patch.config;
        let Index {
            newest,
            records,
            pages,
            ..
        } = &mut *current;
        pages.clear();
        newest.apply(records, patch.edits);
        current.revision += 1;
        Ok(())
    }
}
