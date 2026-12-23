//! Which row of a list is selected, and which rows of it show.

use std::ops::Range;

#[derive(Clone, Debug, Default)]
pub struct ListState {
    pub selected: usize,
    /// The first row that shows.
    top: usize,
    /// The selected row is to show the next time the list is drawn.
    reveal: bool,
}

impl ListState {
    /// Select `row` and have it show.
    pub fn select(&mut self, row: usize) {
        self.selected = row;
        self.reveal = true;
    }

    /// Select the row `by` rows down (up when negative), staying among `len`.
    pub fn move_by(&mut self, by: isize, len: usize) {
        self.select(self.selected.saturating_add_signed(by).min(len.saturating_sub(1)));
    }

    /// Scroll `by` rows down (up when negative), leaving the selection.
    pub fn scroll(&mut self, by: isize) {
        self.top = self.top.saturating_add_signed(by);
        self.reveal = false;
    }

    /// The rows of `len` that show in `height`.
    pub fn visible(&mut self, len: usize, height: u16) -> Range<usize> {
        let height = usize::from(height);
        self.selected = self.selected.min(len.saturating_sub(1));
        if height > 0 && std::mem::take(&mut self.reveal) {
            self.top = self.top.clamp((self.selected + 1).saturating_sub(height), self.selected);
        }
        self.top = self.top.min(len.saturating_sub(height));
        self.top..len.min(self.top + height)
    }
}

#[cfg(test)]
mod tests {
    use super::ListState;

    #[test]
    fn a_selection_shows_until_the_list_is_scrolled() {
        let mut list = ListState::default();
        list.move_by(12, 20);
        assert_eq!(list.visible(20, 5), 8..13);
        list.scroll(-20);
        assert_eq!((list.visible(20, 5), list.selected), (0..5, 12));
        list.move_by(1, 20);
        assert_eq!(list.visible(20, 5), 9..14);
    }

    #[test]
    fn a_selection_waits_for_room_to_show() {
        let mut list = ListState::default();
        list.select(3);
        assert_eq!(list.visible(5, 0), 0..0);
        assert_eq!(list.visible(5, 2), 2..4);
    }

    #[test]
    fn a_list_that_shrank_shows_its_end() {
        let mut list = ListState::default();
        list.select(19);
        assert_eq!(list.visible(20, 5), 15..20);
        assert_eq!((list.visible(3, 5), list.selected), (0..3, 2));
    }
}
