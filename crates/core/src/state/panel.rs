//! The panels of the window, and how the keyboard goes from one to another: the same in
//! every UI.

use super::WindowState;

/// A part of the window that can have the keyboard, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    Lead,
    Projects,
    Chat,
    Editor,
    /// The terminals and the Debug tab, under the editor.
    Bottom,
    /// Explorer, Search and Changes.
    Right,
}

/// Towards which panel the keyboard moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Down, Side::Up, Side::Right];

    /// The letter that, with Alt, moves there: vi's.
    pub fn letter(self) -> char {
        match self {
            Side::Left => 'h',
            Side::Down => 'j',
            Side::Up => 'k',
            Side::Right => 'l',
        }
    }

    /// The side that `letter` moves to.
    pub fn with_letter(letter: char) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.letter() == letter)
    }
}

impl Panel {
    pub const ALL: [Panel; 6] = [Panel::Lead, Panel::Projects, Panel::Chat, Panel::Editor, Panel::Bottom, Panel::Right];

    /// The letter that, with Alt, goes to it.
    pub fn letter(self) -> char {
        match self {
            Panel::Lead => 'm',
            Panel::Projects => 'p',
            Panel::Chat => 'c',
            Panel::Editor => 'e',
            Panel::Bottom => 't',
            Panel::Right => 'r',
        }
    }

    /// The panel that `letter` goes to.
    pub fn with_letter(letter: char) -> Option<Self> {
        Self::ALL.into_iter().find(|panel| panel.letter() == letter)
    }

    /// Whether `window` shows it; the bottom panel is up to the project shown.
    pub fn is_visible(self, window: &WindowState) -> bool {
        match self {
            Panel::Lead => window.lead_panel_visible(),
            Panel::Projects => window.projects_panel_visible(),
            Panel::Chat => window.chat_shown,
            Panel::Editor | Panel::Bottom => window.editor_area_visible(),
            Panel::Right => window.right_panel_visible(),
        }
    }

    /// The panels `window` shows, in their order; `bottom` says whether the project shown
    /// shows its bottom panel.
    pub fn visible(window: &WindowState, bottom: bool) -> Vec<Panel> {
        Self::ALL.into_iter().filter(|panel| panel.is_visible(window) && (*panel != Panel::Bottom || bottom)).collect()
    }

    /// The one of the panels `shown` on that `side` of it. The editor and the bottom panel
    /// under it are beside the same ones.
    pub fn beside(self, side: Side, shown: &[Panel]) -> Option<Panel> {
        let next = match (side, self) {
            (Side::Up, Panel::Bottom) => Some(Panel::Editor),
            (Side::Down, Panel::Editor) => Some(Panel::Bottom),
            (Side::Up | Side::Down, _) => None,
            (Side::Left | Side::Right, _) => {
                let from = match self {
                    Panel::Bottom => Panel::Editor,
                    other => other,
                };
                let across: Vec<Panel> = shown.iter().copied().filter(|panel| *panel != Panel::Bottom).collect();
                let at = across.iter().position(|panel| *panel == from).unwrap_or_default();
                let next = match side {
                    Side::Left => at.checked_sub(1),
                    _ => Some(at + 1),
                };
                next.and_then(|next| across.get(next).copied())
            }
        };
        next.filter(|panel| shown.contains(panel))
    }

    /// The panels, of those `shown`, on the two sides of the edge that moves when the user
    /// resizes this one towards `side`: the edge after it, else the one before it.
    pub fn edge(self, side: Side, shown: &[Panel]) -> Option<(Panel, Panel)> {
        if matches!(side, Side::Up | Side::Down) {
            let (over, under) = (Panel::Editor, Panel::Bottom);
            return ([over, under].contains(&self) && shown.contains(&over) && shown.contains(&under)).then_some((over, under));
        }
        let across = match self {
            Panel::Bottom => Panel::Editor,
            other => other,
        };
        let after = across.beside(Side::Right, shown).map(|next| (across, next));
        after.or_else(|| across.beside(Side::Left, shown).map(|previous| (previous, across)))
    }

    /// The one of the panels `shown` that gets the keyboard once this one, which had it, is
    /// hidden.
    pub fn after_hidden(self, shown: &[Panel]) -> Option<Panel> {
        match self {
            Panel::Bottom if shown.contains(&Panel::Editor) => Some(Panel::Editor),
            _ => shown.first().copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_letter_does_two_things() {
        assert!(Side::ALL.iter().all(|side| Panel::with_letter(side.letter()).is_none()));
        assert!(Panel::ALL.iter().all(|panel| Panel::with_letter(panel.letter()) == Some(*panel)));
    }

    #[test]
    fn the_edge_after_a_panel_moves_else_the_one_before_it() {
        let shown = [Panel::Projects, Panel::Chat, Panel::Editor, Panel::Bottom, Panel::Right];
        for side in [Side::Left, Side::Right] {
            assert_eq!(Panel::Projects.edge(side, &shown), Some((Panel::Projects, Panel::Chat)));
            assert_eq!(Panel::Bottom.edge(side, &shown), Some((Panel::Editor, Panel::Right)));
            assert_eq!(Panel::Right.edge(side, &shown), Some((Panel::Editor, Panel::Right)));
            assert_eq!(Panel::Projects.edge(side, &[Panel::Projects]), None);
        }
        assert_eq!(Panel::Editor.edge(Side::Up, &shown), Some((Panel::Editor, Panel::Bottom)));
        assert_eq!(Panel::Editor.edge(Side::Up, &[Panel::Editor]), None);
        assert_eq!(Panel::Chat.edge(Side::Down, &shown), None);
    }

    #[test]
    fn the_keyboard_moves_among_the_panels_shown() {
        let window = WindowState { chat_shown: true, lead_hidden: true, ..WindowState::default() };
        let shown = Panel::visible(&window, true);
        assert_eq!(Panel::Projects.beside(Side::Left, &shown), None);
        assert_eq!(Panel::Projects.beside(Side::Right, &shown), Some(Panel::Chat));
        assert_eq!(Panel::Bottom.beside(Side::Right, &shown), Some(Panel::Right));
        assert_eq!(Panel::Right.beside(Side::Left, &shown), Some(Panel::Editor));
        assert_eq!(Panel::Editor.beside(Side::Down, &shown), Some(Panel::Bottom));
        assert_eq!(Panel::Editor.beside(Side::Down, &Panel::visible(&window, false)), None);
    }

    #[test]
    fn hiding_the_terminals_goes_to_the_editor() {
        let shown = Panel::visible(&WindowState::default(), false);
        assert_eq!(Panel::Bottom.after_hidden(&shown), Some(Panel::Editor));
        assert_eq!(Panel::Chat.after_hidden(&shown), Some(Panel::Lead));
    }
}
