//! Shared, local-only matching for file names, settings and plugin metadata.
use pinyin::ToPinyin;
use unicode_normalization::UnicodeNormalization;

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Query {
    terms: Vec<String>,
    phonetic: bool,
}

fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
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
    out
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
        if self.is_empty() {
            return true;
        }
        let folded = fold(text);
        if self.terms.iter().all(|term| folded.contains(term)) {
            return true;
        }
        // Generate alternate spellings only for unmatched Latin queries.
        if !self.phonetic {
            return false;
        }
        let mut full = String::new();
        let mut initials = String::new();
        append_phonetic(&folded, &mut full, &mut initials);
        self.matches_forms(&folded, &full, &initials)
    }

    pub(super) fn matches_index(&self, index: &SearchIndex) -> bool {
        self.matches_forms(&index.literal, &index.full, &index.initials)
    }

    fn matches_forms(&self, folded: &str, full: &str, initials: &str) -> bool {
        self.terms.iter().all(|term| {
            folded.contains(term)
                || (self.phonetic
                    && (full.contains(term) || (term.len() >= 2 && initials.contains(term))))
        })
    }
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
