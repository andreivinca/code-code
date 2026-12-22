//! Browser-style tabs shared by the document tabs and the terminal tabs, drawn as those
//! of a run's results ([`code_code_view_ui::tabs`]).
//!
//! A dragged tab slides along its strip and takes the places it passes ([`reorderable`]).

use code_code_view_ui::tabs::{self, FLARE};
pub use code_code_view_ui::tabs::{STRIP_HEIGHT, TAB_HEIGHT, TabColors, square_tab, tab};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::sliding::{self, ListKey};

/// Let `tab`, at `ix` of `strip`, be dragged along its strip: it slides with the
/// pointer, and `on_move(from, to)` moves it each time it passes a neighbour. Draw the
/// result through [`sliding::lifted`], so it slides over its neighbours. While dragged, a tab that
/// is not `active` keeps the hover look it had when it was taken.
pub fn reorderable<K: ListKey>(
    tab: Stateful<Div>,
    strip: K,
    ix: usize,
    active: bool,
    colors: TabColors,
    on_move: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let held = sliding::is_dragged(&strip, ix, cx);
    sliding::reorderable(tab, strip, ix, Axis::Horizontal, on_move, cx)
        .when(held && !active, |el| el.bg(colors.hover).text_color(colors.fg))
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
pub fn strip<K: ListKey>(id: impl Into<ElementId>, tab_strip: K) -> Stateful<Div> {
    sliding::confine(tabs::strip(id), tab_strip, FLARE)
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
    let dot = if active {
        colors.fg
    } else {
        colors.muted
    };
    close_slot(id, colors)
        .relative()
        .child(div().size(px(6.)).rounded_full().bg(dot).group_hover(group.clone(), |s| s.invisible()))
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
