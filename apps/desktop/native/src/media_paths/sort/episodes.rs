//! Recognize explicit season/episode markers. Bare years, release groups,
//! dimensions and codec numbers are never episode identifiers.
fn number(text: &str) -> Option<u32> {
    let (mut value, mut pending, mut unit) = (0, None, 10000);
    for ch in text.chars() {
        let digit = match ch {
            '零' | '〇' => 0,
            '一' => 1,
            '二' | '两' | '兩' => 2,
            '三' => 3,
            '四' => 4,
            '五' => 5,
            '六' => 6,
            '七' => 7,
            '八' => 8,
            '九' => 9,
            '十' | '百' | '千' => {
                let next = match ch {
                    '十' => 10,
                    '百' => 100,
                    _ => 1000,
                };
                if next >= unit {
                    return None;
                }
                value += pending.take().unwrap_or(1) * next;
                unit = next;
                continue;
            }
            _ => ch.to_digit(10)?,
        };
        pending = Some(
            pending
                .unwrap_or(0u32)
                .checked_mul(10)?
                .checked_add(digit)?,
        );
        if pending? > 9999 {
            return None;
        }
    }
    (!text.is_empty()).then_some(value + pending.unwrap_or(0))
}

pub(super) fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once('第') {
        out.push_str(head);
        out.push('第');
        let end = tail.char_indices().take(10).find(|(_, c)| {
            matches!(
                c,
                '集' | '季' | '话' | '話' | '章' | '部' | '回' | '期' | '巻' | '卷'
            )
        });
        if let Some((at, _)) = end
            && let Some(v) = number(tail[..at].trim())
        {
            out.push_str(&v.to_string());
            rest = &tail[at..];
        } else {
            rest = tail
        }
    }
    out.push_str(rest);
    out
}

fn digits(s: &str) -> Option<(u32, &str)> {
    let s = s.trim_start_matches([' ', '.', '-', '_']);
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=5).contains(&n) {
        return None;
    }
    Some((s[..n].parse().ok()?, &s[n..]))
}

pub(super) fn parse(text: &str) -> Option<(u32, u32)> {
    let mut season = 1;
    for (i, c) in text.char_indices() {
        let rest = &text[i..];
        if c == '第'
            && let Some((n, tail)) = digits(&rest[3..])
        {
            if tail.starts_with('季') {
                season = n
            }
            if tail.starts_with(['集', '话', '話', '章', '回', '期', '巻', '卷']) {
                return Some((season, n));
            }
        }
        if i > 0 && text.as_bytes()[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        if let Some(after) = rest.strip_prefix('s')
            && let Some((s, tail)) = digits(after)
            && let Some(ep) = tail
                .trim_start_matches([' ', '.', '-', '_'])
                .strip_prefix('e')
            && let Some((n, _)) = digits(ep)
        {
            return Some((s, n));
        }
        if let Some((n, tail)) = digits(rest) {
            if tail.starts_with('화') {
                return Some((season, n));
            }
            if n < 100
                && let Some(x) = tail.strip_prefix('x')
                && let Some((e, _)) = digits(x)
            {
                return Some((n, e));
            }
        }
        if !c.is_alphabetic() {
            continue;
        }
        for marker in ["season", "temporada", "saison", "staffel", "시즌"] {
            if let Some(after) = rest.strip_prefix(marker)
                && let Some((s, _)) = digits(after)
            {
                season = s;
                break;
            }
        }
        for marker in [
            "e",
            "ep",
            "episode",
            "épisode",
            "episodio",
            "episódio",
            "folge",
            "capítulo",
            "chapter",
            "серия",
            "глава",
        ] {
            if let Some(after) = rest.strip_prefix(marker)
                && let Some((n, _)) = digits(after)
            {
                return Some((season, n));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{episode_key, natural_name_key, pinyin_key, smart_name_key};
    #[test]
    fn multilingual_names_and_episodes() {
        assert!(smart_name_key("第九集") < smart_name_key("第十二集"));
        assert!(smart_name_key("第2集") < smart_name_key("第02集"));
        for nine in ["９", "٩", "۹", "९", "৯", "๙"] {
            assert_eq!(natural_name_key(nine), natural_name_key("9"));
        }
        assert!(natural_name_key("Épisode ９") < natural_name_key("E\u{301}PISODE ١٠"));
        assert!(pinyin_key("安") < pinyin_key("张"));
        for (name, expected) in [
            ("[Group] Show.S02E03.2024.1080p.mkv", (2, 3)),
            ("番剧 第二季第一百零九話", (2, 109)),
            ("第千二百三十四集", (1, 1234)),
            ("Season 2 Episode 9", (2, 9)),
            ("시즌 3 12화", (3, 12)),
            ("Show 2x05", (2, 5)),
            ("第０２季第三集", (2, 3)),
            ("Capítulo 123", (1, 123)),
        ] {
            assert_eq!(episode_key(name), Some(expected), "{name}")
        }
        for name in [
            "2025.3840x2160.x265",
            "video.1080p.HEVC",
            "1080p.mp4",
            "第一名",
            "S01演唱会",
        ] {
            assert_eq!(episode_key(name), None)
        }
    }
}
