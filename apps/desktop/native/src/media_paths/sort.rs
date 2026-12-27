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
    #[optimize(speed)]
    fn cmp(&self, other: &Self) -> Ordering {
        let (left, right) = (self.0.as_bytes(), other.0.as_bytes());
        for (i, (&a, &b)) in left.iter().zip(right).enumerate() {
            if a == b {
                continue;
            }
            if !a.is_ascii_digit() && !b.is_ascii_digit() {
                return a.cmp(&b);
            }
            // Only the first unequal run matters. A mismatch inside or at the
            // end of a number must include the shared digits (110 < 1001).
            let mut start = i;
            while start > 0 && left[start - 1].is_ascii_digit() {
                start -= 1;
            }
            return token(&left[start..]).cmp(&token(&right[start..]));
        }
        left.len().cmp(&right.len())
    }
}

impl PartialOrd for NaturalName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// Numbers precede text, even punctuation. At equal value fewer zeros win.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Token<'a> {
    Number(usize, &'a [u8], usize),
    Text,
}

fn token(run: &[u8]) -> Token<'_> {
    let len = run.iter().take_while(|b| b.is_ascii_digit()).count();
    if len == 0 {
        return Token::Text;
    }
    let zeros = run[..len].iter().take_while(|&&b| b == b'0').count();
    let significant = &run[zeros..len];
    Token::Number(significant.len(), significant, len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_difference_preserves_natural_run_boundaries() {
        for (first, second) in [
            ("第110集", "第1001集"),
            ("s02e9", "s02e10"),
            ("v9.mp4", "v90.mp4"),
            ("v9.mp4", "v!.mp4"),
            ("v0", "v00"),
            ("v01b", "v001a"),
            ("v123", "v123.mkv"),
            ("clip-É", "clip-Ê"),
        ] {
            let a = natural_name_key(first);
            let b = natural_name_key(second);
            assert_eq!(a.cmp(&b), Ordering::Less, "{first} / {second}");
            assert_eq!(b.cmp(&a), Ordering::Greater, "{second} / {first}");
        }
    }
}
