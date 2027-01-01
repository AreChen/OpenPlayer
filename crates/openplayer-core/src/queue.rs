use crate::Repeat;
use openplayer_media::Media;
use std::{
    collections::HashSet,
    sync::atomic::{AtomicU64, Ordering},
};

// Opaque, process-local identities survive moves and distinguish two entries
// with the same name. A new queue must not reuse a replaced queue's IDs.
fn allocate_ids(count: usize) -> std::ops::Range<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let first = NEXT.fetch_add(count as u64, Ordering::Relaxed);
    first..first + count as u64
}

/// Physical playlist entries never get moved by shuffle. A round contains
/// indices in playback order: history | current | pinned next | remaining.
/// Keep at most one neighbouring round in each direction for previous/next
/// across a wrap. Peeking never advances the cursor or rerolls the queue.
#[derive(Default)]
pub struct PlaybackQueue {
    entries: Vec<Media>,
    ids: Vec<u64>,
    shuffled: bool,
    round: Vec<usize>,
    cursor: usize,
    pinned: usize,
    previous_round: Vec<usize>,
    next_round: Vec<usize>,
}

impl PlaybackQueue {
    pub fn new(entries: Vec<Media>) -> Self {
        Self {
            ids: allocate_ids(entries.len()).collect(),
            entries,
            ..Self::default()
        }
    }

    pub fn entries(&self) -> &[Media] {
        &self.entries
    }

    pub fn ids(&self) -> &[u64] {
        &self.ids
    }

    pub fn selected(&self) -> Option<usize> {
        self.round.get(self.cursor).copied()
    }

    /// Commit a direct selection only after the backend accepts its load.
    pub fn select(&mut self, index: usize) {
        if index >= self.entries.len() || self.selected() == Some(index) {
            return;
        }
        if self.shuffled && self.selected().is_some() {
            // Explicitly picking a shuffled item consumes that item, keeping
            // the order of the remaining picks and the actual history.
            self.play_next(index);
            self.advance(Repeat::Through);
        } else {
            self.start_round(index, &[]);
        }
    }

    fn start_round(&mut self, selected: usize, pinned: &[usize]) {
        self.round.clear();
        self.round.extend(0..self.entries.len());
        self.cursor = selected;
        if self.shuffled {
            self.round.swap(0, selected);
            fastrand::shuffle(&mut self.round[1..]);
            self.cursor = 0;
        }
        if !pinned.is_empty() {
            // Reinsert all priority picks in one pass, even when a sort
            // moved one of them before the current entry.
            let mut priority = vec![false; self.entries.len()];
            for &index in pinned {
                priority[index] = true;
            }
            self.round.retain(|&index| !priority[index]);
            self.cursor = self.round.iter().position(|&i| i == selected).unwrap();
            self.round
                .splice(self.cursor + 1..self.cursor + 1, pinned.iter().copied());
        }
        self.pinned = pinned.len();
        self.previous_round.clear();
        self.next_round.clear();
        self.prepare_wrap();
    }

    fn rebuild_order(&mut self) {
        if let Some(selected) = self.selected() {
            let pinned = self.round[self.cursor + 1..][..self.pinned].to_vec();
            self.start_round(selected, &pinned);
        }
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffled != enabled {
            self.shuffled = enabled;
            self.rebuild_order();
        }
    }

    fn prepare_wrap(&mut self) {
        let n = self.entries.len();
        if n <= 1 || self.cursor + 1 != n || !self.next_round.is_empty() {
            return;
        }
        self.next_round.extend(0..n);
        if self.shuffled {
            fastrand::shuffle(&mut self.next_round);
        }
        if self.next_round.first() == self.round.last() {
            // Also applies when a priority pick changed the last item of a
            // sequential round. Never play the same item twice at a boundary.
            let other = if self.shuffled {
                fastrand::usize(1..n)
            } else {
                1
            };
            self.next_round.swap(0, other);
        }
    }

    /// Preserve the input order and the desktop's ASCII-insensitive file keys.
    pub fn append_local(&mut self, paths: Vec<String>) -> bool {
        let mut seen: HashSet<_> = self
            .entries
            .iter()
            .filter(|item| !item.network)
            .map(|item| item.source.to_ascii_lowercase())
            .collect();
        let before = self.entries.len();
        self.entries.extend(
            paths
                .into_iter()
                .filter(|path| seen.insert(path.to_ascii_lowercase()))
                .map(Media::local),
        );
        let n = self.entries.len();
        if n == before {
            return false;
        }
        self.ids.extend(allocate_ids(n - before));
        if self.selected().is_some() {
            self.previous_round.clear();
            self.next_round.clear();
            let start = self.cursor + 1 + self.pinned;
            if self.shuffled && start < before {
                // Merge into unplayed slots in linear time. Preserve the old
                // upcoming order and never move the user's pinned choices.
                let old = self.round.split_off(start);
                let mut added: Vec<_> = (before..n).collect();
                fastrand::shuffle(&mut added);
                let mut remaining = old.into_iter();
                while remaining.len() != 0 && !added.is_empty() {
                    if fastrand::usize(0..remaining.len() + added.len()) < added.len() {
                        self.round.push(added.pop().unwrap());
                    } else {
                        self.round.push(remaining.next().unwrap());
                    }
                }
                self.round.extend(remaining);
                self.round.extend(added);
            } else {
                self.round.extend(before..n);
                if self.shuffled {
                    fastrand::shuffle(&mut self.round[start..]);
                }
            }
        }
        true
    }

    pub fn previous(&self, repeat: Repeat) -> Option<usize> {
        if let Some(i) = self.cursor.checked_sub(1) {
            return self.round.get(i).copied();
        }
        if self.round.len() <= 1 || !matches!(repeat, Repeat::All) {
            return None;
        }
        let previous = self.previous_round.last().copied().or_else(|| {
            // Before the first shuffle selection there is no actual history.
            (!self.shuffled).then(|| self.round.len() - 1)
        });
        previous.filter(|&index| self.selected() != Some(index))
    }

    pub fn upcoming(&self, repeat: Repeat) -> &[usize] {
        let remaining = self.round.get(self.cursor + 1..).unwrap_or_default();
        if remaining.is_empty() && matches!(repeat, Repeat::All) {
            &self.next_round
        } else {
            remaining
        }
    }

    pub fn next(&self, repeat: Repeat) -> Option<usize> {
        self.upcoming(repeat).first().copied()
    }

    /// Advance only after loading next() succeeded.
    pub fn advance(&mut self, repeat: Repeat) {
        if self.next(repeat).is_none() {
            return;
        }
        if self.cursor + 1 == self.round.len() {
            self.previous_round =
                std::mem::replace(&mut self.round, std::mem::take(&mut self.next_round));
            self.cursor = 0;
        } else {
            self.cursor += 1;
        }
        self.pinned = self.pinned.saturating_sub(1);
        self.prepare_wrap();
    }

    /// Go back only after loading previous() succeeded.
    pub fn back(&mut self, repeat: Repeat) {
        if self.previous(repeat).is_none() {
            return;
        }
        if self.cursor > 0 {
            self.cursor -= 1;
            if self.pinned > 0 {
                self.pinned += 1;
            }
        } else {
            if self.previous_round.is_empty() {
                self.previous_round.extend(0..self.entries.len());
            }
            self.next_round =
                std::mem::replace(&mut self.round, std::mem::take(&mut self.previous_round));
            self.cursor = self.round.len() - 1;
            self.pinned = 0;
        }
    }

    /// Move one pick to the head without changing the physical playlist.
    pub fn play_next(&mut self, index: usize) -> bool {
        if self.selected() == Some(index) {
            return false;
        }
        let Some(at) = self.round.iter().position(|&i| i == index) else {
            return false;
        };
        if at < self.cursor {
            self.cursor -= 1;
        } else if at <= self.cursor + self.pinned {
            self.pinned -= 1;
        }
        self.round.remove(at);
        self.round.insert(self.cursor + 1, index);
        self.pinned += 1;
        if self.previous_round.last() == self.round.first() {
            self.previous_round.clear();
        }
        self.next_round.clear();
        true
    }

    /// New index -> old index. Validate the full permutation before touching
    /// entries. Moving a row never opens media or changes its opaque identity.
    pub fn apply_permutation(&mut self, indices: &[usize]) -> bool {
        let n = self.entries.len();
        if indices.len() != n {
            return false;
        }
        let mut inverse = vec![usize::MAX; n];
        for (to, &from) in indices.iter().enumerate() {
            if from >= n || inverse[from] != usize::MAX {
                return false;
            }
            inverse[from] = to;
        }
        if indices.iter().copied().eq(0..n) {
            return true;
        }
        for pos in self
            .round
            .iter_mut()
            .chain(&mut self.previous_round)
            .chain(&mut self.next_round)
        {
            *pos = inverse[*pos];
        }
        // Move media in place without duplicating long filenames and paths.
        let mut swaps = inverse;
        for i in 0..n {
            while swaps[i] != i {
                let j = swaps[i];
                self.entries.swap(i, j);
                self.ids.swap(i, j);
                swaps.swap(i, j);
            }
        }
        if !self.shuffled {
            self.rebuild_order();
        }
        true
    }

    /// Gather the selected rows in physical order. Drop before an earlier
    /// target or after a later one, just like moving the first row alone.
    pub fn move_items(&mut self, ids: &[u64], target: u64) -> bool {
        if ids.is_empty() || ids.contains(&target) {
            return false;
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let Some(at) = self.ids.iter().position(|&id| id == target) else {
            return false;
        };
        let after = self.ids[..at].iter().any(|id| selected.contains(id));
        self.move_selected(selected, at + usize::from(after), None)
    }

    /// Insert at a gap in the original, visible order, preserving the order
    /// of non-contiguous selections. Up Next edits only the pending picks;
    /// they must not rewrite the playlist or the actual playback history.
    pub fn move_to_gap(&mut self, ids: &[u64], gap: usize, upcoming: Option<Repeat>) -> bool {
        self.move_selected(ids.iter().copied().collect(), gap, upcoming)
    }

    fn move_selected(
        &mut self,
        selected: HashSet<u64>,
        gap: usize,
        upcoming: Option<Repeat>,
    ) -> bool {
        let mut order: Vec<_> = match upcoming {
            Some(repeat) => self.upcoming(repeat).to_vec(),
            None => (0..self.entries.len()).collect(),
        };
        if selected.is_empty() || gap > order.len() {
            return false;
        }
        let mut picked = Vec::with_capacity(selected.len());
        let mut insert = gap;
        let mut index = 0;
        order.retain(|&i| {
            let take = selected.contains(&self.ids[i]);
            if take {
                picked.push(i);
                insert -= usize::from(index < gap);
            }
            index += 1;
            !take
        });
        if picked.is_empty() || (upcoming.is_some() && picked.len() != selected.len()) {
            return false;
        }
        order.splice(insert..insert, picked);
        let Some(repeat) = upcoming else {
            return !order.iter().copied().eq(0..order.len()) && self.apply_permutation(&order);
        };
        let Some(last) = self
            .upcoming(repeat)
            .iter()
            .zip(&order)
            .rposition(|(a, b)| a != b)
        else {
            return false;
        };
        if self.cursor + 1 == self.round.len() {
            // Preserve the no-consecutive-duplicate rule at a repeat boundary.
            if order.first() == self.round.last() {
                return false;
            }
            self.next_round = order;
        } else {
            self.round[self.cursor + 1..].copy_from_slice(&order);
            self.pinned = self.pinned.max(last + 1);
            if self.round.last() == self.next_round.first() {
                self.next_round.clear();
            }
        }
        true
    }

    /// Removing the active item requires an explicit playback decision.
    pub fn remove(&mut self, index: usize) -> bool {
        let Some(&id) = self.ids.get(index) else {
            return false;
        };
        self.selected() != Some(index) && self.remove_items(&[id])
    }

    /// The desktop prepares the replacement before committing an edit. Use
    /// the physical playlist order, not the order of the current shuffle.
    pub fn first_remaining(&self, ids: &[u64]) -> Option<&Media> {
        let removed: HashSet<_> = ids.iter().copied().collect();
        self.ids
            .iter()
            .position(|id| !removed.contains(id))
            .map(|i| &self.entries[i])
    }

    /// Remove the entire selection. When it contains the playing entry,
    /// restart the round at the first remaining row. Otherwise preserve all
    /// three rounds, history and priority picks without reopening playback.
    /// IDs from a replaced queue are harmless, even if the lengths match.
    pub fn remove_items(&mut self, ids: &[u64]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let removed: HashSet<_> = ids.iter().copied().collect();
        let current = self.selected();
        let mut remap = vec![usize::MAX; self.entries.len()];
        let mut kept = 0;
        for (old, new) in remap.iter_mut().enumerate() {
            if !removed.contains(&self.ids[old]) {
                if old != kept {
                    self.entries.swap(old, kept);
                    self.ids.swap(old, kept);
                }
                *new = kept;
                kept += 1;
            }
        }
        if kept == self.entries.len() {
            return false;
        }
        self.entries.truncate(kept);
        self.ids.truncate(kept);
        if current.is_some_and(|i| remap[i] == usize::MAX) {
            if kept == 0 {
                *self = Self {
                    shuffled: self.shuffled,
                    ..Self::default()
                };
            } else {
                self.start_round(0, &[]);
            }
            return true;
        }
        if current.is_some() {
            let survivors =
                |items: &[usize]| items.iter().filter(|&&i| remap[i] != usize::MAX).count();
            self.pinned = survivors(&self.round[self.cursor + 1..][..self.pinned]);
            self.cursor = survivors(&self.round[..self.cursor]);
        }
        for order in [
            &mut self.round,
            &mut self.previous_round,
            &mut self.next_round,
        ] {
            order.retain_mut(|i| {
                *i = remap[*i];
                *i != usize::MAX
            });
        }
        if self.next_round.first() == self.round.last() || self.round.len() <= 1 {
            self.next_round.clear();
        }
        if self.previous_round.last() == self.round.first() || self.round.len() <= 1 {
            self.previous_round.clear();
        }
        self.prepare_wrap();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(len: usize) -> PlaybackQueue {
        let mut q =
            PlaybackQueue::new((0..len).map(|i| Media::local(format!("{i}.mp4"))).collect());
        q.select(0);
        q
    }

    #[test]
    fn shuffled_rounds_visit_every_item_once_and_back_retraces_actual_picks() {
        for n in [2, 3, 21] {
            let mut q = playlist(n);
            q.set_shuffle(true);
            assert_eq!(q.previous(Repeat::All), None);
            for _ in 0..8 {
                let mut seen = HashSet::new();
                for _ in 1..n {
                    let current = q.selected().unwrap();
                    assert!(seen.insert(current));
                    let planned = q.next(Repeat::Through);
                    assert_eq!(planned, q.next(Repeat::One));
                    assert_eq!(planned, q.next(Repeat::Off));
                    q.advance(Repeat::Through);
                    assert_eq!(q.selected(), planned);
                    assert_eq!(q.previous(Repeat::Through), Some(current));
                }
                let last = q.selected().unwrap();
                assert!(seen.insert(last));
                assert_eq!(seen.len(), n);
                assert_eq!(q.next(Repeat::Through), None);
                let wrap = q.upcoming(Repeat::All).to_vec();
                assert_ne!(last, wrap[0]);
                q.advance(Repeat::All);
                assert_eq!(q.selected(), Some(wrap[0]));
                q.back(Repeat::All);
                assert_eq!(q.selected(), Some(last));
                assert_eq!(q.upcoming(Repeat::All), wrap);
                q.advance(Repeat::All);
                assert_eq!(q.upcoming(Repeat::All), &wrap[1..]);
            }
        }
    }

    #[test]
    fn priority_survives_toggles_insertions_and_sorts_without_a_reload() {
        let mut q = playlist(6);
        q.select(2);
        let ids = q.ids().to_vec();
        assert!(!q.play_next(2));
        assert!(!q.play_next(99));
        assert!(q.play_next(1));
        assert!(q.play_next(5));
        assert_eq!(q.upcoming(Repeat::Through), [5, 1, 3, 4]);
        q.set_shuffle(true);
        let upcoming = q.upcoming(Repeat::Through).to_vec();
        assert_eq!(&upcoming[..2], &[5, 1]);
        q.append_local(vec!["extra.mp4".into(), "extra2.mp4".into()]);
        assert_eq!(
            q.upcoming(Repeat::Through)
                .iter()
                .copied()
                .filter(|&i| i < 6)
                .collect::<Vec<_>>(),
            upcoming
        );
        let before = q
            .upcoming(Repeat::Through)
            .iter()
            .map(|&i| q.ids()[i])
            .collect::<Vec<_>>();
        assert!(q.apply_permutation(&[1, 3, 5, 0, 4, 2, 7, 6]));
        assert_eq!(q.selected(), Some(5));
        assert_eq!(q.ids()[5], ids[2]);
        assert_eq!(q.entries()[5].name, "2.mp4");
        assert_eq!(
            q.upcoming(Repeat::Through)
                .iter()
                .map(|&i| q.ids()[i])
                .collect::<Vec<_>>(),
            before
        );
        q.set_shuffle(false);
        assert_eq!(q.upcoming(Repeat::Through), [2, 0, 6, 7]);
        assert!(q.remove(2));
        assert_eq!(q.upcoming(Repeat::Through), [0, 5, 6]);
        assert_eq!(q.ids()[q.selected().unwrap()], ids[2]);
        q.advance(Repeat::One);
        assert_eq!(q.ids()[q.selected().unwrap()], ids[1]);
        q.back(Repeat::One);
        assert_eq!(q.ids()[q.selected().unwrap()], ids[2]);
    }

    #[test]
    fn ids_distinguish_duplicate_entries_and_malformed_edits_do_not_mutate() {
        let mut q = PlaybackQueue::new(vec![Media::local("same.mp4".into()); 2]);
        q.select(0);
        let ids = q.ids().to_vec();
        assert_ne!(ids[0], ids[1]);
        assert!(!q.apply_permutation(&[0, 0]));
        assert!(!q.apply_permutation(&[1]));
        assert!(!q.apply_permutation(&[2, 0]));
        assert!(!q.remove(0));
        assert!(!q.remove(2));
        assert_eq!(q.ids(), ids);
        assert!(q.apply_permutation(&[1, 0]));
        assert_eq!(q.ids(), [ids[1], ids[0]]);
        assert_ne!(q.ids(), playlist(2).ids());
    }

    #[test]
    fn bulk_moves_preserve_physical_order_and_playing_identity() {
        let mut q = playlist(7);
        q.select(1);
        let ids = q.ids().to_vec();
        let picks = [ids[3], ids[1], ids[3], 0];
        assert!(!q.move_items(&picks, ids[3]));
        assert!(!q.move_items(&picks, 0));
        assert!(!q.move_items(&[0], ids[1]));
        assert_eq!(q.ids(), ids);
        assert!(q.move_items(&picks, ids[5]));
        assert_eq!(q.ids(), [0, 2, 4, 5, 1, 3, 6].map(|i| ids[i]));
        assert_eq!(q.selected(), Some(4));
        assert!(q.move_items(&picks, ids[0]));
        assert_eq!(q.ids(), [1, 3, 0, 2, 4, 5, 6].map(|i| ids[i]));
        assert_eq!(q.selected(), Some(0));
        assert_eq!(q.entries()[0].name, "1.mp4");
    }

    #[test]
    fn bulk_removal_remaps_history_priority_and_upcoming_rows() {
        let mut q = playlist(8);
        q.select(2);
        let ids = q.ids().to_vec();
        assert!(q.play_next(6));
        assert!(q.play_next(4));
        assert!(q.remove_items(&[ids[0], ids[4], ids[7], ids[7], 0]));
        assert_eq!(q.ids(), [1, 2, 3, 5, 6].map(|i| ids[i]));
        assert_eq!(q.previous(Repeat::Through), Some(0));
        assert_eq!(q.selected(), Some(1));
        assert_eq!(q.upcoming(Repeat::Through), [4, 2, 3]);
        q.set_shuffle(true);
        assert_eq!(q.next(Repeat::Through), Some(4));
        assert!(q.remove_items(&ids));
        assert!(q.ids().is_empty());
        assert!(q.entries().is_empty());
        assert_eq!(q.selected(), None);
        assert_eq!(q.next(Repeat::All), None);
        assert!(!q.remove_items(&ids));
    }

    #[test]
    fn drops_use_original_gaps_and_up_next_keeps_history_and_physical_order() {
        let mut q = playlist(6);
        q.select(1);
        let ids = q.ids().to_vec();
        let next = Some(Repeat::Through);
        assert!(q.move_to_gap(&[ids[5], ids[3]], 0, next));
        assert_eq!(q.upcoming(Repeat::Through), [3, 5, 2, 4]);
        assert_eq!(q.ids(), ids);
        assert_eq!(q.previous(Repeat::Through), Some(0));
        assert_eq!(q.selected(), Some(1));
        assert!(!q.move_to_gap(&[ids[3], ids[5]], 1, next));
        assert!(!q.move_to_gap(&[ids[3], ids[0]], 4, next));
        assert!(!q.move_to_gap(&[ids[3]], 5, next));
        assert!(q.move_to_gap(&[ids[0], ids[3]], 6, None));
        assert_eq!(q.ids(), [1, 2, 4, 5, 0, 3].map(|i| ids[i]));
        assert_eq!(q.selected(), Some(0));
        assert_eq!(q.upcoming(Repeat::Through), [5, 3, 1, 2, 4]);
        assert!(q.move_to_gap(&[ids[2]], 0, None));
        assert_eq!(q.ids(), [2, 1, 4, 5, 0, 3].map(|i| ids[i]));
        assert_eq!(q.selected(), Some(1));
        assert!(!q.move_to_gap(&[ids[2]], 1, None));
    }

    #[test]
    fn up_next_can_edit_a_wrapped_round_without_repeating_current() {
        let mut q = playlist(4);
        q.select(3);
        let ids = q.ids().to_vec();
        assert!(!q.move_to_gap(&[ids[3]], 0, Some(Repeat::All)));
        assert!(q.move_to_gap(&[ids[1]], 0, Some(Repeat::All)));
        assert_eq!(q.upcoming(Repeat::All), [1, 0, 2, 3]);
        q.advance(Repeat::All);
        assert_eq!(q.selected(), Some(1));
        assert_eq!(q.previous(Repeat::All), Some(3));
    }

    #[test]
    fn removing_current_restarts_the_round_at_first_survivor_even_in_shuffle() {
        for shuffle in [false, true] {
            let mut q = playlist(6);
            q.set_shuffle(shuffle);
            q.select(3);
            q.play_next(5);
            let ids = q.ids().to_vec();
            let removed = [ids[0], ids[2], ids[3], ids[4], ids[3]];
            assert_eq!(q.first_remaining(&removed).unwrap().name, "1.mp4");
            assert!(q.remove_items(&removed));
            assert_eq!(q.ids(), [ids[1], ids[5]]);
            assert_eq!(q.selected(), Some(0));
            assert_eq!(q.upcoming(Repeat::Through), [1]);
            assert_eq!(q.previous(Repeat::Through), None);
            assert!(q.first_remaining(&ids).is_none());
            assert!(q.remove_items(&ids));
            assert!(q.upcoming(Repeat::All).is_empty());
            q.append_local(vec!["new.mp4".into()]);
            assert_eq!(q.selected(), None);
            assert_eq!(q.shuffled, shuffle);
        }
    }

    #[test]
    fn mixed_edits_keep_every_round_valid() {
        let mut rng = fastrand::Rng::with_seed(42);
        let mut q = playlist(24);
        for step in 0..2500 {
            let n = q.entries().len();
            let i = rng.usize(0..n);
            match rng.u8(0..11) {
                0 => q.select(i),
                1 => {
                    q.play_next(i);
                }
                2 => q.set_shuffle(!q.shuffled),
                3 => {
                    q.remove(i);
                }
                4 => {
                    q.append_local(vec![format!("added-{step}.mp4")]);
                }
                5 => {
                    let mut order: Vec<_> = (0..n).collect();
                    rng.shuffle(&mut order);
                    assert!(q.apply_permutation(&order));
                }
                6 => q.back(Repeat::All),
                7 => {
                    let ids = [q.ids()[i], q.ids()[rng.usize(0..n)]];
                    q.move_items(&ids, q.ids()[rng.usize(0..n)]);
                }
                8 if n > 4 => {
                    let ids = [q.ids()[i], q.ids()[rng.usize(0..n)]];
                    q.remove_items(&ids);
                }
                _ => q.advance(Repeat::All),
            }
            let n = q.entries().len();
            assert_eq!(q.ids().len(), n);
            assert_eq!(q.round.len(), n);
            assert!(q.cursor + q.pinned < n);
            for route in [&q.round, &q.previous_round, &q.next_round] {
                if !route.is_empty() {
                    let mut sorted = route.clone();
                    sorted.sort_unstable();
                    assert!(sorted.iter().copied().eq(0..n));
                }
            }
            assert!(q.selected().is_some());
            assert_ne!(q.previous(Repeat::All), q.selected());
            assert_ne!(q.next(Repeat::All), q.selected());
            assert_eq!(q.next(Repeat::All).is_some(), n > 1);
        }
    }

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
