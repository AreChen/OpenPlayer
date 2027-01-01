//! Playback data shared by the session, the desktop and the mpv adapter.
use std::path::Path;

/// Transport decision for an absolute seek on the current timeline.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum SeekMode {
    Exact,
    // A continuation already passed the seekability check on this timeline.
    ContinueExact,
    Preview,
    Coalesce,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub source: String,
    pub name: String,
    pub network: bool,
}

impl Media {
    pub fn local(source: String) -> Self {
        let name = Path::new(&source).file_name().map_or_else(
            || source.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self {
            source,
            name,
            network: false,
        }
    }

    pub fn stream(source: String, name: String) -> Self {
        Self {
            source,
            name,
            network: true,
        }
    }

    pub fn is_hls(&self) -> bool {
        self.network && is_hls_manifest_media_url(&self.source)
    }
}

fn is_hls_manifest_media_url(source: &str) -> bool {
    let Some((scheme, rest)) = source.trim().split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && rest
            .split(['?', '#'])
            .next()
            .and_then(|url| url.split_once('/'))
            .and_then(|(_, path)| path.rsplit_once('.'))
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("m3u8"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: i32,
    pub kind: String,
    pub title: Option<String>,
    pub language: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// One observation of the backend clock. Live sources may omit timing data.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClockSample {
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub paused: bool,
    pub buffering: bool,
    pub seeking: bool,
    pub eof: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_hls_from_the_http_path_only() {
        assert!(is_hls_manifest_media_url(
            "HTTPS://example.com/live.M3U8?token=a#part"
        ));
        for source in [
            "https://media.m3u8",
            "https://example.com/video.mp4?manifest=live.m3u8",
            "rtsp://example.com/live.m3u8",
            "local.m3u8",
        ] {
            assert!(!is_hls_manifest_media_url(source), "{source}");
        }
    }

    #[test]
    fn local_files_use_the_filename_and_never_force_the_stream_demuxer() {
        let item = Media::local("clips/节目.m3u8".into());
        assert_eq!(item.name, "节目.m3u8");
        assert!(!item.is_hls());
        assert!(Media::stream("https://example.org/live.m3u8".into(), "live".into()).is_hls());
    }
}
