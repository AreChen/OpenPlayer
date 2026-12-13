use crate::Repeat;
use openplayer_media::Media;
use std::collections::HashSet;

/// Selection survives stop and playback startup failures so the user can retry.
#[derive(Default)]
pub struct PlaybackQueue {
    entries: Vec<Media>,
    selected: Option<usize>,
}

impl PlaybackQueue {
    pub fn new(entries: Vec<Media>) -> Self {
        Self {
            entries,
            selected: None,
        }
    }

    pub fn entries(&self) -> &[Media] {
        &self.entries
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Commit a selection only after the backend accepts the load.
    pub fn select(&mut self, index: usize) {
        if index < self.entries.len() {
            self.selected = Some(index);
        }
    }

    /// Preserve the input order and the desktop's ASCII-insensitive file keys.
    pub fn append_local(&mut self, paths: Vec<String>) -> bool {
        let mut seen: HashSet<_> = self
            .entries
            .iter()
            .map(|item| item.source.to_ascii_lowercase())
            .collect();
        let before = self.entries.len();
        self.entries.extend(
            paths
                .into_iter()
                .filter(|path| seen.insert(path.to_ascii_lowercase()))
                .map(Media::local),
        );
        self.entries.len() != before
    }

    pub fn previous(&self, repeat: Repeat) -> Option<usize> {
        let index = self.selected?;
        if index > 0 {
            Some(index - 1)
        } else if self.entries.len() > 1 && matches!(repeat, Repeat::All) {
            Some(self.entries.len() - 1)
        } else {
            None
        }
    }

    pub fn next(&self, repeat: Repeat) -> Option<usize> {
        let index = self.selected?;
        if index + 1 < self.entries.len() {
            Some(index + 1)
        } else if self.entries.len() > 1 && matches!(repeat, Repeat::All) {
            Some(0)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_preserves_order_and_selection_and_deduplicates() {
        let mut queue = PlaybackQueue::default();
        assert!(queue.append_local(vec!["a.mp4".into(), "A.mp4".into()]));
        assert_eq!(queue.selected(), None);
        queue.select(0);
        assert_eq!(queue.previous(Repeat::All), None);
        assert_eq!(queue.next(Repeat::All), None);
        assert!(queue.append_local(vec!["B.mp4".into(), "a.mp4".into(), "b.mp4".into()]));
        assert!(!queue.append_local(vec!["B.mp4".into()]));
        assert_eq!(queue.entries().len(), 2);
        assert_eq!(queue.entries()[1].name, "B.mp4");
        assert_eq!(queue.selected(), Some(0));
    }

    #[test]
    fn navigation_wraps_only_in_repeat_all_and_invalid_selection_is_ignored() {
        let mut queue = PlaybackQueue::default();
        queue.append_local(vec!["one".into(), "two".into(), "three".into()]);
        queue.select(0);
        assert_eq!(queue.previous(Repeat::One), None);
        assert_eq!(queue.previous(Repeat::All), Some(2));
        assert_eq!(queue.next(Repeat::One), Some(1));
        queue.select(2);
        queue.select(99);
        assert_eq!(queue.previous(Repeat::Off), Some(1));
        assert_eq!(queue.next(Repeat::Off), None);
        assert_eq!(queue.next(Repeat::All), Some(0));
    }
}
