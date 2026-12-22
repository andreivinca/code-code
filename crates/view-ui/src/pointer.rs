//! What the user points with, which sizes what they hit.

use gpui_kit::component::button::Button;
use gpui_kit::{Pixels, Styled as _, px};

use crate::tabs;

/// The height of a button a finger hits, and the width of an icon-only one.
const FINGER_BUTTON: Pixels = px(40.);

/// What the user points with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Mouse,
    /// A finger on the screen, which needs more room than a mouse.
    Finger,
}

impl Pointer {
    /// The height of a row of a grid.
    pub(crate) fn row_height(self) -> Pixels {
        match self {
            Self::Mouse => px(24.),
            Self::Finger => px(36.),
        }
    }

    /// The height of the bar of buttons over a view.
    pub(crate) fn bar_height(self) -> Pixels {
        match self {
            Self::Mouse => px(32.),
            Self::Finger => px(44.),
        }
    }

    /// The height of the strip of the results' tabs, and of a tab on it.
    pub(crate) fn tab_heights(self) -> (Pixels, Pixels) {
        match self {
            Self::Mouse => (tabs::STRIP_HEIGHT, tabs::TAB_HEIGHT),
            Self::Finger => (px(44.), px(38.)),
        }
    }

    /// About how wide a character of a cell is, in the size its window's text has.
    pub(crate) fn char_width(self) -> f32 {
        match self {
            Self::Mouse => 7.5,
            Self::Finger => 8.,
        }
    }

    /// `button`, with a label, as high as it needs to be hit.
    pub(crate) fn sized(self, button: Button) -> Button {
        match self {
            Self::Mouse => button,
            Self::Finger => button.h(FINGER_BUTTON),
        }
    }

    /// `button`, only an icon, as large as it needs to be hit.
    pub(crate) fn sized_icon(self, button: Button) -> Button {
        match self {
            Self::Mouse => button,
            Self::Finger => button.w(FINGER_BUTTON).h(FINGER_BUTTON),
        }
    }
}
