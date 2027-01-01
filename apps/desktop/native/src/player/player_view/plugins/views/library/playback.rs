use super::*;
use openplayer_media::Track;
use openplayer_sources::{Chapter, Provider};
use std::time::Instant;

mod next;
mod progress;
use next::Advance;
pub(super) use progress::ReportQueues;
use progress::Reporter;

pub(in crate::player::player_view) struct PreparedMedia {
    store: Arc<Store>,
    record: Record,
    source: Source,
    address: String,
    relay: Option<Arc<stream::Relay>>,
    provider: Option<Arc<dyn Provider>>,
    resume: u64,
    next: Option<(String, String)>,
    queue: Option<VecDeque<String>>,
    tracks: [String; 2],
    markers: Option<Markers>,
    network: bool,
    private: bool,
}

fn episode_order(row: &Record) -> (Option<u32>, Option<u32>, &str) {
    (
        row.meta.season,
        row.meta.episode.or(row.meta.absolute_episode),
        &row.name,
    )
}

fn following<'a>(records: impl Iterator<Item = &'a Record>, row: &Record) -> Option<&'a Record> {
    if row.meta.series.is_empty() {
        return None;
    }
    let current = episode_order(row);
    records
        .filter(|other| {
            let order = episode_order(other);
            other.source == row.source && other.meta.series == row.meta.series && !other.missing
            && order > current
            // Don't autoplay a second encode of the same numbered episode.
            && (current.1.is_none() || (order.0, order.1) != (current.0, current.1))
        })
        .min_by(|a, b| {
            episode_order(a)
                .cmp(&episode_order(b))
                .then(a.id.cmp(&b.id))
        })
}

pub(in crate::player::player_view) fn prepare_remote(
    root: &Path,
    plugin: &str,
    account: &str,
    opaque: &str,
    private: bool,
) -> Result<PreparedMedia> {
    ensure!(opaque.starts_with('r'), "Expected a remote file");
    prepare(
        &Store::get(root, plugin),
        opaque,
        false,
        true,
        account,
        private,
    )
}

pub(super) fn prepare(
    store: &Arc<Store>,
    id: &str,
    restart: bool,
    network: bool,
    account: &str,
    private: bool,
) -> Result<PreparedMedia> {
    let (source, record) = if id.starts_with('r') {
        ensure!(network, "Network access disabled");
        store.resolve_remote(account, id, private)?
    } else {
        let data = store.visible(Some(id))?;
        let record = data.entry(id)?;
        (data.source(&record.source)?.clone(), record.clone())
    };
    prepare_record(store, source, record, restart, network, private, true)
}

pub(super) fn prepare_queue(
    store: &Arc<Store>,
    ids: Vec<String>,
    network: bool,
    private: bool,
) -> Result<PreparedMedia> {
    prepare_ordered(store, ids.into(), network, private)
}

// Keep only opaque indexed IDs for the remaining items. Check the current
// index again at each transition; signed addresses are resolved just in time.
fn queued_item(store: &Store, ids: &mut VecDeque<String>) -> Result<Option<(Source, Record)>> {
    while let Some(id) = ids.pop_front() {
        let (source, record) = {
            let index = store.read()?;
            let Some(row) = index.records.get(&id).filter(|row| !row.missing) else {
                continue;
            };
            let Some(source) = index.config.sources.get(&row.source) else {
                continue;
            };
            (source.clone(), row.clone())
        };
        if !source.local() || source.path(&record).is_ok() {
            return Ok(Some((source, record)));
        }
    }
    Ok(None)
}

fn prepare_ordered(
    store: &Arc<Store>,
    mut ids: VecDeque<String>,
    network: bool,
    private: bool,
) -> Result<PreparedMedia> {
    while let Some((source, record)) = queued_item(store, &mut ids)? {
        let mut media = match prepare_record(store, source, record, false, network, private, false)
        {
            Err(error)
                if error.downcast_ref::<openplayer_sources::Error>()
                    == Some(&openplayer_sources::Error::Missing) =>
            {
                continue;
            }
            result => result?,
        };
        if let Some((source, next)) = queued_item(store, &mut ids)? {
            let reveal = store
                .read()?
                .config
                .options
                .get("spoilers")
                .is_some_and(|v| v == "show");
            let title = next.display(&source, reveal, false).title;
            ids.push_front(next.id.clone());
            media.next = Some((next.id, title));
        }
        media.queue = Some(ids);
        return Ok(media);
    }
    anyhow::bail!("No available media in this queue")
}

fn prepare_record(
    store: &Arc<Store>,
    source: Source,
    record: Record,
    restart: bool,
    network: bool,
    private: bool,
    follow_series: bool,
) -> Result<PreparedMedia> {
    ensure!(!record.missing, "Unavailable media");
    let (autoplay, reveal, tracks, mut markers) = {
        let data = store.visible(None)?;
        let group = record.group();
        let option = |key: &str| {
            data.config
                .options
                .get(key)
                .map(String::as_str)
                .unwrap_or_default()
        };
        let autoplay = follow_series && !group.is_empty() && option("autoplay") != "off";
        let saved = |key: &str| option(&format!("{group}.{key}")).to_owned();
        let markers = (option("skip") != "off").then(|| Markers {
            intro: (0, saved("intro").parse().unwrap_or(0)),
            credits: saved("end").parse().unwrap_or(0),
        });
        (
            autoplay,
            option("spoilers") == "show",
            [saved("audio"), saved("sub")],
            markers,
        )
    };
    let next = if autoplay {
        // A cover page alone cannot tell which episode follows this one.
        let data = store.read()?;
        following(data.records.values(), &record)
            .map(|r| (r.id.clone(), r.display(&source, reveal, false).title))
    } else {
        None
    };
    let resume = if restart || record.done() {
        0
    } else {
        record.position
    };
    let (address, relay, provider) = if source.local() {
        (
            source.path(&record)?.to_string_lossy().into_owned(),
            None,
            None,
        )
    } else {
        ensure!(network, "Network access disabled");
        let provider = store.provider(&source)?;
        if source.protocol == "jellyfin"
            && let Some(m) = markers.as_mut()
            && (m.intro.1 == 0 || m.credits == 0)
            && let Ok(details) = provider.metadata(&record.locator)
        {
            m.fill(&details.chapters);
        }
        let stream = provider.resolve(&record.locator, false).or_else(|err| {
            if source.transcode {
                provider.resolve(&record.locator, true)
            } else {
                Err(err)
            }
        })?;
        let relay = stream::Relay::start(stream)?;
        (relay.url().into(), Some(Arc::new(relay)), Some(provider))
    };
    Ok(PreparedMedia {
        store: store.clone(),
        record,
        source,
        address,
        relay,
        provider,
        resume,
        next,
        queue: None,
        tracks,
        markers,
        network,
        private,
    })
}

#[derive(Default)]
struct Markers {
    intro: (u64, u64),
    credits: u64,
}

impl Markers {
    // Explicit group ranges take priority. Only recognized chapter names
    // are actionable; ordinary numbered chapters are left alone.
    fn fill(&mut self, chapters: &[Chapter]) {
        for (i, chapter) in chapters.iter().enumerate() {
            let start = chapter.start_ms;
            match chapter.name.trim().to_ascii_lowercase().as_str() {
                "intro" | "opening" | "opening credits" | "op" | "片头" | "片头曲"
                    if self.intro.1 == 0 =>
                {
                    if let Some(end) = chapters.get(i + 1).filter(|c| c.start_ms > start) {
                        self.intro = (start, end.start_ms);
                    }
                }
                "intro end" | "introend" | "片头结束" if self.intro.1 == 0 => {
                    self.intro = (0, start)
                }
                "credits" | "end credits" | "ending" | "outro" | "ed" | "片尾" | "片尾曲"
                    if self.credits == 0 =>
                {
                    self.credits = start
                }
                _ => {}
            }
        }
    }
    fn load_chapters(&mut self, mpv: &openplayer_backend_mpv::Mpv) {
        if self.intro.1 != 0 && self.credits != 0 {
            return;
        }
        let count = mpv
            .get_property::<i64>("chapters")
            .unwrap_or(0)
            .clamp(0, 512);
        let chapters = (0..count)
            .filter_map(|i| {
                let time = mpv
                    .get_property::<f64>(&format!("chapter-list/{i}/time"))
                    .ok()?;
                Some(Chapter {
                    start_ms: (time * 1000.) as u64,
                    name: mpv
                        .get_property::<String>(&format!("chapter-list/{i}/title"))
                        .unwrap_or_default(),
                })
            })
            .collect::<Vec<_>>();
        self.fill(&chapters);
    }
    fn skip_intro(&self, position: u64, duration: u64) -> Option<u64> {
        let (start, end) = self.intro;
        ((start..end).contains(&position)
            && end < duration
            && (self.credits == 0 || end < self.credits))
            .then_some(end)
    }
}

const KINDS: [&str; 2] = ["audio", "sub"];

// Prefer a language across episodes, remembering an alternate track when
// several have the same language. Don't infer "off" from a missing track.
fn preference(tracks: &[Track], kind: &str) -> Option<String> {
    let mut candidates = tracks.iter().filter(|t| t.kind == kind).peekable();
    candidates.peek()?;
    let Some(selected) = candidates.find(|t| t.selected) else {
        return (kind == "sub").then(|| "off".to_owned());
    };
    let Some(lang) = selected.language.as_deref().filter(|v| !v.is_empty()) else {
        return Some(format!("@{}", selected.id));
    };
    let index = tracks
        .iter()
        .take_while(|t| t.kind != kind || t.id != selected.id)
        .filter(|t| {
            t.kind == kind
                && t.language
                    .as_ref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(lang))
        })
        .count();
    Some(if index == 0 {
        lang.to_owned()
    } else {
        format!("{lang}#{index}")
    })
}

fn track_id(tracks: &[Track], kind: &str, saved: &str) -> Option<i32> {
    if let Some(id) = saved.strip_prefix('@') {
        let id = id.parse::<i32>().ok()?;
        return tracks
            .iter()
            .find(|t| t.kind == kind && t.id == id)
            .map(|t| t.id);
    }
    let (lang, index) = saved
        .rsplit_once('#')
        .map_or((saved, 0), |(s, n)| (s, n.parse().unwrap_or(0)));
    let mut matching = tracks.iter().filter(|t| {
        t.kind == kind
            && t.language
                .as_ref()
                .is_some_and(|v| v.eq_ignore_ascii_case(lang))
    });
    let first = matching.next()?;
    Some(if index == 0 {
        first.id
    } else {
        matching.nth(index - 1).unwrap_or(first).id
    })
}

#[derive(Clone, Default)]
struct Report {
    position: u64,
    duration: u64,
    paused: bool,
    private: bool,
    done: bool,
    tracks: [String; 2],
}

impl Report {
    fn save_local(&self, store: &Store, id: &str) -> Result<()> {
        if self.private || (self.duration == 0 && self.position == 0) {
            return Ok(());
        }
        store.update_with_options(id, |item, options| {
            item.position = self.position;
            if self.duration != 0 {
                item.duration = self.duration;
            }
            item.played = store::now();
            item.watched |= self.done;
            let group = item.group();
            if !group.is_empty() {
                for (key, value) in KINDS.iter().zip(&self.tracks) {
                    if !value.is_empty() {
                        options.insert(format!("{group}.{key}"), value.clone());
                    }
                }
            }
            Ok(())
        })
    }
}

pub(in crate::player::player_view::plugins) struct Playing {
    plugin: String,
    generation: u64,
    media: PreparedMedia,
    last: Instant,
    report: Report,
    reporter: Reporter,
    skipped: bool,
    applied: bool,
    subtitles_applied: bool,
    advance: Advance,
    selected: Option<Arc<[Track]>>,
}

impl Playing {
    pub(in crate::player::player_view::plugins) fn owns_stream(
        &self,
        generation: u64,
        source: &str,
    ) -> bool {
        generation == self.generation
            && self
                .media
                .relay
                .as_ref()
                .is_some_and(|relay| relay.url() == source)
    }

    pub(in crate::player::player_view::plugins) fn export_relay(
        &self,
        generation: u64,
        source: &str,
    ) -> Option<Arc<stream::Relay>> {
        self.media
            .relay
            .as_ref()
            .filter(|_| self.owns_stream(generation, source))
            .cloned()
    }

    pub(in crate::player::player_view::plugins) fn audio_relay(
        &self,
        generation: u64,
        source: &str,
    ) -> Option<stream::AudioRelay> {
        self.media
            .relay
            .as_ref()
            .filter(|_| self.owns_stream(generation, source))
            .map(|relay| relay.audio())
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        if self.applied {
            self.reporter.send(&self.report, true);
        }
    }
}

impl PlayerView {
    pub(in crate::player::player_view) fn play_catalog_media(
        &mut self,
        media: PreparedMedia,
        plugin: String,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.open_catalog_media(media, plugin, false, cx)
    }

    fn open_catalog_media(
        &mut self,
        media: PreparedMedia,
        plugin: String,
        continuing: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!self.catalog_wall_active(), "Video wall active");
        let reporter = Reporter::open(&media)?;
        self.controller.open_catalog_item(
            media.address.clone(),
            media.record.title().into(),
            media.relay.is_some(),
            media.resume as f64 / 1000.,
        )?;
        if continuing && let Some(previous) = &mut self.plugins.catalog_playback {
            previous.report.done = true;
        }
        self.plugins.catalog_playback = Some(Playing {
            plugin: plugin.clone(),
            generation: self.controller.media_generation(),
            report: Report {
                position: media.resume,
                private: media.private || self.controller.private_session(),
                ..Default::default()
            },
            media,
            last: Instant::now(),
            reporter,
            skipped: false,
            applied: false,
            subtitles_applied: false,
            advance: Advance::Waiting,
            selected: None,
        });
        if !continuing
            && let Some(session) = self.plugins.view.as_mut().filter(|s| s.plugin == plugin)
        {
            session.expanded = false;
            session.collapsed = true;
        }
        self.after_command(cx);
        Ok(())
    }

    fn catalog_wall_active(&self) -> bool {
        self.plugins
            .view
            .as_ref()
            .is_some_and(|s| !s.wall.feeds.is_empty())
    }

    pub(in crate::player::player_view) fn sync_catalog_playback(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.plugins.catalog_playback.as_ref() else {
            return;
        };
        let enabled = self
            .plugins
            .registry
            .as_ref()
            .is_some_and(|r| self.is_plugin_enabled(r, &current.plugin));
        if !enabled || current.generation != self.controller.media_generation() {
            self.plugins.catalog_playback = None;
            return;
        }
        let blocked = self.catalog_autoplay_blocked();
        let current = self.plugins.catalog_playback.as_mut().unwrap();
        current.report.private |= self.controller.private_session();
        if !self.ui.loaded {
            return;
        }
        let pos = (self.ui.position * 1000.) as u64;
        let duration = (self.ui.duration * 1000.) as u64;
        let paused = !self.ui.playing;
        let ended = self.controller.playback_ended();
        let mut changed =
            !current.applied || paused != current.report.paused || ended != current.report.done;
        let first = !current.applied;
        // An external subtitle may join the track list after the first frame.
        // Restore it only once, and never over a user's explicit selection.
        let manual = self.controller.subtitle_selected();
        let restore_subtitle =
            !current.subtitles_applied && !self.controller.subtitles_pending() && !manual;
        if (first || restore_subtitle)
            && let Some((mpv, _)) = self.controller.plugin_media()
        {
            if first && let Some(markers) = &mut current.media.markers {
                markers.load_chapters(&mpv);
            }
            for (kind, saved) in KINDS.into_iter().zip(&current.media.tracks) {
                if saved.is_empty()
                    || (kind == "sub" && !restore_subtitle)
                    || (kind == "audio" && !first)
                {
                    continue;
                }
                let property = if kind == "audio" { "aid" } else { "sid" };
                if kind == "sub" && saved == "off" {
                    let _ = mpv.set_property(property, "no");
                } else if let Some(id) = track_id(&self.ui.tracks, kind, saved) {
                    let _ = mpv.set_property(property, i64::from(id));
                }
            }
            current.applied = true;
        }
        current.subtitles_applied |= restore_subtitle || manual;
        if !current.skipped
            && !blocked
            && self.ui.advancing
            && let Some(target) = current
                .media
                .markers
                .as_ref()
                .and_then(|m| m.skip_intro(pos, duration))
        {
            current.skipped = true;
            let _ = self
                .controller
                .execute(openplayer_core::PlaybackCommand::SeekTo(
                    target as f64 / 1000.,
                ));
        }
        current.report.position = pos;
        current.report.duration = duration;
        current.report.paused = paused;
        current.report.done = ended;
        if current
            .selected
            .as_ref()
            .is_none_or(|t| !Arc::ptr_eq(t, &self.ui.tracks))
        {
            for (i, kind) in KINDS.into_iter().enumerate() {
                // Don't immediately overwrite a restored preference with the
                // selections from the pre-change snapshot.
                let restoring = if kind == "sub" {
                    !current.subtitles_applied || restore_subtitle
                } else {
                    first
                };
                if restoring && !current.media.tracks[i].is_empty() {
                    current.report.tracks[i] = current.media.tracks[i].clone();
                } else if let Some(selection) = preference(&self.ui.tracks, kind)
                    && selection != current.report.tracks[i]
                {
                    current.report.tracks[i] = selection;
                    changed = true;
                }
            }
            current.selected = Some(self.ui.tracks.clone());
        }
        if changed || current.last.elapsed() >= Duration::from_secs(10) {
            current.reporter.send(&current.report, false);
            current.last = Instant::now();
        }
        self.update_next_episode(blocked, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(source: &str, number: u32) -> Record {
        let locator = format!("episode-{number}.mkv");
        let mut r = Record {
            id: store::key('m', &[source, &locator]),
            source: source.into(),
            name: locator.clone(),
            locator,
            ..Default::default()
        };
        r.meta.series = "Show".into();
        r.meta.season = Some(1);
        r.meta.episode = Some(number);
        r
    }

    #[test]
    fn autoplay_keeps_source_and_skips_duplicate_or_missing_episodes() {
        let first = episode("one", 1);
        let mut duplicate = first.clone();
        duplicate.name.push('z');
        let mut unavailable = episode("one", 2);
        unavailable.missing = true;
        let candidates = [
            episode("two", 2),
            unavailable,
            duplicate,
            episode("one", 10),
            episode("one", 3),
        ];
        assert_eq!(
            following(candidates.iter(), &first).unwrap().meta.episode,
            Some(3)
        );
        assert!(following(candidates.iter(), &candidates[3]).is_none());
    }

    #[test]
    fn explicit_queue_wins_over_series_and_skips_disappearing_items() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let store = Store::get(&root.join("plugins"), "queue");
        let source = Source {
            id: "local".into(),
            protocol: "local".into(),
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let rows = (1..=5).map(|n| episode(&source.id, n)).collect::<Vec<_>>();
        for row in &rows {
            fs::write(root.join(&row.locator), [])?;
        }
        store.change(|_, changes| {
            changes
                .config
                .sources
                .insert(source.id.clone(), source.clone());
            for (i, row) in rows.iter().enumerate() {
                let mut row = row.clone();
                row.missing = i == 1;
                changes.put(row);
            }
            Ok(())
        })?;
        let ids = [1, 3, 1, 2, 0].map(|i| rows[i].id.clone()).to_vec();
        let first = prepare_queue(&store, ids, false, true)?;
        assert_eq!(first.record.id, rows[3].id);
        assert_eq!(first.next.unwrap().0, rows[2].id);
        assert!(first.private);
        fs::remove_file(root.join(&rows[2].locator))?;
        let last = prepare_ordered(&store, first.queue.unwrap(), false, true)?;
        assert_eq!(last.record.id, rows[0].id);
        assert!(last.next.is_none());
        assert!(last.queue.unwrap().is_empty());
        assert!(prepare_queue(&store, vec![rows[1].id.clone()], false, false).is_err());
        Ok(())
    }

    #[test]
    fn chapters_respect_cold_open_and_explicit_markers() {
        let chapters = [
            ("Prologue", 0),
            ("OP", 33000),
            ("Scene", 118000),
            ("片尾曲", 1240000),
        ]
        .map(|(name, start_ms)| Chapter {
            name: name.into(),
            start_ms,
        });
        let mut markers = Markers::default();
        markers.fill(&chapters);
        assert_eq!(markers.credits, 1240000);
        assert_eq!(markers.skip_intro(0, 1300000), None);
        assert_eq!(markers.skip_intro(33000, 1300000), Some(118000));
        assert_eq!(markers.skip_intro(118000, 1300000), None);
        markers.intro = (0, 45000);
        markers.fill(&chapters);
        assert_eq!(markers.skip_intro(0, 1300000), Some(45000));
        assert_eq!(markers.skip_intro(0, 40000), None);
    }

    #[test]
    fn languages_preserve_alternates_and_absent_subtitles_do_not_disable_them() {
        let mut tracks = [1, 2].map(|id| Track {
            id,
            kind: "audio".into(),
            title: None,
            language: Some("en".into()),
            codec: None,
            selected: id == 2,
        });
        let saved = preference(&tracks, "audio").unwrap();
        tracks[1].id = 7;
        assert_eq!(track_id(&tracks, "audio", &saved), Some(7));
        assert_eq!(track_id(&tracks[..1], "audio", &saved), Some(1));
        assert_eq!(preference(&tracks, "sub"), None);
        tracks[0].kind = "sub".into();
        assert_eq!(preference(&tracks, "sub").as_deref(), Some("off"));
    }

    #[test]
    fn cold_playback_and_progress_use_one_record_until_autoplay_needs_a_series() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let open = || Store::get(&root.join("plugins"), "projected-playback");
        let mut movie = episode("one", 0);
        movie.meta = Default::default();
        let first = episode("one", 1);
        let next = episode("one", 2);
        for item in [&movie, &first, &next] {
            fs::write(root.join(&item.locator), [])?;
        }
        open().change(|_, patch| {
            patch.config.sources.insert(
                "one".into(),
                Source {
                    id: "one".into(),
                    protocol: "local".into(),
                    root: root.to_string_lossy().into_owned(),
                    ..Default::default()
                },
            );
            for item in [&movie, &first, &next] {
                patch.put(item.clone());
            }
            Ok(())
        })?;
        let store = open();
        let load = |row: &Record| prepare(&store, &row.id, false, false, "", false);
        assert!(load(&movie)?.next.is_none());
        let mut report = Report {
            position: 8_000,
            duration: 60_000,
            tracks: ["en".into(), "off".into()],
            ..Default::default()
        };
        report.save_local(&store, &first.id)?;
        report.position = 12_000;
        report.save_local(&store, &first.id)?;
        let saved = store.visible(Some(&first.id))?;
        assert_eq!(saved.records.len(), 1);
        assert_eq!(saved.entry(&first.id)?.position, 12_000);
        assert_eq!(
            saved.config.options[&format!("{}.audio", first.group())],
            "en"
        );
        drop(saved);
        let playing = load(&first)?;
        assert_eq!(playing.resume, 12_000);
        assert_eq!(playing.next.unwrap().0, next.id);
        assert_eq!(store.read()?.records.len(), 3);
        Ok(())
    }

    #[test]
    fn private_reports_do_not_touch_the_index_or_save_track_preferences() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::get(&temp.path().join("plugins"), "playback");
        let row = episode("one", 1);
        store.change(|_, changes| {
            changes.config.sources.insert(
                "one".into(),
                Source {
                    id: "one".into(),
                    protocol: "local".into(),
                    ..Default::default()
                },
            );
            changes.put(row.clone());
            Ok(())
        })?;
        let mut report = Report {
            position: 8000,
            duration: 60000,
            tracks: ["en".into(), "off".into()],
            ..Default::default()
        };
        report.save_local(&store, &row.id)?;
        let revision = store.read()?.revision;
        report.private = true;
        report.position = 48000;
        report.tracks[0] = "ja".into();
        report.done = true;
        report.save_local(&store, &row.id)?;
        let data = store.read()?;
        assert_eq!(data.revision, revision);
        assert_eq!(data.entry(&row.id)?.position, 8000);
        assert!(!data.entry(&row.id)?.watched);
        assert_eq!(data.config.options[&format!("{}.audio", row.group())], "en");
        Ok(())
    }
}
