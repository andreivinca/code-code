//! Browser-style tabs shared by the document tabs and the terminal tabs.
//!
//! Tabs sit on the bottom edge of a lighter strip. The active tab takes the
//! content's background, with rounded top corners and inverted ("flared")
//! bottom corners, so it reads as one shape with the content below it.
//!
//! A dragged tab slides along its strip and takes the places it passes ([`reorderable`]).

use code_code_core::events::WorkspaceId;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::sliding;

/// Radius of a tab's top corners and of the inverted corners at the active tab's
/// bottom; the same on both, so the outline flows evenly into the content.
const RADIUS: Pixels = px(8.);
const FLARE: Pixels = RADIUS;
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

/// The row of tabs a tab belongs to; a dragged tab moves only within its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TabStrip {
    pub workspace: WorkspaceId,
    pub kind: TabKind,
}

/// What the tabs of a strip show.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TabKind {
    Documents,
    Terminals,
}

/// A tab that can be dragged to another place of its strip.
#[derive(Clone)]
pub struct DraggedTab {
    pub strip: TabStrip,
    /// Where the tab is in its strip.
    pub ix: usize,
}

/// Let `tab`, which `dragged` describes, be dragged along its strip: it slides with the
/// pointer, and `on_move(from, to)` moves it each time it passes a neighbour. Draw the
/// result through [`lifted`], so it slides over its neighbours. While dragged, a tab that
/// is not `active` keeps the hover look it had when it was taken.
pub fn reorderable(
    tab: Stateful<Div>,
    dragged: DraggedTab,
    active: bool,
    colors: TabColors,
    on_move: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let held = sliding::is_dragged(&dragged.strip, dragged.ix, cx);
    sliding::reorderable(tab, dragged.strip, dragged.ix, Axis::Horizontal, on_move, cx)
        .when(held && !active, |el| el.bg(colors.hover).text_color(colors.fg))
}

/// `tab`, at `ix` of `strip`, drawn above the other tabs while it is dragged.
pub fn lifted(tab: impl IntoElement, strip: TabStrip, ix: usize, cx: &App) -> AnyElement {
    sliding::lifted(tab, &strip, ix, cx)
}

/// Where a strip of tabs is scrolled to. It brings the active tab into view each time
/// another tab becomes active: a new one opens, or one is picked.
pub struct StripScroll<Id> {
    handle: ScrollHandle,
    /// The tab that was active when the strip last followed it.
    active: Option<Id>,
}

impl<Id: PartialEq> StripScroll<Id> {
    pub fn new() -> Self {
        Self { handle: ScrollHandle::new(), active: None }
    }

    /// The handle the strip tracks its scrolling with ([`Stateful::track_scroll`]).
    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    /// `active` is the active tab and its place among the strip's children: scroll it into
    /// view if it was not the active one before.
    pub fn follow(&mut self, active: Option<(Id, usize)>) {
        let (id, ix) = active.unzip();
        if id == self.active {
            return;
        }
        self.active = id;
        if let Some(ix) = ix {
            self.handle.scroll_to_item(ix);
        }
    }
}

/// The scrollable row the tabs of `tab_strip` go in. Its padding leaves room for the first
/// tab's flare; a dragged tab stays within it.
pub fn strip(id: impl Into<ElementId>, tab_strip: TabStrip) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h_full()
        .items_end()
        .gap(GAP)
        .px(FLARE)
        .overflow_x_scroll()
        .map(|strip| sliding::confine(strip, tab_strip, FLARE))
}

/// One tab; add its icon, label and [`close_button`], then its handlers.
/// `group` names the tab for hover styling of its children.
pub fn tab(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    tab_base(id, group, active, colors)
        .rounded_t(RADIUS)
        .when(active, |el| el.child(flare(true, colors)).child(flare(false, colors)))
}

/// A tab with square corners and no flares, as the debug panel's section tabs are.
pub fn square_tab(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
    tab_base(id, group, active, colors)
}

/// What both kinds of tab share: size, padding, colors and hover.
fn tab_base(id: impl Into<ElementId>, group: SharedString, active: bool, colors: TabColors) -> Stateful<Div> {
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
        .text_color(if active { colors.fg } else { colors.muted })
        .when(active, |el| el.bg(colors.active))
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
