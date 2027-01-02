//! A selection belongs to a single view. Its display order comes from that
//! view, independently of queue IDs, click order, and the active filters.
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub(super) struct MediaSelection<Id> {
    ids: BTreeSet<Id>,
    anchor: Option<Id>,
    focus: Option<Id>,
}

impl<Id: Copy + Ord> MediaSelection<Id> {
    pub(super) fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    pub(super) fn contains(&self, id: Id) -> bool {
        self.ids.contains(&id)
    }

    pub(super) fn focus(&self) -> Option<Id> {
        self.focus
    }

    pub(super) fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
        self.focus = None;
    }

    pub(super) fn select(&mut self, id: Id) {
        self.clear();
        self.toggle(id);
    }

    pub(super) fn toggle(&mut self, id: Id) {
        if !self.ids.remove(&id) {
            self.ids.insert(id);
        }
        self.anchor = Some(id);
        self.focus = Some(id);
    }

    pub(super) fn select_all(&mut self, ids: impl IntoIterator<Item = Id>) {
        self.clear();
        for id in ids {
            self.anchor.get_or_insert(id);
            self.focus = Some(id);
            self.ids.insert(id);
        }
    }

    pub(super) fn select_range(
        &mut self,
        anchor: Id,
        end: Id,
        visible: impl IntoIterator<Item = Id>,
    ) {
        self.anchor = Some(anchor);
        self.extend_to(end, visible, true);
    }

    /// Keep the anchor fixed while Shift moves the focus in either direction.
    pub(super) fn extend_to(
        &mut self,
        id: Id,
        visible: impl IntoIterator<Item = Id>,
        additive: bool,
    ) {
        let anchor = self.anchor.unwrap_or(id);
        let mut range = Vec::new();
        for item in visible {
            if range.is_empty() && item != anchor && item != id {
                continue;
            }
            range.push(item);
            if (item == anchor || item == id) && (range.len() > 1 || anchor == id) {
                break;
            }
        }
        if !range.contains(&id) {
            return;
        }
        if !additive {
            self.ids.clear();
        }
        if range.contains(&anchor) {
            self.ids.extend(range);
            self.anchor = Some(anchor);
        } else {
            self.ids.insert(id);
            self.anchor = Some(id);
        }
        self.focus = Some(id);
    }

    pub(super) fn ordered<'a>(
        &'a self,
        visible: impl IntoIterator<Item = Id> + 'a,
    ) -> impl Iterator<Item = Id> + 'a {
        visible.into_iter().filter(|&id| self.contains(id))
    }

    pub(super) fn retain_visible(&mut self, visible: impl IntoIterator<Item = Id>) {
        if self.is_empty() && self.focus.is_none() {
            return;
        }
        let visible = visible.into_iter().collect::<BTreeSet<_>>();
        self.ids.retain(|id| visible.contains(id));
        self.focus = self.focus.filter(|id| visible.contains(id));
        self.anchor = self.anchor.filter(|id| visible.contains(id)).or(self.focus);
    }

    /// The browser's incremental search replaces its index space on completion.
    pub(super) fn remap(&mut self, map: impl Fn(Id) -> Option<Id>) {
        self.ids = self.ids.iter().copied().filter_map(&map).collect();
        self.focus = self.focus.and_then(&map);
        self.anchor = self.anchor.and_then(map).or(self.focus);
    }
}

impl MediaSelection<usize> {
    /// In a browser listing, the IDs themselves are visible positions.
    pub(super) fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.ids.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::MediaSelection;

    #[test]
    fn range_follows_view_order_and_reverses_across_its_anchor() {
        let mut selection = MediaSelection::default();
        let order = [77, 3, 55, 28, 4];
        selection.select(55);
        selection.extend_to(4, order, false);
        assert_eq!(selection.ordered(order).collect::<Vec<_>>(), [55, 28, 4]);
        selection.extend_to(3, order, false);
        assert_eq!(selection.ordered(order).collect::<Vec<_>>(), [3, 55]);
        assert_eq!(selection.focus(), Some(3));
        selection.extend_to(55, order, false);
        assert_eq!(selection.ordered(order).collect::<Vec<_>>(), [55]);
    }

    #[test]
    fn toggles_and_additive_ranges_preserve_disjoint_selections() {
        let mut selection = MediaSelection::default();
        selection.toggle(5);
        selection.toggle(2);
        selection.extend_to(0, 0..6, true);
        assert_eq!(selection.ordered(0..6).collect::<Vec<_>>(), [0, 1, 2, 5]);
        selection.toggle(1);
        selection.retain_visible([0, 2]);
        assert_eq!(selection.len(), 2);
        assert_eq!(selection.focus(), None);
        selection.extend_to(2, [0, 2], false);
        assert_eq!(selection.ordered([0, 2]).collect::<Vec<_>>(), [2]);
        selection.clear();
        assert!(selection.is_empty());
        assert_eq!(selection.focus(), None);
    }

    #[test]
    fn select_all_and_sorted_search_preserve_focus_and_range_origin() {
        let mut selection = MediaSelection::default();
        selection.select_all([0usize, 2, 4]);
        selection.remap(|index| [Some(6), None, None, None, Some(1)][index]);
        assert_eq!(selection.indices().collect::<Vec<_>>(), [1, 6]);
        assert_eq!(selection.focus(), Some(1));
        selection.extend_to(5, 0..7, false);
        assert_eq!(selection.indices().collect::<Vec<_>>(), [5, 6]);
    }
}
