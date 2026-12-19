use openplayer_sources::{Connection, Error, Protocol, login};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc::{Receiver, channel},
    thread,
    time::Duration,
};

struct Mock {
    config: Connection,
    requests: Receiver<String>,
}

fn response(body: impl AsRef<[u8]>) -> Vec<u8> {
    let bytes = body.as_ref();
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        bytes.len()
    )
    .into_bytes();
    response.extend_from_slice(bytes);
    response
}

impl Mock {
    fn new(protocol: Protocol, replies: Vec<Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/op", listener.local_addr().unwrap());
        let (tx, requests) = channel();
        thread::spawn(move || {
            for reply in replies {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut request = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                        length = n.trim().parse().unwrap();
                    }
                    request.push_str(&line);
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                request.push_str(&String::from_utf8(body).unwrap());
                tx.send(request).unwrap();
                socket.write_all(&reply).unwrap();
            }
        });
        Mock {
            config: Connection {
                protocol,
                endpoint,
                username: "demo".into(),
                secret: "fixture".into(),
            },
            requests,
        }
    }

    fn next(&self, start: &str) -> String {
        let request = self.requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(request.starts_with(start));
        request
    }
}

fn body(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

const LOGIN: &str = r#"{"User":{"Id":"u1"},"AccessToken":"fixture-token"}"#;
const OPEN: &str = r#"{"code":200,"data":{"token":"fixture-token"}}"#;

#[test]
fn jellyfin_playback_and_sync_stay_in_the_authenticated_account() {
    let server = Mock::new(
        Protocol::Jellyfin,
        vec![
            response(LOGIN),
            response(
                r#"{"Items":[{"Id":"lib","Type":"CollectionFolder","Name":"Library"}],"TotalRecordCount":1}"#,
            ),
            response(
                r#"{"Items":[{"Id":"ep","Type":"Episode","Name":"Pilot","SeriesName":"Show","IndexNumber":1,"ParentIndexNumber":0,"UserData":{"IsFavorite":true,"PlaybackPositionTicks":1270000},"ImageTags":{"Primary":"cover"}}],"TotalRecordCount":8}"#,
            ),
            response(
                r#"{"Id":"ep","Type":"Episode","Name":"Pilot","Chapters":[{"StartPositionTicks":20000}],"MediaStreams":[{"Type":"Subtitle","Index":3}]}"#,
            ),
            response(b"\xff\xd8\xfffixture"),
            response(
                r#"{"MediaSources":[{"Id":"src","SupportsDirectPlay":true}],"PlaySessionId":"p1"}"#,
            ),
            response(""),
            response(""),
            response(""),
            response(""),
            response(""),
        ],
    );
    let client = login(&server.config).unwrap();
    assert_eq!(
        body(&server.next("POST /op/Users/AuthenticateByName"))["Pw"],
        "fixture"
    );
    let root = client.list("/", 0, 1).unwrap();
    assert!(root.items[0].is_folder);
    assert!(
        server
            .next("GET /op/UserViews?userId=u1")
            .contains("fixture-token")
    );
    let page = client.list("lib", 2, 1).unwrap();
    let request = server.next("GET /op/Items?userId=u1&startIndex=2&limit=1");
    assert!(request.contains("parentId=lib"));
    assert_eq!(page.total, 8);
    let item = &page.items[0];
    assert_eq!(
        (item.position_ms, item.season, item.episode),
        (127, Some(0), Some(1))
    );
    assert!(item.favorite && item.has_poster);
    let details = client.metadata("ep").unwrap();
    server.next("GET /op/Items/ep?userId=u1");
    assert_eq!(details.subtitles[0].index, 3);
    assert_eq!(details.chapters[0].start_ms, 2);
    assert!(client.poster("ep").unwrap().starts_with(b"\xff\xd8\xff"));
    server.next("GET /op/Items/ep/Images/Primary");
    let direct = client.resolve("ep", false).unwrap();
    assert_eq!(
        body(&server.next("POST /op/Items/ep/PlaybackInfo"))["EnableTranscoding"],
        false
    );
    assert!(
        direct
            .url
            .ends_with("/op/Videos/ep/stream?static=true&mediaSourceId=src")
    );
    assert!(!direct.url.contains("fixture") && direct.headers[0].1.contains("fixture-token"));
    client.start("ep", 0).unwrap();
    server.next("POST /op/Sessions/Playing ");
    client.progress("ep", 32, true).unwrap();
    let info = body(&server.next("POST /op/Sessions/Playing/Progress "));
    assert_eq!(info["PositionTicks"], 320000);
    assert_eq!(info["PlaySessionId"], "p1");
    assert_eq!(info["IsPaused"], true);
    client.stop("ep", 40).unwrap();
    server.next("POST /op/Sessions/Playing/Stopped ");
    client.favorite("ep", true).unwrap();
    server.next("POST /op/UserFavoriteItems/ep?userId=u1");
    client.favorite("ep", false).unwrap();
    server.next("DELETE /op/UserFavoriteItems/ep?userId=u1");
}

#[test]
fn jellyfin_untitled_entries_preserve_page_and_identity() {
    let server = Mock::new(
        Protocol::Jellyfin,
        vec![
            response(LOGIN),
            response(
                json!({"Items":[
            {"Id":"folder","Type":"Folder","Name":null},
            {"Id":"movie","Type":"Movie","Name":"   ","OriginalTitle":"Original"},
            {"Id":"ep","Type":"Episode","SeriesName":"Show","ParentIndexNumber":0,"IndexNumber":2},
            {"Id":"ok","Type":"Movie","Name":"Normal","OriginalTitle":"Other"}
        ],"TotalRecordCount":5})
                .to_string(),
            ),
            response(r#"{"Items":[{"Id":"../unsafe","Name":"Bad"}],"TotalRecordCount":5}"#),
            response(r#"{"Id":"ep","Type":"Episode","SortName":"Episode title"}"#),
        ],
    );
    let session = login(&server.config).unwrap();
    let page = session.list("lib", 0, 4).unwrap();
    assert_eq!(page.total, 5);
    assert!(page.items[0].is_folder);
    assert_eq!(
        page.items
            .iter()
            .map(|i| (i.id.as_str(), i.name.as_str()))
            .collect::<Vec<_>>(),
        [
            ("folder", "folder"),
            ("movie", "Original"),
            ("ep", "Show S00E02"),
            ("ok", "Normal")
        ]
    );
    assert!(matches!(
        session.list("lib", 4, 4),
        Err(Error::InvalidResponse)
    ));
    assert_eq!(session.metadata("ep").unwrap().name, "Episode title");
}

#[test]
fn transcode_strips_auth_query_and_rejects_foreign_origin() {
    let server = Mock::new(
        Protocol::Jellyfin,
        vec![
            response(LOGIN),
            response(
                r#"{"MediaSources":[{"TranscodingUrl":"/Videos/x/play?api_key=fixture-token&profile=1"}]}"#,
            ),
            response(r#"{"MediaSources":[{"TranscodingUrl":"http://elsewhere.invalid/play"}]}"#),
        ],
    );
    let session = login(&server.config).unwrap();
    let stream = session.resolve("x", true).unwrap();
    assert!(stream.url.ends_with("/op/Videos/x/play?profile=1"));
    assert!(matches!(
        session.resolve("x", true),
        Err(Error::InvalidResponse)
    ));
}

#[test]
fn openlist_files_page_and_resolve_only_on_demand() {
    let server = Mock::new(
        Protocol::OpenList,
        vec![
            response(OPEN),
            response(
                r#"{"code":200,"data":{"total":3,"content":[{"name":"1","is_dir":true},{"name":"2","is_dir":false}]}}"#,
            ),
            response(r#"{"code":200,"data":{"total":3,"content":[{"name":"3","is_dir":false}]}}"#),
            response(r#"{"code":200,"data":{"raw_url":"https://cdn.invalid/v?sig=ephemeral"}}"#),
            response(r#"{"code":200,"data":{"thumb":"https://cdn.invalid/forbidden"}}"#),
        ],
    );
    let client = login(&server.config).unwrap();
    server.next("POST /op/api/auth/login");
    let page = client.list("/shows", 1, 2).unwrap();
    assert_eq!(page.items[0].id, "/shows/2");
    assert_eq!(page.items[1].id, "/shows/3");
    for number in [1, 2] {
        let request = server.next("POST /op/api/fs/list");
        assert!(request.contains("fixture-token"));
        assert_eq!(body(&request)["page"], number);
    }
    let stream = client.resolve("/shows/3", false).unwrap();
    assert!(stream.url.ends_with("sig=ephemeral") && stream.headers.is_empty());
    server.next("POST /op/api/fs/get");
    assert_eq!(client.poster("/shows/2").unwrap_err(), Error::Unsupported);
    assert_eq!(
        client.backdrop("/shows/2").unwrap_err(),
        Error::InvalidResponse
    );
    server.next("POST /op/api/fs/get");
    assert!(!serde_json::to_string(&page).unwrap().contains("fixture"));
}

#[test]
fn openlist_media_uses_its_own_library_and_stream_endpoints() {
    let server = Mock::new(
        Protocol::OpenListMedia,
        vec![
            response(OPEN),
            response(
                r#"{"code":200,"data":{"total":1,"content":[{"id":12,"scraped_name":"Show","is_folder":true}]}}"#,
            ),
            response(
                json!({"code":200,"data":{"id":12,"scraped_name":"Show","is_folder":true,
            "episodes":r#"[{"index":1,"title":"Pilot","season":1},{"index":1,"title":"Second opener","season":2}]"#}})
                .to_string(),
            ),
            response(r#"{"code":200,"data":{"url":"/play/token"}}"#),
        ],
    );
    let client = login(&server.config).unwrap();
    server.next("POST /op/api/auth/login");
    assert!(client.list("", 0, 36).unwrap().items[0].is_folder);
    server.next("GET /op/api/fs/media/list");
    let episodes = client.list("12", 1, 1).unwrap();
    assert_eq!(episodes.total, 2);
    assert_eq!(episodes.items[0].id, "12:2");
    assert_eq!(episodes.items[0].season, Some(2));
    assert_eq!(episodes.items[0].episode, Some(1));
    server.next("GET /op/api/fs/media/item/12");
    let stream = client.resolve("12:2", false).unwrap();
    server.next("GET /op/api/fs/media/stream_url?id=12&episode=2");
    assert!(stream.url.ends_with("/play/token") && stream.headers.is_empty());
}

#[test]
fn webdav_uses_only_scoped_hrefs_and_separate_auth() {
    let reply = r#"<multistatus xmlns="DAV:">
    <response><href>/op/</href><propstat><prop><resourcetype><collection/></resourcetype></prop></propstat></response>
    <response><href>/op/%E7%89%87%20%23.mkv</href><propstat><prop><getcontentlength>100</getcontentlength></prop></propstat></response>
    <response><href>nested/</href><propstat><prop><resourcetype><collection/></resourcetype></prop></propstat></response>
    <response><href>/other/evil</href><propstat><prop/></propstat></response>
    <response><href>https://elsewhere.invalid/op/evil</href><propstat><prop/></propstat></response>
    <response><href>/op/nested%2Fevil</href><propstat><prop/></propstat></response>
    </multistatus>"#;
    let server = Mock::new(Protocol::WebDav, vec![response(reply), response(reply)]);
    let client = login(&server.config).unwrap();
    assert!(
        server
            .next("PROPFIND /op/")
            .to_lowercase()
            .contains("depth: 0")
    );
    let page = client.list("/", 0, 1).unwrap();
    assert!(
        server
            .next("PROPFIND /op/")
            .to_lowercase()
            .contains("depth: 1")
    );
    assert_eq!(page.total, 2);
    assert_eq!(page.items[0].id, "/片 #.mkv");
    assert_eq!(page.items[0].size, Some(100));
    assert!(client.list("/", 1, 1).unwrap().items[0].is_folder);
    let stream = client.resolve(&page.items[0].id, false).unwrap();
    assert!(stream.url.ends_with("/op/%E7%89%87%20%23.mkv"));
    assert!(stream.headers[0].1.starts_with("Basic ") && !stream.url.contains('@'));
    assert!(matches!(
        client.resolve("../evil", false),
        Err(Error::InvalidInput)
    ));
}

#[test]
fn transport_and_envelope_failures_never_surface_secrets() {
    for (reply, expected) in [
        (
            b"HTTP/1.1 401 Error\r\nContent-Length: 7\r\n\r\nfixture".to_vec(),
            Error::Unauthorized,
        ),
        (
            b"HTTP/1.1 302 Redirect\r\nLocation: /steal\r\nContent-Length: 0\r\n\r\n".to_vec(),
            Error::Http(302),
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 30000000\r\n\r\n".to_vec(),
            Error::TooLarge,
        ),
        (
            response(r#"{"code":403,"message":"fixture"}"#),
            Error::Forbidden,
        ),
        (response("fixture"), Error::InvalidResponse),
        (Vec::new(), Error::Offline),
    ] {
        let server = Mock::new(Protocol::OpenList, vec![reply]);
        let err = login(&server.config).err().unwrap();
        assert_eq!(err, expected);
        assert!(!format!("{err:?} {err}").contains("fixture"));
    }
}

#[test]
fn two_users_and_failed_reauthentication_do_not_mix_tokens() {
    let empty = r#"{"Items":[],"TotalRecordCount":0}"#;
    let mut server = Mock::new(
        Protocol::Jellyfin,
        vec![
            response(LOGIN),
            response(r#"{"AccessToken":"another-token","User":{"Id":"u2"}}"#),
            response(empty),
            b"HTTP/1.1 401 Error\r\nContent-Length: 0\r\n\r\n".to_vec(),
            response(empty),
        ],
    );
    let first = login(&server.config).unwrap();
    let first_auth = server.next("POST /op/Users/AuthenticateByName");
    server.config.username = "second".into();
    let second = login(&server.config).unwrap();
    let second_auth = server.next("POST /op/Users/AuthenticateByName");
    assert_ne!(
        first_auth
            .split("DeviceId=")
            .nth(1)
            .unwrap()
            .split(',')
            .next(),
        second_auth
            .split("DeviceId=")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
    );
    first.test().unwrap();
    let req = server.next("GET /op/UserViews?userId=u1");
    assert!(req.contains("fixture-token") && !req.contains("another-token"));
    server.config.secret = "invalid".to_owned();
    assert!(matches!(login(&server.config), Err(Error::Unauthorized)));
    server.next("POST /op/Users/AuthenticateByName");
    second.search("movie & tv", 0, 12).unwrap();
    let req = server.next("GET /op/Items?userId=u2");
    assert!(req.contains("another-token") && !req.contains("fixture-token"));
    assert!(req.contains("searchTerm=movie+%26+tv"));
}

#[test]
fn endpoints_never_accept_embedded_credentials_or_unrelated_schemes() {
    for value in [
        "http://user:fixture@localhost",
        "https://example.invalid?secret=fixture",
        "https://example.invalid#fixture",
        "file:///video",
        "data:text/plain,fixture",
    ] {
        assert_eq!(
            openplayer_sources::endpoint(value).unwrap_err(),
            Error::InvalidInput
        );
    }
}

#[test]
fn refuses_invalid_posters_and_unbounded_pages() {
    let server = Mock::new(
        Protocol::Jellyfin,
        vec![response(LOGIN), response("<svg/>")],
    );
    let session = login(&server.config).unwrap();
    assert_eq!(session.list("", 0, 0).unwrap_err(), Error::InvalidInput);
    assert_eq!(
        session.list("", usize::MAX, 2).unwrap_err(),
        Error::InvalidInput
    );
    assert_eq!(session.poster("1").unwrap_err(), Error::InvalidResponse);
}

#[test]
fn jellyfin_episode_points_to_series_primary_and_landscape_art() {
    let server = Mock::new(
        Protocol::Jellyfin,
        vec![
            response(LOGIN),
            response(
                r#"{"Id":"ep","Name":"Episode","Type":"Episode","SeriesId":"show","SeasonId":"season","ImageTags":{"Primary":"still"}}"#,
            ),
            response(b"\xff\xd8\xffcover"),
            response(b"\xff\xd8\xffwide"),
        ],
    );
    let registration = openplayer_sources::Registration::default();
    let provider = registration.bind(login(&server.config).unwrap().into());
    server.next("POST /op/Users/AuthenticateByName");
    let episode = provider.metadata("ep").unwrap();
    server.next("GET /op/Items/ep?");
    assert_eq!(episode.series_id, "show");
    assert_eq!(episode.season_id, "season");
    assert_eq!(episode.primary_tag, "still");
    provider.poster(&episode.series_id).unwrap();
    server.next("GET /op/Items/show/Images/Primary?");
    provider.backdrop(&episode.series_id).unwrap();
    server.next("GET /op/Items/show/Images/Backdrop/0?");
    drop(registration);
    assert_eq!(provider.backdrop("show").unwrap_err(), Error::Forbidden);
}

#[test]
fn independent_provider_maps_custom_fields_and_scopes_transport() {
    use openplayer_plugin_sdk::{SourcePlan, SourceRequest};
    use openplayer_sources::{Registration, planned_provider};
    let item = json!({"uid":"video-1","title":"Example", "durationMs":111});
    let page = json!({"data":{"videos":[item],"count":2}});
    let server = Mock::new(
        Protocol::Plugin,
        vec![
            response(page.to_string()),
            response(page.to_string()),
            response(item.to_string()),
        ],
    );
    let source = planned_provider(&server.config.endpoint, &server.config.secret, |request| {
        let mut plan = SourcePlan::default();
        plan.path = match request {
            SourceRequest::List {
                parent,
                offset,
                limit,
            } => {
                assert_eq!((parent.as_str(), offset, limit), ("folder", 1, 1));
                plan.query.insert("index".into(), offset.to_string());
                "api/videos".into()
            }
            SourceRequest::Search { text, .. } => {
                plan.query.insert("term".into(), text);
                "find".into()
            }
            SourceRequest::Metadata { id } => format!("meta/{id}"),
            SourceRequest::Poster { .. } => "../escaped".into(),
            SourceRequest::Resolve { id } => format!("stream/{id}"),
        };
        for (key, value) in [
            ("items", "/data/videos"),
            ("total", "/data/count"),
            ("id", "/uid"),
            ("name", "/title"),
        ] {
            plan.fields.insert(key.into(), value.into());
        }
        Ok(plan)
    })
    .unwrap();
    let registration = Registration::default();
    let provider = registration.bind(source);
    let listing = provider.list("folder", 1, 1).unwrap();
    assert_eq!(listing.total, 2);
    let request = server.next("GET /op/api/videos?index=1 ");
    assert!(
        request
            .to_lowercase()
            .contains("authorization: bearer fixture")
    );
    assert_eq!(listing.items[0].id, "video-1");
    assert!(!serde_json::to_string(&listing).unwrap().contains("fixture"));
    assert_eq!(
        provider.search("A & B", 0, 1).unwrap().items[0].name,
        "Example"
    );
    server.next("GET /op/find?term=A+%26+B ");
    assert_eq!(provider.metadata("video-1").unwrap().duration_ms, Some(111));
    server.next("GET /op/meta/video-1 ");
    let resolved = provider.resolve("video-1", false).unwrap();
    assert_eq!(
        resolved.url,
        format!("{}/stream/video-1", server.config.endpoint)
    );
    assert_eq!(resolved.headers[0].1, "Bearer fixture");
    assert!(provider.poster("video-1").is_err());
    assert!(provider.resolve("../evil", false).is_err());
    assert!(provider.resolve("video-1", true).is_err());
    drop(registration);
    assert!(matches!(
        provider.resolve("video-1", false),
        Err(Error::Forbidden)
    ));
}
