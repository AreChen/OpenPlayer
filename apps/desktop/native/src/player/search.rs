//! Shared, local-only matching for file names, settings and plugin metadata.
use pinyin::ToPinyin;
use unicode_normalization::UnicodeNormalization;

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Query {
    terms: Vec<String>,
    phonetic: bool,
}

fn fold(text: &str) -> String {
    let mut out = String::new();
    fold_into(text, &mut out);
    out
}

fn fold_into(text: &str, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        out.push_str(text);
        out.make_ascii_lowercase();
        return;
    }
    out.reserve(text.len());
    for c in text.nfkd().flat_map(char::to_lowercase) {
        match c {
            // Preserve vowel marks and voicing in scripts outside this accent range.
            '\u{0300}'..='\u{036f}' => (),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ø' => out.push('o'),
            'ł' => out.push('l'),
            'ς' => out.push('σ'),
            'ァ'..='ヶ' => out.push(char::from_u32(c as u32 - 0x60).unwrap()),
            _ => out.push(c),
        }
    }
}

#[derive(Default)]
struct Scratch {
    folded: String,
    full: String,
    initials: String,
}

impl Query {
    pub(super) fn new(text: &str) -> Self {
        let terms: Vec<_> = fold(text).split_whitespace().map(str::to_owned).collect();
        let phonetic = terms
            .iter()
            .any(|t| t.bytes().any(|b| b.is_ascii_alphabetic()));
        Self { terms, phonetic }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub(super) fn matches(&self, text: &str) -> bool {
        self.matches_with(text, &mut Scratch::default())
    }

    // A directory walker owns one matcher per worker. Reuse storage for
    // successive names without sharing mutable state between threads.
    pub(super) fn matcher(&self) -> impl FnMut(&str) -> bool + '_ {
        let mut scratch = Scratch::default();
        move |text| self.matches_with(text, &mut scratch)
    }

    fn matches_with(&self, text: &str, scratch: &mut Scratch) -> bool {
        if self.is_empty() {
            return true;
        }
        let Scratch {
            folded,
            full,
            initials,
        } = scratch;
        fold_into(text, folded);
        let mut unmatched = self
            .terms
            .iter()
            .filter(|term| !folded.contains(term.as_str()));
        let Some(first) = unmatched.next() else {
            return true;
        };
        // Generate alternate spellings only for unmatched Latin queries.
        if !self.phonetic {
            return false;
        }
        full.clear();
        initials.clear();
        append_phonetic(folded, full, initials);
        std::iter::once(first)
            .chain(unmatched)
            .all(|term| phonetic_match(term, full, initials))
    }

    pub(super) fn matches_index(&self, index: &SearchIndex) -> bool {
        self.matches_forms(&index.literal, &index.full, &index.initials)
    }

    pub(super) fn matches_forms(&self, folded: &str, full: &str, initials: &str) -> bool {
        self.terms.iter().all(|term| {
            folded.contains(term) || (self.phonetic && phonetic_match(term, full, initials))
        })
    }
}

fn phonetic_match(term: &str, full: &str, initials: &str) -> bool {
    full.contains(term) || (term.len() >= 2 && initials.contains(term))
}

// Built once per indexed record. Keep long synopses literal and prevent
// accidental matches across unrelated fields.
#[derive(Default, Clone, PartialEq)]
pub(super) struct SearchIndex {
    literal: String,
    full: String,
    initials: String,
}

impl SearchIndex {
    pub(super) fn forms(&self) -> (&str, &str, &str) {
        (&self.literal, &self.full, &self.initials)
    }

    pub(super) fn new(fields: &[&str], summary: &str) -> Self {
        let mut index = Self::default();
        for field in fields.iter().filter(|f| !f.is_empty()) {
            let folded = fold(field);
            index.literal.push_str(&folded);
            append_phonetic(&folded, &mut index.full, &mut index.initials);
            index.literal.push('\n');
            index.full.push('\n');
            index.initials.push('\n');
        }
        index.literal.push_str(&fold(summary));
        index
    }
}

fn append_phonetic(folded: &str, full: &mut String, initials: &mut String) {
    // ASCII still has searchable joined words, initials and digits.
    // It never needs the Unicode categorization or pinyin tables.
    if folded.is_ascii() {
        let mut word_start = true;
        for b in folded.bytes() {
            if b.is_ascii_alphanumeric() {
                full.push(b as char);
                if word_start || b.is_ascii_digit() {
                    initials.push(b as char);
                }
                word_start = false;
            } else {
                word_start = true;
            }
        }
        return;
    }
    append_unicode(folded, full, initials);
}

fn append_unicode(folded: &str, full: &mut String, initials: &mut String) {
    let mut word_start = true;
    for c in folded.chars() {
        if let Some(py) = c.to_pinyin() {
            full.push_str(py.plain());
            initials.push(py.plain().as_bytes()[0] as char);
            word_start = true;
        } else if c.is_alphanumeric() {
            full.push(c);
            if word_start || c.is_numeric() {
                initials.push(c);
            }
            word_start = false;
        } else {
            word_start = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    // Reference for both the scratch matcher and the precomputed forms.
    fn original(query: &Query, text: &str) -> bool {
        let folded = fold(text);
        if query.terms.iter().all(|term| folded.contains(term)) {
            return true;
        }
        if !query.phonetic {
            return false;
        }
        let (mut full, mut initials) = (String::new(), String::new());
        append_unicode(&folded, &mut full, &mut initials);
        query.matches_forms(&folded, &full, &initials)
    }

    #[test]
    fn reused_matcher_resets_words_and_digits_across_scripts_and_misses() {
        let names = [
            "Foo.02 Bar",
            "foo_bar",
            "Ｆｏｏ　ＢＡＲ",
            "",
            "字幕 AI",
            "无痕模式",
            "Café",
            "ПОДкаст",
            "카메라",
            "カメラ",
            "かめら",
            "Ελλάς",
            "Straße",
            "東京 ",
            "第 3 集 Episode 03",
            "2026 - 同步",
            "字幕 02 / 英文",
            "Ａヵ",
            "and",
            "A",
        ];
        for key in [
            "fb",
            "f02b",
            "foo02bar",
            "zm ai",
            "dlss",
            "02",
            "",
            "cafe",
            "zimu",
            "zm",
            "whms",
            "strasse",
            "под",
            "ｶﾒﾗ",
            "ς",
            "ep 集",
            "3 ep",
            "東京",
            "A",
            "ⓐ",
        ] {
            let query = Query::new(key);
            let mut matches = query.matcher();
            for name in names {
                let expected = original(&query, name);
                assert_eq!(matches(name), expected, "{key} / {name}");
                assert_eq!(
                    query.matches_index(&SearchIndex::new(&[name], "")),
                    expected,
                    "indexed {key} / {name}"
                );
            }
        }
    }

    #[test]
    #[ignore = "Compare the original matcher with the media browser walker"]
    fn measure_browser_search() {
        for (mixed, key) in [(false, "fb"), (true, "zm")] {
            let names: Vec<_> = (0..50_000)
                .map(|i| match (i % 8, mixed) {
                    (0, true) => format!("纪录片 第{i}集 电影世界.mkv"),
                    (1, true) => format!("字幕 合集 第{i}集.MP4"),
                    (2, true) => format!("카메라 Café Straße 第{i}页.webm"),
                    (3, true) => format!("日本語 カメラ Episode {i}.mkv"),
                    (4, _) => format!("Foo Bar {i} _subtitle.mp4"),
                    _ => format!("Camera Sample S01_E{i:05} (2160p) [4K]-1080P.mov"),
                })
                .collect();
            for term in ["zznotfound", "fb", "zm", "2160p", "zimu 4"] {
                let query = Query::new(term);
                let mut matches = query.matcher();
                for name in &names {
                    assert_eq!(original(&query, name), matches(name), "{term} / {name}");
                }
            }
            let query = Query::new(key);
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..23 {
                for mode in [round % 2, 1 - round % 2] {
                    let start = Instant::now();
                    let mut matches = query.matcher();
                    let hits = black_box(&names)
                        .iter()
                        .filter(|name| {
                            if mode == 0 {
                                original(&query, name)
                            } else {
                                matches(name)
                            }
                        })
                        .count();
                    let elapsed = start.elapsed();
                    assert_eq!(hits, 6250);
                    if round >= 3 {
                        times[mode].push(elapsed);
                    }
                }
            }
            let [baseline, reused] = times.map(|mut v| {
                v.sort_unstable();
                v[v.len() / 2]
            });
            eprintln!(
                "browser search names=50000 key={key} baseline_median={baseline:?} reused_median={reused:?}"
            );
        }
    }

    #[test]
    fn matches_multiple_scripts_and_separated_terms() {
        for (query, text) in [
            ("WHMS", "无痕模式"),
            ("zimu AI", "AI 实时字幕"),
            ("zm", "字幕排版"),
            ("dlss", "ＤＬＳＳ"),
            ("STRASSE", "Straße"),
            ("Cafe", "Café"),
            ("под", "ПОДкаст"),
            ("かめら", "カメラ"),
            ("ｶﾒﾗ", "かめら"),
            ("ep 电影", "电影 EP.03"),
            ("fb", "Foo Bar"),
            ("", "anything"),
        ] {
            assert!(Query::new(query).matches(text), "{query} / {text}");
        }
        assert!(!Query::new("zm export").matches("字幕排版"));
        assert!(!Query::new("mp4").matches("film.mkv"));
    }
}
