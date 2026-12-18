use crate::{Error, Kind, Metadata, filename::season_directory};
use roxmltree::{Document, Node, ParsingOptions};
use std::{fs, io::Read, path::Path};

const MAX_NFO: usize = 2 * 1024 * 1024;

fn text<'a>(node: Node<'a, '_>, tag: &str) -> &'a str {
    node.children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .unwrap_or_default()
        .trim()
}

/// Parse Kodi-style NFO without resolving external references. In particular a
/// TMDB unique ID on an episode refers to the episode, not to the whole show.
pub fn parse_nfo(xml: &str) -> Result<Metadata, Error> {
    if xml.len() > MAX_NFO {
        return Err(Error::InvalidNfo);
    }
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 50_000,
            ..Default::default()
        },
    )
    .map_err(|_| Error::InvalidNfo)?;
    let root = doc.root_element();
    let kind = match root.tag_name().name() {
        "movie" => Kind::Movie,
        "tvshow" | "season" => Kind::Series,
        "episodedetails" => Kind::Episode,
        _ => return Err(Error::InvalidNfo),
    };
    let field = |key| text(root, key);
    let year = ["year", "premiered", "aired"]
        .into_iter()
        .find_map(|key| field(key).get(..4)?.parse().ok());
    let tmdb_id = if root.has_tag_name("movie") || root.has_tag_name("tvshow") {
        field("tmdbid").parse().ok().or_else(|| {
            root.children()
                .find(|n| n.has_tag_name("uniqueid") && n.attribute("type") == Some("tmdb"))?
                .text()?
                .trim()
                .parse()
                .ok()
        })
    } else {
        field("showtmdbid").parse().ok()
    };
    let collection = root
        .children()
        .find(|n| n.has_tag_name("set"))
        .map(|n| {
            let name = text(n, "name");
            if name.is_empty() {
                n.text().unwrap_or_default().trim()
            } else {
                name
            }
        })
        .unwrap_or_default();
    let rating = field("rating").parse().ok().or_else(|| {
        let ratings = root.children().find(|n| n.has_tag_name("ratings"))?;
        let preferred = ratings
            .children()
            .filter(|n| n.has_tag_name("rating"))
            .max_by_key(|n| n.attribute("default") == Some("true"))?;
        text(preferred, "value").parse().ok()
    });
    Ok(Metadata {
        kind,
        title: field("title").into(),
        original_title: field("originaltitle").into(),
        series: field("showtitle").into(),
        year,
        season: field("season").parse().ok(),
        episode: field("episode").parse().ok(),
        overview: if field("plot").is_empty() {
            field("outline")
        } else {
            field("plot")
        }
        .into(),
        tmdb_id: tmdb_id.filter(|id| *id > 0),
        collection: collection.into(),
        rating: rating.filter(|rating| (0.0..=10.0).contains(rating)),
        runtime_minutes: field("runtime")
            .split_whitespace()
            .next()
            .and_then(|s| s.parse().ok()),
        cast: root
            .children()
            .filter(|n| n.has_tag_name("actor"))
            .map(|n| text(n, "name"))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        genres: root
            .children()
            .filter(|n| n.has_tag_name("genre"))
            .filter_map(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        ..Default::default()
    })
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn read_nfo(path: &Path) -> Option<Metadata> {
    if !regular_file(path) {
        return None;
    }
    let mut xml = String::new();
    fs::File::open(path)
        .ok()?
        .take((MAX_NFO + 1) as u64)
        .read_to_string(&mut xml)
        .ok()?;
    parse_nfo(&xml).ok()
}

fn image(dir: &Path, names: &[&str]) -> String {
    for name in names {
        for ext in ["jpg", "png", "webp", "jpeg"] {
            let path = dir.join(format!("{name}.{ext}"));
            if regular_file(&path) {
                return path.to_string_lossy().into_owned();
            }
        }
    }
    String::new()
}

/// Read only adjacent files. Missing, malformed or oversized sidecars leave
/// fields empty. Never open paths or download URLs embedded in NFO files.
pub fn read_sidecars(video: &Path) -> Metadata {
    read_sidecars_in(video, video.parent().unwrap_or(video))
}

/// As above, also looking for show art and tvshow.nfo in the parent of a
/// recognized season directory. The caller supplies the authorized media root.
pub fn read_sidecars_in(video: &Path, root: &Path) -> Metadata {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem()) else {
        return Metadata::default();
    };
    let canonical = |path: &Path| {
        if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        }
        .canonicalize()
    };
    let (Ok(base), Ok(parent)) = (canonical(root), canonical(dir)) else {
        return Metadata::default();
    };
    if !dir.starts_with(root)
        || !parent.starts_with(&base)
        || dir
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return Metadata::default();
    }
    let stem = stem.to_string_lossy();
    let mut data = read_nfo(&video.with_extension("nfo")).unwrap_or_default();
    let season = dir
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(season_directory);
    let show_dir = dir
        .parent()
        .filter(|p| {
            season.is_some()
                && p.starts_with(root)
                && canonical(p).is_ok_and(|path| path.starts_with(&base))
        })
        .unwrap_or(dir);
    if data.kind != Kind::Movie {
        if let Some(show) =
            read_nfo(&show_dir.join("tvshow.nfo")).filter(|m| m.kind == Kind::Series)
        {
            data.fill_missing(&Metadata {
                kind: Kind::Episode,
                series: show.title,
                tmdb_id: show.tmdb_id,
                cast: show.cast,
                genres: show.genres,
                season,
                ..Default::default()
            });
        } else if data.kind == Kind::Unknown
            && season.is_none()
            && let Some(movie) = read_nfo(&dir.join("movie.nfo"))
        {
            data = movie;
        }
    }
    // An adjacent file named after an episode may be a still. Only
    // explicitly named artwork may stand in for a show or season poster.
    let episode = data.kind == Kind::Episode
        || season.is_some()
        || (data.kind != Kind::Movie
            && crate::parse_filename(&video.to_string_lossy()).kind == Kind::Episode);
    let names = ["poster", "folder", "cover", "default"];
    if episode {
        data.series_poster = image(show_dir, &names);
        data.series_backdrop = image(show_dir, &["fanart", "backdrop"]);
        if data.series_poster.is_empty()
            && let Some(n) = season
        {
            data.series_poster = image(show_dir, &[&format!("season{n:02}-poster")]);
        }
    }
    data.poster = image(dir, &[&format!("{stem}-poster"), &format!("{stem}-cover")]);
    if data.poster.is_empty() && !episode {
        data.poster = image(dir, &[&stem]);
    }
    if data.poster.is_empty() {
        data.poster = image(dir, &names);
    }
    data.backdrop = image(
        dir,
        &[
            &format!("{stem}-fanart"),
            &format!("{stem}-thumb"),
            "fanart",
            "backdrop",
        ],
    );
    if show_dir != dir {
        if data.poster.is_empty() {
            data.poster = image(show_dir, &names);
        }
        if data.backdrop.is_empty() {
            data.backdrop = image(show_dir, &["fanart", "backdrop"]);
        }
    }
    data
}
