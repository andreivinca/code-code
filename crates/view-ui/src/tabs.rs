//! Browser-style tabs, those of the desktop's documents and terminals and of a run's
//! results alike.
//!
//! Tabs sit on the bottom edge of a lighter strip. The active tab takes the
//! content's background, with rounded top corners and inverted ("flared")
//! bottom corners, so it reads as one shape with the content below it.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Radius of a tab's top corners and of the inverted corners at the active tab's
/// bottom; the same on both, so the outline flows evenly into the content.
const RADIUS: Pixels = px(8.);
pub const FLARE: Pixels = RADIUS;
pub const TAB_HEIGHT: Pixels = px(30.);
/// The space between two tabs.
const GAP: Pixels = px(2.);
/// The height of the strip the tabs sit on, and of the panel headers beside it.
pub const STRIP_HEIGHT: Pixels = px(36.);

#[derive(Clone, Copy)]
pub struct TabColors {
    /// The strip the tabs sit on.
    pub strip: Hsla,
    /// The active tab, the same as the content it belongs to.
    pub active: Hsla,
    pub hover: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
}

impl TabColors {
    pub fn new(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            strip: theme.title_bar,
            active: theme.background,
            hover: theme.secondary,
            fg: theme.foreground,
            muted: theme.muted_foreground,
        }
    }
}

/// The scrollable row tabs go in. Its padding leaves room for the first tab's flare.
pub fn strip(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h_full()
        .items_end()
        .gap(GAP)
        .px(FLARE)
        .overflow_x_scroll()
}

/// One tab; add its icon and label, then its handlers.
/// `group` names the tab for hover styling of its children.
pub fn tab(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    square_tab(id, group, active, colors)
        .rounded_t(RADIUS)
        .when(active, |el| el.child(flare(true, colors)).child(flare(false, colors)))
}

/// A tab with square corners and no flares, as the debug panel's section tabs are.
pub fn square_tab(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    let text_color = if active {
        colors.fg
    } else {
        colors.muted
    };
    h_flex()
        .id(id)
        .group(group)
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .pl_3p5()
        .pr_2()
        .gap_2()
        .cursor_pointer()
        .text_sm()
        .text_color(text_color)
        .when(active, |el| el.bg(colors.active))
        .when(!active, |el| el.hover(|s| s.bg(colors.hover).text_color(colors.fg)))
}

/// The inverted corner beside an active tab's bottom edge: a square of the tab's color
/// with a strip-colored circle cutting into it, clipped to one quarter.
/// (A rounded corner can't do it: GPUI caps a corner's radius at half the box's size.)
fn flare(left: bool, colors: TabColors) -> Div {
    let circle = div().absolute().top(-FLARE).size(FLARE * 2.).rounded_full().bg(colors.strip);
    let square = div().absolute().bottom_0().size(FLARE).overflow_hidden().bg(colors.active);
    if left {
        square.left(-FLARE).child(circle.left(-FLARE))
    } else {
        square.right(-FLARE).child(circle.left_0())
    }
}
