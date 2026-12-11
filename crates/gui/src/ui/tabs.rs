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

/// A tab being dragged to another place of its strip.
#[derive(Clone)]
pub struct DraggedTab {
    pub strip: TabStrip,
    /// Where the tab was in its strip when the drag began.
    pub ix: usize,
}

/// What a drag shows beside the pointer: nothing, as the tab itself slides along its strip.
struct NoDragPreview;

impl Render for NoDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The tab being dragged: it follows the pointer sideways along its strip and takes
/// a neighbour's place once its middle passes the neighbour's. It lives as long as the drag.
struct SlidingTab {
    strip: TabStrip,
    /// Where the tab is in its strip now.
    ix: usize,
    /// Where the pointer took hold of the tab, from its left edge.
    grab: Pixels,
    width: Pixels,
    /// How far the tab is drawn from its place in the strip.
    offset: Pixels,
    /// Counts the places the tab took. Tabs drawn before the last one have outdated
    /// indexes, so they leave the drag alone until the strip is drawn again.
    moves: usize,
    /// The strip's left and right edges, which the tab stays between.
    edges: Option<(Pixels, Pixels)>,
}

impl Global for SlidingTab {}

/// The tab of `strip` being dragged, if any.
fn sliding(strip: TabStrip, cx: &App) -> Option<&SlidingTab> {
    cx.try_global::<SlidingTab>().filter(|sliding| sliding.strip == strip)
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
    let (strip, here) = (dragged.strip, dragged.ix);
    let moves = sliding(strip, cx).map_or(0, |sliding| sliding.moves);
    let offset = sliding(strip, cx).filter(|sliding| sliding.ix == here).map(|sliding| sliding.offset);
    tab.on_drag(dragged, |dragged, grab, _, cx| {
        cx.set_global(SlidingTab { strip: dragged.strip, ix: dragged.ix, grab: grab.x, width: px(0.), offset: px(0.), moves: 0, edges: None });
        let preview = cx.new(|_| NoDragPreview);
        cx.observe_release(&preview, |_, cx| {
            cx.remove_global::<SlidingTab>();
            cx.refresh_windows();
        })
        .detach();
        preview
    })
    .on_drag_move::<DraggedTab>(move |event, window, cx| slide(strip, here, moves, offset.unwrap_or_default(), event, &on_move, window, cx))
    .when_some(offset, |el, offset| {
        el.left(offset).when(!active, |el| el.bg(colors.hover).text_color(colors.fg))
    })
}

/// `tab`, at `ix` of `strip`, drawn above the other tabs while it is dragged.
pub fn lifted(tab: impl IntoElement, strip: TabStrip, ix: usize, cx: &App) -> AnyElement {
    if sliding(strip, cx).is_some_and(|sliding| sliding.ix == ix) {
        deferred(tab).into_any_element()
    } else {
        tab.into_any_element()
    }
}

/// The pointer moved during a drag: the dragged tab follows it, and the neighbour at
/// `here`, drawn when the tab had taken `moves` places, swaps with it once passed.
/// `drawn` is how far the tab at `here` was drawn from its place.
fn slide(
    strip: TabStrip,
    here: usize,
    moves: usize,
    drawn: Pixels,
    event: &DragMoveEvent<DraggedTab>,
    on_move: &dyn Fn(usize, usize, &mut Window, &mut App),
    window: &mut Window,
    cx: &mut App,
) {
    let Some(sliding) = sliding(strip, cx).filter(|sliding| sliding.moves == moves) else {
        return;
    };
    let (pointer, bounds) = (event.event.position.x, event.bounds);
    if sliding.ix == here {
        let place = bounds.left() - drawn;
        let mut offset = pointer - sliding.grab - place;
        if let Some((left, right)) = sliding.edges {
            offset = offset.min(right - bounds.size.width - place).max(left - place);
        }
        let sliding = cx.global_mut::<SlidingTab>();
        sliding.width = bounds.size.width;
        sliding.offset = offset;
        window.refresh();
        return;
    }
    if here.abs_diff(sliding.ix) != 1 {
        return;
    }
    let middle = pointer - sliding.grab + sliding.width / 2.;
    let passed = match here > sliding.ix {
        true => middle > bounds.center().x,
        false => middle < bounds.center().x,
    };
    if !passed {
        return;
    }
    let sliding = cx.global_mut::<SlidingTab>();
    let (from, shift) = (sliding.ix, bounds.size.width + GAP);
    sliding.offset += if here > from {
        -shift
    } else {
        shift
    };
    sliding.ix = here;
    sliding.moves += 1;
    on_move(from, here, window, cx);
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
        .on_drag_move::<DraggedTab>(move |event, _, cx| {
            if sliding(tab_strip, cx).is_some() {
                let edges = (event.bounds.left() + FLARE, event.bounds.right() - FLARE);
                cx.global_mut::<SlidingTab>().edges = Some(edges);
            }
        })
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
