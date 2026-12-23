//! What is where on the screen: drawing something the pointer can act on says so here,
//! and a click looks it up.

use ratatui::layout::{Position, Rect};

/// A place drawn; `T` says what its clicks do.
struct Hit<T> {
    area: Rect,
    /// What the left button does.
    target: T,
    /// What the right button does.
    menu: Option<T>,
}

/// The places drawn.
pub struct Hits<T> {
    /// The ones over others last.
    drawn: Vec<Hit<T>>,
    /// Where the row selected with the keyboard is, when one is drawn.
    selected: Option<Position>,
}

impl<T> Default for Hits<T> {
    fn default() -> Self {
        Self { drawn: Vec::new(), selected: None }
    }
}

impl<T: Clone> Hits<T> {
    pub fn clear(&mut self) {
        self.drawn.clear();
        self.selected = None;
    }

    pub fn add(&mut self, area: Rect, target: impl Into<T>) {
        self.drawn.push(Hit { area, target: target.into(), menu: None });
    }

    /// A place whose right button does `menu`.
    pub fn add_with_menu(&mut self, area: Rect, target: impl Into<T>, menu: impl Into<T>) {
        self.drawn.push(Hit { area, target: target.into(), menu: Some(menu.into()) });
    }

    /// The row in `area` is the one selected with the keyboard.
    pub fn select(&mut self, area: Rect) {
        self.selected = Some(area.as_position());
    }

    /// What the right button does on the row selected with the keyboard.
    pub fn selected_menu(&self) -> Option<T> {
        self.selected.and_then(|position| self.menu(position))
    }

    /// Where to click for each target that `counts`, unless something else is drawn there.
    pub fn places(&self, counts: impl Fn(&T) -> bool) -> Vec<Position> {
        let is_on_top = |hit: &&Hit<T>| self.at(hit.area.as_position()).is_some_and(|top| std::ptr::eq(top, *hit));
        self.drawn.iter().filter(|hit| counts(&hit.target)).filter(is_on_top).map(|hit| hit.area.as_position()).collect()
    }

    fn at(&self, position: Position) -> Option<&Hit<T>> {
        self.drawn.iter().rev().find(|hit| hit.area.contains(position))
    }

    /// What the left button does at `position`, and where that place is.
    pub fn target(&self, position: Position) -> Option<(T, Rect)> {
        self.at(position).map(|hit| (hit.target.clone(), hit.area))
    }

    /// What the right button does at `position`.
    pub fn menu(&self, position: Position) -> Option<T> {
        self.at(position).and_then(|hit| hit.menu.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_drawn_last_is_clicked_first() {
        let mut hits = Hits::<&str>::default();
        hits.add(Rect::new(0, 0, 10, 10), "panel");
        hits.add_with_menu(Rect::new(2, 2, 3, 1), "button", "menu");
        assert_eq!(hits.target(Position::new(3, 2)), Some(("button", Rect::new(2, 2, 3, 1))));
        assert_eq!(hits.target(Position::new(3, 3)).map(|(target, _)| target), Some("panel"));
        assert_eq!((hits.menu(Position::new(4, 2)), hits.menu(Position::new(0, 0))), (Some("menu"), None));
    }

    #[test]
    fn the_row_selected_has_the_menu_of_the_right_button() {
        let mut hits = Hits::<&str>::default();
        let row = Rect::new(0, 1, 10, 1);
        hits.add_with_menu(row, "row", "menu");
        assert_eq!(hits.selected_menu(), None);
        hits.select(row);
        assert_eq!(hits.selected_menu(), Some("menu"));
    }

    #[test]
    fn what_is_covered_is_no_place_to_click() {
        let mut hits = Hits::<&str>::default();
        hits.add(Rect::new(0, 0, 4, 1), "covered");
        hits.add(Rect::new(0, 0, 10, 2), "menu");
        hits.add(Rect::new(1, 1, 3, 1), "choice");
        assert_eq!(hits.places(|_| true), [Position::new(0, 0), Position::new(1, 1)]);
        assert_eq!(hits.places(|target| *target == "choice"), [Position::new(1, 1)]);
    }
}
