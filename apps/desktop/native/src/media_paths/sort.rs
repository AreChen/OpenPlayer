use std::{cmp::Ordering, path::Path};

pub(super) fn sort_media_paths(paths: &mut [String]) {
    paths.sort_by_cached_key(|path| {
        let name = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        // Playlist ordering historically folds ASCII only. The browser's
        // display-name key also folds Unicode.
        (
            NaturalName(name.to_ascii_lowercase()),
            path.to_ascii_lowercase(),
        )
    });
}

pub(crate) fn natural_name_key(text: &str) -> impl Ord + use<> {
    NaturalName(text.to_lowercase())
}

#[derive(Eq, PartialEq)]
struct NaturalName(String);

impl Ord for NaturalName {
    fn cmp(&self, other: &Self) -> Ordering {
        tokens(&self.0).cmp(tokens(&other.0))
    }
}

impl PartialOrd for NaturalName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// Compare borrowed runs without allocating token vectors or parsing an
// unbounded episode number into an integer. At equal value fewer zeros win.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Token<'a> {
    Number(usize, &'a [u8], usize),
    Text(&'a [u8]),
}

fn tokens(text: &str) -> impl Iterator<Item = Token<'_>> {
    text.as_bytes()
        .chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit())
        .map(|run| {
            if run[0].is_ascii_digit() {
                let zeros = run.iter().take_while(|&&b| b == b'0').count();
                let significant = &run[zeros..];
                Token::Number(significant.len(), significant, run.len())
            } else {
                Token::Text(run)
            }
        })
}
