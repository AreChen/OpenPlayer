use pinyin::ToPinyin;
use std::{cmp::Ordering, path::Path};
use unicode_normalization::UnicodeNormalization;
mod episodes;

pub(super) fn sort_media_paths(paths: &mut [String]) {
    paths.sort_by_cached_key(|path| {
        let name = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        (smart_name_key(name), path.to_ascii_lowercase())
    });
}

pub(crate) fn natural_name_key(text: &str) -> NaturalName {
    if text.is_ascii() {
        return NaturalName(text.to_ascii_lowercase());
    }
    // Skip normalization only when the quick check proves NFKC.
    use unicode_normalization::{IsNormalized, is_nfkc_quick};
    let normalized;
    let input = if is_nfkc_quick(text.chars()) == IsNormalized::Yes {
        text
    } else {
        normalized = text.nfkc().collect::<String>();
        &normalized
    };
    let mut folded = input.to_lowercase();
    // Decimal digits beyond the widths normalized by NFKC.
    fn decimal(c: char) -> char {
        let zero = match c {
            '٠'..='٩' => '٠',
            '۰'..='۹' => '۰',
            '०'..='९' => '०',
            '০'..='৯' => '০',
            '๐'..='๙' => '๐',
            _ => return c,
        };
        (b'0' + (c as u32 - zero as u32) as u8) as char
    }
    if folded.chars().any(|c| decimal(c) != c) {
        folded = folded.chars().map(decimal).collect();
    }
    NaturalName(folded)
}

pub(crate) fn smart_name_key(text: &str) -> NaturalName {
    let name = natural_name_key(text);
    if name.0.contains('第')
        && name.0.contains([
            '零', '〇', '一', '二', '两', '兩', '三', '四', '五', '六', '七', '八', '九', '十',
            '百', '千',
        ])
    {
        NaturalName(episodes::normalize(&name.0))
    } else {
        name
    }
}

pub(crate) fn episode_key(text: &str) -> Option<(u32, u32)> {
    episodes::parse(&smart_name_key(text).0)
}

pub(crate) fn pinyin_key(text: &str) -> NaturalName {
    let mut out = String::with_capacity(text.len());
    for c in smart_name_key(text).0.chars() {
        if let Some(py) = c.to_pinyin() {
            out.push_str(py.plain());
            out.push(' ')
        } else {
            out.push(c)
        }
    }
    NaturalName(out)
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct NaturalName(String);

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
