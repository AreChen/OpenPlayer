use openplayer_media_tools::{Error, Query, discover, extract};
use std::{fs, process::Command};

const SRT: &str = "1\r\n00:00:00,500 --> 00:00:01,250\r\n<i>Hello</i> 你好\r\n\r\n2\r\n00:00:02,000 --> 00:00:02,800\r\nHELLO two\r\n";
const ASS: &str = r"[Script Info]
ScriptType: v4.00+
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.75,0:00:02.50,Default,,0,0,0,,{\i1}Second,\N字幕
";

#[test]
fn matches_only_siblings_and_filters_before_paging() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let media = dir.join("movie.avi");
    fs::write(&media, []).unwrap();
    fs::write(dir.join("movie.en.srt"), SRT).unwrap();
    fs::write(dir.join("movie2.srt"), SRT).unwrap();
    fs::write(dir.join("movie.ssa"), ASS).unwrap();
    fs::write(dir.join("movie.ass"), ASS).unwrap();
    fs::write(dir.join("movie.vtt"),"\u{feff}WEBVTT\n\nNOTE memo\n\nid\n00:02.030 --> 00:03.500 align:start\n<v Sam>你好 &amp; Hi!\n").unwrap();
    let tracks = discover(&media, &|| false).unwrap();
    assert_eq!(tracks.len(), 4);
    for track in tracks {
        let doc = extract(&media, &track.id, &|| false).unwrap();
        let page = doc.page(&Query::default()).unwrap();
        assert!(page.complete);
        match track.format.as_str() {
            "ass" | "ssa" => assert_eq!(page.cues[0].text, "Second,\n字幕"),
            "vtt" => {
                assert_eq!(page.cues[0].text, "你好 & Hi!");
                assert_eq!(page.cues[0].start_ms, 2030);
            }
            "srt" => {
                assert_eq!(track.language.as_deref(), Some("en"));
                let mut query = Query {
                    limit: 1,
                    search: Some("heLLo".into()),
                    ..Default::default()
                };
                let first = doc.page(&query).unwrap();
                assert_eq!(first.total, 2);
                assert_eq!(first.cues[0].text, "Hello 你好");
                assert_eq!(first.text_bytes, "Hello 你好HELLO two".len());
                query.offset = first.next_offset.unwrap();
                let second = doc.page(&query).unwrap();
                assert_eq!(second.next_offset, None);
                assert_eq!(second.cues[0].start_ms, 2000);
                query.offset = 0;
                query.start_ms = Some(1250);
                assert_eq!(doc.page(&query).unwrap().total, 1);
                query.end_ms = Some(1250);
                assert_eq!(doc.page(&query).unwrap_err(), Error::BadQuery);
                assert_eq!(
                    doc.page_with_cancel(&Query::default(), &|| true)
                        .unwrap_err(),
                    Error::Cancelled
                );
            }
            _ => panic!(),
        }
    }
    for id in [
        "sidecar:movie2.srt",
        "sidecar:../movie.en.srt",
        "sidecar:C:\\elsewhere.srt",
    ] {
        assert_eq!(
            extract(&media, id, &|| false).unwrap_err(),
            Error::TrackNotFound
        );
    }
    assert_eq!(discover(&media, &|| true).unwrap_err(), Error::Cancelled);
}

#[test]
fn detects_truncated_cues_and_bounded_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.srt");
    let text = format!("00:00:00,100 --> 00:00:01,100\n{}\n\n", "a".repeat(100_000)).repeat(3)
        + "4\n00:00:00,100 -->";
    fs::write(&path, text).unwrap();
    let doc = extract(&path, "sidecar:track.srt", &|| false).unwrap();
    let page = doc.page(&Query::default()).unwrap();
    assert!(!page.complete);
    assert_eq!(page.total, 3);
    assert_eq!(page.next_offset, Some(2));
    assert_eq!(page.cues.len(), 2);
    assert_eq!(
        doc.page(&Query {
            offset: usize::MAX,
            ..Default::default()
        })
        .unwrap()
        .next_offset,
        None
    );
}

#[test]
fn rejects_malformed_containers() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        (
            "movie.mkv",
            &b"\x18\x53\x80\x67\xff\x16\x54\xae\x6b\x88"[..],
        ),
        (
            "movie.mp4",
            &b"\0\0\0\x01moov\xff\xff\xff\xff\xff\xff\xff\xff"[..],
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        assert_eq!(discover(&path, &|| false).unwrap_err(), Error::Invalid);
    }
}

#[test]
#[ignore = "generates temporary real media with local FFmpeg"]
fn ffmpeg_multiple_embedded_tracks() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("first.srt"), SRT).unwrap();
    fs::write(dir.path().join("other.ass"), ASS).unwrap();
    for (name, codec) in [("movie.mkv", "copy"), ("movie.mp4", "mov_text")] {
        let status = Command::new("ffmpeg")
            .current_dir(dir.path())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=160x96:rate=10:duration=3",
                "-i",
                "first.srt",
                "-i",
                "other.ass",
                "-map",
                "0:v",
                "-map",
                "1:s",
                "-map",
                "2:s",
                "-metadata:s:s:0",
                "language=eng",
                "-metadata:s:s:1",
                "language=zho",
                "-c:v",
                "mpeg4",
                "-c:s",
                codec,
                name,
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let path = dir.path().join(name);
        let tracks = discover(&path, &|| false).unwrap();
        assert_eq!(tracks.len(), 2);
        for track in tracks {
            assert!(track.embedded && track.supported);
            let page = extract(&path, &track.id, &|| false)
                .unwrap()
                .page(&Query::default())
                .unwrap();
            assert!(page.complete, "{page:?}");
            let cue = &page.cues[0];
            match track.language.as_deref() {
                Some("eng") => {
                    assert_eq!(page.total, 2);
                    assert_eq!((cue.start_ms, cue.end_ms), (500, 1250));
                    assert_eq!(cue.text, "Hello 你好");
                    assert_eq!((page.cues[1].start_ms, page.cues[1].end_ms), (2000, 2800));
                }
                Some("zho") => {
                    assert_eq!(page.total, 1);
                    assert_eq!((cue.start_ms, cue.end_ms), (750, 2500));
                    assert_eq!(cue.text, "Second,\n字幕");
                }
                _ => panic!("{track:?}"),
            }
        }
    }
}
