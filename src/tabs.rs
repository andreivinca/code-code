//! Browser-style tabs shared by the document tabs and the terminal tabs.
//!
//! Tabs sit on the bottom edge of a lighter strip. The active tab takes the
//! content's background, with rounded top corners and inverted ("flared")
//! bottom corners, so it reads as one shape with the content below it.

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Radius of a tab's top corners and of the inverted corners at the active tab's
/// bottom; the same on both, so the outline flows evenly into the content.
const RADIUS: Pixels = px(8.);
const FLARE: Pixels = RADIUS;
pub const TAB_HEIGHT: Pixels = px(30.);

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

/// The scrollable row the tabs go in. Its padding leaves room for the first tab's flare.
pub fn strip(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex().id(id).h_full().items_end().gap_0p5().px(FLARE).overflow_x_scroll()
}

/// One tab; add its icon, label and [`close_button`], then its handlers.
/// `group` names the tab for hover styling of its children.
pub fn tab(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    h_flex()
        .id(id)
        .group(group)
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .pl_3p5()
        .pr_2()
        .gap_2()
        .rounded_t(RADIUS)
        .cursor_pointer()
        .text_sm()
        .text_color(if active { colors.fg } else { colors.muted })
        .when(active, |el| el.bg(colors.active).child(flare(true, colors)).child(flare(false, colors)))
        .when(!active, |el| el.hover(|s| s.bg(colors.hover).text_color(colors.fg)))
}

/// The inverted corner beside an active tab's bottom edge: a square of the tab's color
/// with a strip-colored circle cutting into it, clipped to one quarter.
/// (A rounded corner can't do it: GPUI caps a corner's radius at half the box's size.)
fn flare(left: bool, colors: TabColors) -> Div {
    let circle = div().absolute().top(-FLARE).size(FLARE * 2.).rounded_full().bg(colors.strip);
    div()
        .absolute()
        .bottom_0()
        .size(FLARE)
        .overflow_hidden()
        .bg(colors.active)
        .map(|el| if left { el.left(-FLARE) } else { el.right(-FLARE) })
        .child(if left { circle.left(-FLARE) } else { circle.left_0() })
}

/// The close cross of a tab, shown on the active tab and on hover over the others.
/// Callers attach the click handler (and call `cx.stop_propagation()` in it).
pub fn close_button(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    close_slot(id, colors).child(
        div()
            .when(!active, |d| d.invisible().group_hover(group, |s| s.visible()))
            .child(Icon::new(IconName::Close).xsmall().text_color(colors.muted)),
    )
}

/// An unsaved-changes dot that turns into the close cross while the tab is hovered.
pub fn dirty_close_button(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    close_slot(id, colors)
        .relative()
        .child(div().size(px(6.)).rounded_full().bg(if active { colors.fg } else { colors.muted }).group_hover(group.clone(), |s| s.invisible()))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_hover(group, |s| s.visible())
                .child(Icon::new(IconName::Close).xsmall().text_color(colors.muted)),
        )
}

fn close_slot(id: impl Into<ElementId>, colors: TabColors) -> Stateful<Div> {
    div().id(id).size(px(16.)).flex().items_center().justify_center().rounded_sm().hover(|s| s.bg(colors.hover))
}

/// Background of the left column (the Projects panel with its header and status bar),
/// a little darker than the rest so the column reads as one strip from top to bottom.
pub fn left_column_bg() -> Hsla {
    rgb(0x181818).into()
}

/// Corner radius of the title-bar buttons, rounder than the default to match the tabs.
pub const BUTTON_RADIUS: Pixels = px(8.);

/// A title-bar button with a soft fill instead of an outline (the dropdowns).
pub fn filled_button(button: Button, cx: &App) -> Button {
    let style = ButtonCustomVariant::new(cx)
        .color(rgb(0x5a5a62).into())
        .hover(rgb(0x3a3a3f).into())
        .active(rgb(0x444449).into());
    button.custom(style).rounded(BUTTON_RADIUS).h(px(28.)).px_3()
}

/// A borderless title-bar button that only shows a fill while hovered.
pub fn ghost_button(button: Button) -> Button {
    button.ghost().rounded(BUTTON_RADIUS)
}
