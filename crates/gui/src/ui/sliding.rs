//! Lists whose items are reordered by dragging them along the list: the dragged item
//! itself follows the pointer, drawn as it was, and takes a neighbour's place once its
//! leading edge passes the neighbour's middle. Tabs slide sideways, project rows up and down.
//!
//! Give each item [`reorderable`] and draw it through [`lifted`]; give the element that
//! holds the items [`confine`], so a dragged item stays within it.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What names a list among the others; an item moves only within its own list.
pub trait ListKey: Clone + PartialEq + 'static {}

impl<K: Clone + PartialEq + 'static> ListKey for K {}

/// An item of list `list` being dragged.
#[derive(Clone)]
struct Dragged<K> {
    list: K,
    /// Where the item was in its list when the drag began.
    ix: usize,
}

/// What a drag shows beside the pointer: nothing, as the item itself slides along its list.
struct NoDragPreview;

impl Render for NoDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The item being dragged. It lives as long as the drag.
struct Slide<K> {
    list: K,
    axis: Axis,
    /// Where the item is in its list now.
    ix: usize,
    /// Where the pointer took hold of the item, from its leading edge.
    grab: Pixels,
    /// The item's size along the list.
    length: Pixels,
    /// Where the item's place in the list starts, once the item has been drawn dragged.
    place: Option<Pixels>,
    /// How far the item is drawn from its place.
    offset: Pixels,
    /// Counts the places the item took. Items drawn before the last one have outdated
    /// indexes, so they leave the drag alone until the list is drawn again.
    moves: usize,
    /// Where the list starts and ends, which the item stays between.
    edges: Option<(Pixels, Pixels)>,
}

impl<K: 'static> Global for Slide<K> {}

impl<K> Slide<K> {
    /// Where the item's leading edge is drawn with the pointer at `pointer`: under the
    /// pointer where it took hold, kept between the list's edges.
    fn leading(&self, pointer: Pixels) -> Pixels {
        let leading = pointer - self.grab;
        match self.edges {
            Some((start, end)) => leading.min(end - self.length).max(start),
            None => leading,
        }
    }
}

/// An item of a list as it was drawn, which follows the drag from there.
#[derive(Clone, Copy)]
struct Drawn {
    /// Where the item is in its list.
    ix: usize,
    /// The places the dragged item had taken by then.
    moves: usize,
    /// How far the item was drawn from its place.
    offset: Pixels,
}

/// The item of `list` being dragged, if any.
fn sliding<'a, K: ListKey>(list: &K, cx: &'a App) -> Option<&'a Slide<K>> {
    cx.try_global::<Slide<K>>().filter(|slide| slide.list == *list)
}

/// Whether the item at `ix` of `list` is being dragged.
pub fn is_dragged<K: ListKey>(list: &K, ix: usize, cx: &App) -> bool {
    sliding(list, cx).is_some_and(|slide| slide.ix == ix)
}

/// Let `item`, at `ix` of `list`, be dragged along `axis`: it slides with the pointer, and
/// `on_move(from, to)` moves it each time it passes a neighbour. Draw the result through
/// [`lifted`], so it slides over its neighbours.
pub fn reorderable<K: ListKey>(
    item: Stateful<Div>,
    list: K,
    ix: usize,
    axis: Axis,
    on_move: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let moves = sliding(&list, cx).map_or(0, |slide| slide.moves);
    let offset = sliding(&list, cx).filter(|slide| slide.ix == ix).map(|slide| slide.offset);
    let drawn = Drawn { ix, moves, offset: offset.unwrap_or_default() };
    let listening = list.clone();
    item.relative()
        .on_drag(Dragged { list, ix }, move |dragged: &Dragged<K>, grab, _, cx| {
            let slide = Slide {
                list: dragged.list.clone(),
                axis,
                ix: dragged.ix,
                grab: grab.along(axis),
                length: px(0.),
                place: None,
                offset: px(0.),
                moves: 0,
                edges: None,
            };
            cx.set_global(slide);
            let preview = cx.new(|_| NoDragPreview);
            cx.observe_release(&preview, |_, cx| {
                cx.remove_global::<Slide<K>>();
                cx.refresh_windows();
            })
            .detach();
            preview
        })
        .on_drag_move::<Dragged<K>>(move |event, window, cx| {
            slide(&listening, drawn, event, &on_move, window, cx)
        })
        .when_some(offset, |el, offset| match axis {
            Axis::Horizontal => el.left(offset),
            Axis::Vertical => el.top(offset),
        })
}

/// `item`, at `ix` of `list`, drawn above the other items while it is dragged.
pub fn lifted<K: ListKey>(item: impl IntoElement, list: &K, ix: usize, cx: &App) -> AnyElement {
    if is_dragged(list, ix, cx) {
        deferred(item).into_any_element()
    } else {
        item.into_any_element()
    }
}

/// `holder`, the element the items of `list` are in; a dragged item stays within it,
/// `inset` from its edges.
pub fn confine<K: ListKey>(holder: Stateful<Div>, list: K, inset: Pixels) -> Stateful<Div> {
    holder.on_drag_move::<Dragged<K>>(move |event, _, cx| {
        let Some(axis) = sliding(&list, cx).map(|slide| slide.axis) else {
            return;
        };
        let start = event.bounds.origin.along(axis);
        let edges = (start + inset, start + event.bounds.size.along(axis) - inset);
        cx.global_mut::<Slide<K>>().edges = Some(edges);
    })
}

/// The pointer moved during a drag: the dragged item follows it, and the neighbour
/// `drawn` swaps with it once passed, unless the item took a place since it was drawn.
fn slide<K: ListKey>(
    list: &K,
    drawn: Drawn,
    event: &DragMoveEvent<Dragged<K>>,
    on_move: &dyn Fn(usize, usize, &mut Window, &mut App),
    window: &mut Window,
    cx: &mut App,
) {
    let Drawn { ix: here, moves, offset: drawn } = drawn;
    let Some(slide) = sliding(list, cx).filter(|slide| slide.moves == moves) else {
        return;
    };
    let axis = slide.axis;
    let pointer = event.event.position.along(axis);
    let (start, length) = (event.bounds.origin.along(axis), event.bounds.size.along(axis));
    if slide.ix == here {
        let place = start - drawn;
        let slide = cx.global_mut::<Slide<K>>();
        slide.length = length;
        slide.place = Some(place);
        slide.offset = slide.leading(pointer) - place;
        window.refresh();
        return;
    }
    let Some(place) = slide.place else {
        return;
    };
    if here.abs_diff(slide.ix) != 1 {
        return;
    }
    let leading = slide.leading(pointer);
    let middle = start + length / 2.;
    let forward = here > slide.ix;
    let passed = if forward {
        leading + slide.length > middle
    } else {
        leading < middle
    };
    if !passed {
        return;
    }
    // The neighbour moves into the item's place, so the item's place is where the
    // neighbour began (going back) or ended (going forward).
    let new_place = if forward {
        start + length - slide.length
    } else {
        start
    };
    let slide = cx.global_mut::<Slide<K>>();
    let from = slide.ix;
    slide.offset -= new_place - place;
    slide.place = Some(new_place);
    slide.ix = here;
    slide.moves += 1;
    on_move(from, here, window, cx);
}
