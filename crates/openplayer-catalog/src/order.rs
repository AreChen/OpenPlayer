//! One deterministic key for persistent media shelves and plugin indexes.
//! A record reference is local to its source. Ties on title and rank therefore
//! include both id and source. No concatenation or delimiter escaping needed.

pub type Key<'a> = (&'a str, u64, &'a str, &'a str, &'a str);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Title,
}

impl Sort {
    pub fn key<'a>(
        self,
        scope: &'a str,
        rank: u64,
        title: &'a str,
        id: &'a str,
        source: &'a str,
    ) -> Key<'a> {
        let position = match self {
            Self::Newest => !rank,
            Self::Title => 0,
        };
        (scope, position, title, id, source)
    }
}

pub fn first(scope: &str) -> Key<'_> {
    (scope, 0, "", "", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ties_and_extreme_ranks_have_stable_order() {
        let newest = |rank, title, id, source| Sort::Newest.key("a", rank, title, id, source);
        let head = newest(u64::MAX, "", "0", "s");
        assert!(first("a") < head);
        assert!(head < newest(0, "", "0", "s"));
        assert!(newest(1, "ab", "1", "x") < newest(1, "ab", "1", "y"));
        assert!(newest(1, "ab", "1", "y") < newest(1, "ab", "2", "x"));
        assert!(
            Sort::Title.key("b", 0, "aa", "2", "a")
                < Sort::Title.key("b", u64::MAX, "ab", "1", "a")
        );
    }
}
