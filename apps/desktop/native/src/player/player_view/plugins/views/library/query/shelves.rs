//! A home shelf describes rows to resolve, never pre-rendered details. The same
//! projection drives fresh and reopened catalogs, including spoiler protection.
use super::*;

#[derive(Serialize, Deserialize)]
pub(in super::super) struct Reference(pub String, u32);

impl Reference {
    pub fn render(&self, index: &Index, reveal: bool, unit: &str) -> Result<Item> {
        let row = index.entry(&self.0)?;
        Ok(if self.1 == 0 {
            index.display(row, reveal, false)
        } else {
            ensure!(row.series_key().is_some(), "Invalid group reference");
            index.series_card(row, self.1, unit)
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Collection {
    id: String,
    title: String,
    count: usize,
    first: Option<String>,
}

pub(super) fn collections(groups: BTreeMap<String, (String, Vec<String>)>) -> Vec<Collection> {
    let mut sorted = groups
        .into_iter()
        .map(|(id, (name, ids))| Collection {
            id,
            title: clean(&name, 256),
            count: ids.len(),
            first: ids.into_iter().next(),
        })
        .collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.title.cmp(&b.title));
    sorted
}

impl Collection {
    pub(super) fn render(&self, index: &Index, reveal: bool, lang: &'static str) -> Result<Item> {
        let mut item = self
            .first
            .as_ref()
            .map(|id| index.entry(id).map(|r| index.display(r, reveal, false)))
            .transpose()?
            .unwrap_or_default();
        item.title = self.title.clone();
        item.subtitle = format!(
            "{} {}",
            self.count,
            crate::player::locale::label(lang, "library.items")
        );
        item.id = self.id.clone();
        item.folder = true;
        Ok(item)
    }
}

#[derive(Serialize, Deserialize)]
pub(in super::super) struct Home {
    pub total: u32,
    available: Option<String>,
    collections: Vec<Collection>,
    episodes: Vec<String>,
    // Separate ordered tables serve progress and favorites. Moving a playhead
    // mustn't require rebuilding or rewriting all the grouped browse pages.
    #[serde(skip)]
    pub playing: Vec<String>,
    #[serde(skip)]
    pub favorites: Vec<String>,
    #[serde(skip)]
    pub recent: Vec<Reference>,
}

impl Home {
    pub fn from_rows(
        rows: &[&Record],
        groups: BTreeMap<String, (String, Vec<String>)>,
        limit: usize,
    ) -> Self {
        let mut collections = collections(groups);
        collections.truncate(10);
        let mut unique = rows.to_vec();
        let series = group_series(&mut unique);
        let recent = unique
            .iter()
            .take(limit)
            .map(|row| {
                let (count, cover) = row
                    .series_key()
                    .and_then(|id| series.get(&id))
                    .copied()
                    .unwrap_or((0, *row));
                Reference(cover.id.clone(), count)
            })
            .collect();
        let episodes = unique
            .iter()
            .filter(|r| r.meta.episode.is_some() || r.meta.absolute_episode.is_some())
            .take(10)
            .map(|r| r.id.clone())
            .collect();
        Self {
            total: rows.len() as u32,
            available: rows.iter().find(|r| !r.missing).map(|r| r.id.clone()),
            collections,
            episodes,
            recent,
            playing: Vec::new(),
            favorites: Vec::new(),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.feature()
            .into_iter()
            .chain(self.collections.iter().filter_map(|g| g.first.as_ref()))
            .chain(self.playing.iter())
            .chain(self.recent.iter().map(|r| &r.0))
            .chain(self.episodes.iter())
            .chain(self.favorites.iter())
    }

    fn feature(&self) -> Option<&String> {
        self.playing.first().or(self.available.as_ref())
    }

    pub fn render(
        &self,
        index: &Index,
        mut page: CatalogPage,
        reveal: bool,
        lang: &'static str,
    ) -> Result<CatalogPage> {
        let display =
            |id: &String, detail| index.entry(id).map(|r| index.display(r, reveal, detail));
        let cards = |ids: &[String]| {
            ids.iter()
                .map(|id| display(id, false))
                .collect::<Result<Vec<_>>>()
        };
        let unit = crate::player::locale::label(lang, "library.episodes");
        page.feature = self.feature().map(|id| display(id, true)).transpose()?;
        for (shelf, selection) in [
            (
                catalog_shelf::COLLECTIONS,
                self.collections
                    .iter()
                    .map(|c| c.render(index, reveal, lang))
                    .collect::<Result<_>>()?,
            ),
            (catalog_shelf::CONTINUE, cards(&self.playing)?),
            (
                catalog_shelf::RECENT,
                self.recent
                    .iter()
                    .map(|r| r.render(index, reveal, unit))
                    .collect::<Result<_>>()?,
            ),
            (catalog_shelf::NEW_EPISODES, cards(&self.episodes)?),
            (catalog_shelf::FAVORITES, cards(&self.favorites)?),
        ] {
            if !selection.is_empty() {
                page.shelves.push((shelf.into(), selection));
            }
        }
        page.total = self.total;
        Ok(page)
    }
}
