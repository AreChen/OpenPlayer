use openplayer_metadata::{
    Error, Kind, Metadata, parse_filename, parse_nfo, read_sidecars, read_sidecars_in,
};
use std::{fs, path::PathBuf};

#[test]
fn release_names_preserve_numeric_titles_and_ambiguous_files() {
    for (file, title, year) in [
        ("Movies/1917.2019.1080p.BluRay.mkv", "1917", 2019),
        ("Movies/300_2006_WEB-DL.mkv", "300", 2006),
        ("电影/剧场版 星海 (2024) [2160p].mp4", "剧场版 星海", 2024),
        ("电影/第七封印.1957.mp4", "第七封印", 1957),
    ] {
        let m = parse_filename(file);
        assert_eq!(
            (m.kind, m.title.as_str(), m.year),
            (Kind::Movie, title, Some(year)),
            "{file}"
        );
    }
    let m = parse_filename("Personal/Outside the cabin.mov");
    assert_eq!(m.kind, Kind::Unknown);
    assert_eq!(m.title, "Outside the cabin");
}

#[test]
fn episode_and_course_naming() {
    for (file, series, season, episode, title) in [
        (
            r"F:\Shows\North.S02E05.The.Long.Road.720p.mkv",
            "North",
            2,
            5,
            "The Long Road",
        ),
        (
            "North/Season 02/05 - Arrivals.mkv",
            "North",
            2,
            5,
            "Arrivals",
        ),
        ("North/S01/Ep04.mp4", "North", 1, 4, "Ep04"),
        ("North/2x08 - Echo.ts", "North", 2, 8, "Echo"),
        ("剧集/回声 第二季 第十二集 重逢.mp4", "回声", 2, 12, "重逢"),
        ("回声/第三季/第十一话.mkv", "回声", 3, 11, "第十一话"),
        ("回声/特别篇/01 - 春天.mp4", "回声", 0, 1, "春天"),
        ("North/SP02 - Fable.mkv", "North", 0, 2, "Fable"),
        ("North/S00E03.mkv", "North", 0, 3, "S00E03"),
    ] {
        let m = parse_filename(file);
        assert_eq!(m.kind, Kind::Episode, "{file}");
        assert_eq!(
            (m.series.as_str(), m.season, m.episode, m.title.as_str()),
            (series, Some(season), Some(episode), title),
            "{file}"
        );
    }
    for file in ["Rust/第十二课 泛型.mp4", "Rust/Lecture 12 - 泛型.mp4"] {
        let m = parse_filename(file);
        assert_eq!(
            (m.kind, m.series.as_str(), m.title.as_str(), m.episode),
            (Kind::Course, "Rust", "泛型", Some(12))
        );
    }
    for file in [
        "[Group] North - 124 [1080p].mkv",
        "[Group][North][124][1080P].mp4",
        "North/124.mkv",
    ] {
        let m = parse_filename(file);
        assert_eq!(
            (m.series.as_str(), m.absolute_episode, m.season, m.episode),
            ("North", Some(124), None, None),
            "{file}"
        );
    }
}

#[test]
fn sparse_fields_keep_local_metadata() {
    let mut m = parse_nfo(
        r#"<movie>
      <title>Local &amp; Film</title><plot><![CDATA[local text]]></plot>
      <uniqueid type="tmdb">7</uniqueid><set><name>Cycle</name></set>
      <actor><name>Ada</name></actor><actor><name>王</name></actor>
      <genre>Comedy</genre><runtime>121 min</runtime>
      <ratings><rating default="true"><value>8.6</value></rating></ratings>
      <thumb>file:///outside.jpg</thumb></movie>"#,
    )
    .unwrap();
    m.fill_missing(&parse_filename("Other.2024.mkv"));
    assert_eq!(m.title, "Local & Film");
    assert_eq!(m.overview, "local text");
    assert_eq!(m.year, Some(2024));
    assert_eq!(m.rating, Some(8.6));
    assert_eq!(m.runtime_minutes, Some(121));
    assert_eq!(m.collection, "Cycle");
    assert_eq!(m.tmdb_id, Some(7));
    assert_eq!(m.cast, ["Ada", "王"]);
    assert_eq!(m.genres, ["Comedy"]);
    assert!(m.poster.is_empty());
    for malformed in [
        "<movie>",
        "<!DOCTYPE movie [<!ENTITY x 'bad'>]><movie>&x;</movie>",
        "<html/>",
    ] {
        assert_eq!(parse_nfo(malformed), Err(Error::InvalidNfo));
    }
}

struct Sample(PathBuf);

impl Drop for Sample {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn adjacent_files_respect_authorized_root() {
    let dir = std::env::temp_dir().join(format!("openplayer-metadata-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let sample = Sample(dir);
    let show = sample.0.join("Show");
    let season = show.join("Season 01");
    fs::create_dir_all(&season).unwrap();
    let video = season.join("EP02.mkv");
    fs::write(video.with_extension("nfo"), "<episodedetails><title>Start</title><episode>2</episode><tmdbid>999</tmdbid></episodedetails>").unwrap();
    fs::write(
        show.join("tvshow.nfo"),
        "<tvshow><title>Show</title><tmdbid>17</tmdbid></tvshow>",
    )
    .unwrap();
    fs::write(show.join("fanart.jpg"), []).unwrap();
    fs::write(show.join("cover.jpg"), []).unwrap();
    fs::write(season.join("EP02.jpg"), []).unwrap();
    fs::write(season.join("poster.jpg"), []).unwrap();
    fs::write(season.join("EP02-poster.png"), []).unwrap();
    let local = read_sidecars(&video);
    assert_eq!(local.title, "Start");
    assert_eq!(local.tmdb_id, None);
    assert!(local.backdrop.is_empty());
    let m = read_sidecars_in(&video, &show);
    assert_eq!(m.series, "Show");
    assert_eq!(m.season, Some(1));
    assert_eq!(m.tmdb_id, Some(17));
    assert!(m.poster.ends_with("EP02-poster.png"));
    assert!(m.series_poster.ends_with("cover.jpg"));
    assert!(m.series_backdrop.ends_with("fanart.jpg"));
    assert!(!local.series_poster.ends_with("cover.jpg"));
    assert!(m.backdrop.ends_with("fanart.jpg"));
    assert_eq!(
        read_sidecars_in(&video, &sample.0.join("outside")),
        Metadata::default()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&show, season.join("escape")).unwrap();
        assert_eq!(
            read_sidecars_in(&season.join("escape/movie.mkv"), &season),
            Metadata::default()
        );
    }
}
