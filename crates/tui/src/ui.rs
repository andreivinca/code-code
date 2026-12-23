//! The widgets of `code-code-tui-kit`, for what the window's clicks do.

use code_code_core::events::TerminalId;

pub use code_code_tui_kit::{ListState, TextField, text};

use crate::app::Action;
use crate::layout::{Panel, Splitter};

pub type Hits = code_code_tui_kit::Hits<Target>;
pub type Painter<'a> = code_code_tui_kit::Painter<'a, Target>;

/// A place whose clicks depend on where in it they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Dragged to resize what it is the edge of.
    Splitter(Splitter),
    /// The screen of a terminal.
    Terminal(TerminalId),
    /// The text of the document shown.
    Text,
    /// The chat in this panel, which knows what is where in it.
    Chat(Panel),
}

/// What a click does.
#[derive(Clone, Debug)]
pub enum Target {
    Does(Action),
    Is(Spot),
}

impl From<Action> for Target {
    fn from(action: Action) -> Self {
        Self::Does(action)
    }
}

impl From<Spot> for Target {
    fn from(spot: Spot) -> Self {
        Self::Is(spot)
    }
}
