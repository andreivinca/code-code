//! The model behind a strip of tabs: items in order, one of them shown.
//! The document tabs and the terminal tabs are both one of these.

use std::ops::{Index, IndexMut};

use serde::{Deserialize, Serialize};

/// Items shown as tabs, in order, with at most one of them active.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabList<T> {
    items: Vec<T>,
    active: Option<usize>,
}

impl<T> Default for TabList<T> {
    fn default() -> Self {
        Self { items: Vec::new(), active: None }
    }
}

impl<T> TabList<T> {
    pub fn into_items(self) -> std::vec::IntoIter<T> {
        self.items.into_iter()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        self.items.iter_mut()
    }

    pub fn get(&self, ix: usize) -> Option<&T> {
        self.items.get(ix)
    }

    pub(crate) fn get_mut(&mut self, ix: usize) -> Option<&mut T> {
        self.items.get_mut(ix)
    }

    pub fn position(&self, predicate: impl FnMut(&T) -> bool) -> Option<usize> {
        self.items.iter().position(predicate)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&T> {
        self.active.and_then(|ix| self.items.get(ix))
    }

    /// The same tabs, each made into what `f` makes of it, the same one active.
    pub fn map<U>(&self, f: impl FnMut(&T) -> U) -> TabList<U> {
        TabList { items: self.items.iter().map(f).collect(), active: self.active }
    }

    /// Show the tab at `ix`; an index past the end is ignored.
    pub fn activate(&mut self, ix: usize) {
        if ix < self.items.len() {
            self.active = Some(ix);
        }
    }

    /// Add a tab at the end and return its index. It does not become active.
    pub(crate) fn push(&mut self, item: T) -> usize {
        self.items.push(item);
        self.items.len() - 1
    }

    /// Take the tab at `ix` out. When it was the active one, its right neighbour
    /// (or the new last tab) becomes active.
    pub fn remove(&mut self, ix: usize) -> Option<T> {
        if ix >= self.items.len() {
            return None;
        }
        let item = self.items.remove(ix);
        self.active = match self.active {
            _ if self.items.is_empty() => None,
            Some(active) if active > ix => Some(active - 1),
            Some(active) if active == ix => Some(ix.min(self.items.len() - 1)),
            other => other,
        };
        Some(item)
    }
}

impl<T> TabList<T> {
    /// Move the tab at `from` to `to`, the tabs between shifting over; the same tab
    /// stays active. An index past the end is ignored.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() {
            return;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.active = self.active.map(|active| match active {
            _ if active == from => to,
            _ if from < active && active <= to => active - 1,
            _ if to <= active && active < from => active + 1,
            _ => active,
        });
    }
}

impl<T> Index<usize> for TabList<T> {
    type Output = T;

    fn index(&self, ix: usize) -> &T {
        &self.items[ix]
    }
}

impl<T> IndexMut<usize> for TabList<T> {
    fn index_mut(&mut self, ix: usize) -> &mut T {
        &mut self.items[ix]
    }
}

#[cfg(test)]
mod tests {
    use super::TabList;

    fn tabs(count: usize, active: usize) -> TabList<usize> {
        let mut tabs = TabList::default();
        for item in 0..count {
            tabs.push(item);
        }
        tabs.activate(active);
        tabs
    }

    #[test]
    fn pushing_keeps_the_active_tab() {
        let mut tabs = tabs(2, 0);
        assert_eq!(tabs.push(7), 2);
        assert_eq!(tabs.active(), Some(&0));
        tabs.activate(9);
        assert_eq!(tabs.active_index(), Some(0));
    }

    #[test]
    fn removing_the_active_tab_shows_its_right_neighbour() {
        let mut tabs = tabs(3, 1);
        assert_eq!(tabs.remove(1), Some(1));
        assert_eq!(tabs.active(), Some(&2));
    }

    #[test]
    fn removing_the_last_active_tab_shows_the_new_last() {
        let mut tabs = tabs(3, 2);
        tabs.remove(2);
        assert_eq!(tabs.active(), Some(&1));
    }

    #[test]
    fn removing_a_tab_before_the_active_one_keeps_it_active() {
        let mut tabs = tabs(3, 2);
        tabs.remove(0);
        assert_eq!(tabs.active(), Some(&2));
        assert_eq!(tabs.active_index(), Some(1));
    }

    #[test]
    fn a_moved_tab_takes_its_new_place_and_the_active_tab_stays_active() {
        let mut tabs = tabs(4, 2);
        tabs.move_item(0, 3);
        assert_eq!(tabs.iter().copied().collect::<Vec<_>>(), vec![1, 2, 3, 0]);
        assert_eq!(tabs.active(), Some(&2));
        tabs.move_item(3, 0);
        assert_eq!(tabs.iter().copied().collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        assert_eq!(tabs.active(), Some(&2));
        tabs.move_item(2, 0);
        assert_eq!(tabs.active_index(), Some(0));
        tabs.move_item(1, 9);
        assert_eq!(tabs.iter().copied().collect::<Vec<_>>(), vec![2, 0, 1, 3]);
    }

    #[test]
    fn removing_the_only_tab_leaves_none_active() {
        let mut tabs = tabs(1, 0);
        tabs.remove(0);
        assert!(tabs.is_empty());
        assert_eq!(tabs.active_index(), None);
        assert_eq!(tabs.remove(0), None);
    }
}
