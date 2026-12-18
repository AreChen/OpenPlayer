use super::*;
use crate::parse_filename;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

fn mock(
    credential: &str,
    language: &str,
    replies: Vec<(u16, &'static str)>,
) -> (TmdbClient, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut client = TmdbClient::new(credential, language).unwrap();
    client.base = format!("http://{}", listener.local_addr().unwrap());
    client.http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for (code, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let request = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            requests.push(request);
            write!(
                stream,
                "HTTP/1.1 {code} Mock\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });
    (client, handle)
}

#[test]
fn authentication_is_scoped_and_errors_redacted() {
    let key = "0".repeat(32);
    let (client, requests) = mock(
        &key,
        "en",
        vec![(401, "echo"), (429, ""), (404, ""), (200, "bad")],
    );
    for expected in [
        Error::Unauthorized,
        Error::RateLimited,
        Error::NotFound,
        Error::InvalidResponse,
    ] {
        let err = client.test_connection().unwrap_err();
        assert_eq!(err, expected);
        assert!(!format!("{err} {err:?}").contains(&key));
    }
    let requests = requests.join().unwrap();
    assert!(requests[0].contains(&format!("api_key={key}")));
    let (client, requests) = mock("Bearer fake", "en", vec![(200, r#"{"success":true}"#)]);
    client.test_connection().unwrap();
    let request = &requests.join().unwrap()[0];
    assert!(request.starts_with("GET /authentication HTTP"));
    assert!(request.contains("authorization: Bearer fake"));
}

#[test]
fn localized_movie_search_and_id_correction() {
    let (client, requests) = mock(
        "fake",
        "zh_CN",
        vec![
            (
                200,
                r#"{"results":[{"id":1,"title":"North","release_date":"1957-12-01"},{"id":2,"title":"北","original_title":"North","release_date":"2022-05-08"}]}"#,
            ),
            (
                200,
                r#"{"id":3,"title":"北","overview":"","vote_average":7.9,"poster_path":"/poster.jpg","backdrop_path":"/sky.jpg","runtime":98,"genres":[{"name":"Drama"}],"credits":{"cast":[{"name":"A"}]},"belongs_to_collection":{"id":4,"name":"Seasons"}}"#,
            ),
            (
                200,
                r#"{"id":3,"title":"North","overview":"English summary"}"#,
            ),
        ],
    );
    let candidates = client.search(&parse_filename("North.2022.mkv")).unwrap();
    assert_eq!(candidates[0].metadata.tmdb_id, Some(2));
    assert!(candidates[0].reliable());
    assert!(!candidates[1].reliable());
    let corrected = client.details(Kind::Movie, 3, None, None).unwrap();
    assert_eq!(corrected.title, "北");
    assert_eq!(corrected.overview, "English summary");
    assert_eq!(corrected.collection_id, Some(4));
    assert_eq!(corrected.collection, "Seasons");
    assert_eq!(corrected.runtime_minutes, Some(98));
    assert_eq!(corrected.rating, Some(7.9));
    assert_eq!(corrected.genres, ["Drama"]);
    assert_eq!(corrected.cast, ["A"]);
    assert_eq!(
        corrected.poster,
        "https://image.tmdb.org/t/p/w500/poster.jpg"
    );
    assert_eq!(
        corrected.backdrop,
        "https://image.tmdb.org/t/p/w1280/sky.jpg"
    );
    let requests = requests.join().unwrap();
    assert!(requests[0].contains("/search/movie?query=North&language=zh-CN"));
    assert!(requests[1].contains("/movie/3?language=zh-CN"));
    assert!(requests[2].contains("language=en-US"));
}

#[test]
fn ambiguous_matches_require_review() {
    let (client, requests) = mock(
        "fake",
        "en",
        vec![(
            200,
            r#"{"results":[{"media_type":"person","name":"North","id":8},{"media_type":"movie","title":"North","id":9},{"media_type":"tv","name":"North","id":10}]}"#,
        )],
    );
    assert!(
        client
            .search(&parse_filename("Rust/第1课.mp4"))
            .unwrap()
            .is_empty()
    );
    let candidates = client.search(&parse_filename("North.mp4")).unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().all(|c| !c.reliable()));
    assert!(requests.join().unwrap()[0].contains("/search/multi?"));
}

#[test]
fn show_ids_are_preserved_through_specials() {
    let show = r#"{"id":6,"name":"A B","poster_path":"/p.jpg","backdrop_path":"/show.jpg","seasons":[{"id":60,"season_number":0,"name":"Specials"}],"credits":{"cast":[{"name":"B"}]}}"#;
    let (client, requests) = mock(
        "fake",
        "en",
        vec![
            (200, r#"{"results":[{"id":6,"name":"A B"}]}"#),
            (200, show),
            (
                200,
                r#"{"id":60,"season_number":0,"episodes":[{"id":61,"episode_number":1,"season_number":0,"name":"Day"}]}"#,
            ),
            (
                200,
                r#"{"id":61,"season_number":0,"episode_number":1,"name":"Day","still_path":"/frame.jpg"}"#,
            ),
            (200, show),
        ],
    );
    let candidates = client.search(&parse_filename("A B.S00E01.mkv")).unwrap();
    assert_eq!(candidates[0].metadata.kind, Kind::Series);
    let series = client.details(Kind::Series, 6, None, None).unwrap();
    assert_eq!(series.seasons[0].season, Some(0));
    let season = client.season(6, 0).unwrap();
    assert_eq!(season.episodes[0].tmdb_id, Some(6));
    let m = client.details(Kind::Episode, 6, Some(0), Some(1)).unwrap();
    assert_eq!(m.series, "A B");
    assert_eq!(m.tmdb_id, Some(6));
    assert_eq!(m.title, "Day");
    assert!(m.backdrop.ends_with("/frame.jpg"));
    assert!(m.series_poster.ends_with("/p.jpg"));
    assert!(m.series_backdrop.ends_with("/show.jpg"));
    assert_eq!(m.cast, ["B"]);
    let requests = requests.join().unwrap();
    assert!(requests[0].contains("/search/tv?query=A+B"));
    assert!(requests[3].contains("/tv/6/season/0/episode/1?"));
}
