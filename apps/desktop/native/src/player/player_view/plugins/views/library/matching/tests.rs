use super::*;
use openplayer_metadata::parse_filename;

#[test]
fn only_display_data_crosses_the_plugin_boundary() {
    let page = candidate_page(vec![Candidate {
        confidence: 85,
        metadata: Metadata {
            tmdb_id: Some(123),
            kind: Kind::Series,
            title: "North".into(),
            original_title: "https://invalid.example/foo".into(),
            overview: "api_key=redacted".into(),
            poster: "https://invalid.example/art.jpg".into(),
            ..Default::default()
        },
    }]);
    assert_eq!(page.total, 1);
    let item = &page.items[0];
    assert_eq!(item.id, "t123");
    assert_eq!(item.tmdb, Some(123));
    assert_eq!(item.title, "North");
    assert_eq!(item.category, "series");
    assert!(item.original.is_empty() && item.image.is_empty() && item.description.is_empty());
}

#[test]
fn auto_match_never_replaces_completed_or_protected_data() {
    let mut row = Record {
        meta: parse_filename("North.S00E03.mkv"),
        ..Default::default()
    };
    let source = Source {
        protocol: "local".into(),
        ..Default::default()
    };
    assert!(eligible(&row, &source));
    let mut fresh = row.clone();
    fresh.manual_title = Some("My title".into());
    assert!(!eligible(&fresh, &source));
    assert!(!unchanged(&fresh, &row));
    let mut playing = row.clone();
    playing.position = 123;
    assert!(unchanged(&playing, &row));
    row.meta.tmdb_id = Some(3);
    assert!(!eligible(&row, &source));
    row.meta = parse_filename("North - 123.mkv");
    assert!(!eligible(&row, &source));
    row.meta = parse_filename("North.S00E03.mkv");
    row.manual_series = true;
    assert!(!eligible(&row, &source));
}

#[test]
fn id_correction_keeps_nfo_and_manually_numbered_specials() {
    let row = Record {
        meta: parse_filename("North.S00E03.mkv"),
        manual_series: true,
        ..Default::default()
    };
    let mut nfo = openplayer_metadata::parse_nfo(
        "<episodedetails><title>Local</title><plot>My notes</plot><showtmdbid>7</showtmdbid></episodedetails>"
    ).unwrap();
    nfo.poster = "poster.png".into();
    let details = Metadata {
        tmdb_id: Some(5),
        title: "New".into(),
        overview: "Remote".into(),
        series: "Localized".into(),
        cast: vec!["Actor".into()],
        poster: "remote.jpg".into(),
        ..Default::default()
    };
    let result = merge(&row, nfo, details);
    assert_eq!(result.tmdb_id, Some(5));
    assert_eq!(result.title, "Local");
    assert_eq!(result.overview, "My notes");
    assert_eq!(result.poster, "poster.png");
    assert_eq!(result.cast, ["Actor"]);
    assert_eq!(result.series, "North");
    assert_eq!((result.season, result.episode), (Some(0), Some(3)));
}

#[test]
fn follow_ui_language_or_accept_specific_locale() {
    assert_eq!(language("auto", "zh-CN").unwrap(), "zh-CN");
    assert_eq!(language("auto", "zh-Hant").unwrap(), "zh-TW");
    assert_eq!(language("auto", "pt-BR").unwrap(), "pt-BR");
    assert_eq!(language("", "en-US").unwrap(), "en-US");
    assert_eq!(language("ja-JP", "zh-CN").unwrap(), "ja-JP");
    assert!(language("en-US&token=x", "en-US").is_err());
}
