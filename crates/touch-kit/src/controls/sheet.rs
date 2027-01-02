//! Phone menus share GPUI's modal sheet, Back handling and scrolling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::{Root, RootPlugin, ScrollBounce, Sheet, TextSelection};
use gpui_kit::component::menu::{PopupMenuItem, ShowContextMenu};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, InteractiveElementExt as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, DispatchPhase, Div, FocusHandle, FontWeight, HitboxBehavior, InteractiveElement, IntoElement,
    LongPressEvent, MouseButton, ParentElement, Pixels, Point, Render, Role, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource,
    StatefulInteractiveElement as _, Styled, TestSupportExt as _, TouchPhase, WeakFocusHandle, Window, canvas, deferred, div, px,
};

use super::sheet_style::{
    FOOT, GAP, ROW_HEIGHT, SECTION_HEIGHT, SheetHeader, sheet_body, sheet_group, sheet_heading, sheet_row,
};
use super::{SHEET_RADIUS, count_tag, pressable, swipe::Swipe};

const SLIDE_DURATION: Duration = Duration::from_millis(150);
const SLIDE_DISTANCE: Pixels = px(100.);

#[derive(Default)]
enum Gesture {
    #[default]
    Idle,
    Pending,
    Dragging,
    Released,
}

#[derive(Default)]
struct Pull {
    gesture: Gesture,
    swipe: Swipe,
    close_at: Option<Instant>,
}

impl Pull {
    /// GPUI sends the original touch position throughout a scroll. Decide
    /// ownership once, so reaching the top mid-scroll never closes the sheet.
    fn scroll(&mut self, event: &ScrollEvent, eligible: bool, height: Pixels, window: &mut Window, cx: &mut App) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if self.close_at.is_some() || self.swipe.dismissing {
            cx.stop_propagation();
            return;
        }
        let mut phase = event.touch_phase;
        if phase == TouchPhase::Started {
            self.gesture = if eligible {
                Gesture::Pending
            } else {
                Gesture::Idle
            };
        }
        match self.gesture {
            Gesture::Pending => {
                if matches!(phase, TouchPhase::Cancelled | TouchPhase::Ended) || delta.x != px(0.) || delta.y < px(0.) {
                    self.gesture = Gesture::Idle;
                    return;
                }
                // A finger stopping momentum can start with zero movement.
                if delta.y == px(0.) {
                    return;
                }
                self.gesture = Gesture::Dragging;
                phase = TouchPhase::Started;
            }
            Gesture::Dragging => {}
            Gesture::Released => {
                // Inertial packets after release belong to this drag, too.
                cx.stop_propagation();
                return;
            }
            Gesture::Idle => return,
        }
        cx.stop_propagation();
        let threshold = (height * 0.2).clamp(px(32.), px(72.));
        self.swipe.pan(phase, delta.y, height, threshold, window, cx);
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.gesture = Gesture::Released;
        }
        window.refresh();
    }
}

// The styled Sheet always inserts its own desktop title bar and close button.
// Mount the phone header and body directly in GPUI Base's modal sheet instead.
type BuildSheet = Box<dyn Fn(&FocusHandle, &mut Window, &mut App) -> AnyElement>;

struct ActiveSheet {
    build: BuildSheet,
    /// What takes the keys back as the sheet closes.
    previous: Option<WeakFocusHandle>,
    focus: FocusHandle,
}

/// Where a sheet is drawn among what is over the page: above a drawer, which can open one,
/// and below the popups, the banners and the dialogs, which can open over it.
const SHEET_PRIORITY: usize = 50;

#[derive(Default)]
struct SheetLayer(Option<ActiveSheet>);

impl RootPlugin for SheetLayer {
    fn has_open_layers(&self, _: &App) -> bool {
        self.0.is_some()
    }
}

impl Render for SheetLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.as_ref().map(|active| deferred((active.build)(&active.focus, window, cx)).with_priority(SHEET_PRIORITY)))
    }
}

/// Register once before opening phone windows. Each window owns its own sheet.
pub fn init_sheets(cx: &mut App) {
    Root::register_plugin(cx, |_, _| SheetLayer::default());
}

/// Keep Back inside the sheet if switching pages removes the focused row.
pub fn bottom_sheet_focus(window: &Window, cx: &App) -> Option<FocusHandle> {
    let layer = window.root::<Root>().flatten()?.read(cx).plugin::<SheetLayer>()?;
    layer.read(cx).0.as_ref().map(|active| active.focus.clone())
}

pub fn has_bottom_sheet(window: &Window, cx: &App) -> bool {
    bottom_sheet_focus(window, cx).is_some()
}

/// Whether what has the focus uses the keys: a text field, or whatever the user reached
/// with a keyboard. A button only tapped does not, and would show its focus ring once
/// Back, which Android sends as a key, is pressed.
fn holds_keys(window: &mut Window, cx: &mut App) -> bool {
    window.last_input_was_keyboard() || window.has_focused_input(cx)
}

/// Close after a choice. The dismissal callback is reserved for cancelling.
pub fn close_bottom_sheet(window: &mut Window, cx: &mut App) {
    let Some(layer) = Root::read(window, cx).plugin::<SheetLayer>() else {
        return;
    };
    layer.update(cx, |layer, cx| {
        let Some(active) = layer.0.take() else {
            return;
        };
        if let Some(previous) = active.previous.and_then(|focus| focus.upgrade()).filter(|focus| focus.is_rendered(window)) {
            window.focus(&previous, cx);
        } else {
            window.blur(cx);
        }
        TextSelection::clear(window, cx);
        cx.notify();
    });
}

/// A sheet out of sight while a page opened from it shows, as the user left it.
pub struct SheetAside(ActiveSheet);

/// Take the open sheet out of sight, for a page opened from it. The page shows it again
/// with [`SheetAside::show_again`] as the user goes back.
pub fn set_bottom_sheet_aside(window: &mut Window, cx: &mut App) -> Option<SheetAside> {
    let layer = Root::read(window, cx).plugin::<SheetLayer>()?;
    layer.update(cx, |layer, cx| {
        cx.notify();
        layer.0.take().map(SheetAside)
    })
}

impl SheetAside {
    /// Show the sheet where it was scrolled, holding the keys and Back as before.
    pub fn show_again(self, window: &mut Window, cx: &mut App) {
        let Some(layer) = Root::read(window, cx).plugin::<SheetLayer>() else {
            return;
        };
        window.focus(&self.0.focus, cx);
        layer.update(cx, |layer, cx| {
            layer.0 = Some(self.0);
            cx.notify();
        });
    }
}

/// Mount before the phone's screens. GPUI sends momentum as more Moved
/// and Ended events after finger-up, even after the sheet has unmounted.
/// Only a new Started event gives the underlying screen a new gesture.
pub fn sheet_scroll_guard(window: &mut Window, cx: &mut App) -> impl IntoElement {
    let started_on_sheet = window.use_state(cx, |_, _| Cell::new(false));
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch {
                    return;
                }
                if event.touch_phase == TouchPhase::Started {
                    let active = has_bottom_sheet(window, cx);
                    started_on_sheet.read(cx).set(active);
                } else if started_on_sheet.read(cx).get() && !has_bottom_sheet(window, cx) {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// A phone sheet with a fixed header and GPUI's scrollable body. Its
/// gesture and closing callback live only as long as this presentation.
/// The caller provides the preferred body height, including bottom spacing.
pub fn bottom_sheet<B: IntoElement>(
    window: &mut Window,
    cx: &mut App,
    on_close: impl Fn(&mut App) + 'static,
    build: impl Fn(&mut Window, &mut App) -> (SheetHeader, Pixels, B) + 'static,
) {
    let pull = Rc::new(RefCell::new(Pull::default()));
    let on_close = Rc::new(on_close);
    let layer = Root::read(window, cx).plugin::<SheetLayer>().expect("init_sheets before opening a phone window");
    let previous = window.focused(cx).filter(|_| holds_keys(window, cx)).map(|h| h.downgrade());
    let focus: FocusHandle = cx.focus_handle();
    window.focus(&focus, cx);
    TextSelection::clear(window, cx);
    // A short subpage would clamp the main page's scroll offset to zero.
    let main_scroll = ScrollHandle::default();
    let opened = cx.background_executor().now();
    let render: BuildSheet = Box::new(move |focus, window, cx| {
        let (title, body_height, body) = build(window, cx);
        let height = title.height() + body_height;
        let insets = window.insets().effective();
        let bottom = window.viewport_size().height - insets.bottom;
        let height = height.min((bottom - insets.top).max(px(0.)) * 0.9);
        let offset = pull.borrow().swipe.offset(height, window, cx);
        let close_at = pull.borrow().close_at;
        let now = cx.background_executor().now();
        let visible = if cx.reduce_motion() {
            if close_at.is_some() {
                0.
            } else {
                1.
            }
        } else {
            let time = match close_at {
                Some(end) => end.saturating_duration_since(now),
                None => now.saturating_duration_since(opened),
            };
            time.min(SLIDE_DURATION).as_secs_f32() / SLIDE_DURATION.as_secs_f32()
        };
        let swiping_out = pull.borrow().swipe.dismissing;
        if (close_at.is_some() && visible == 0.) || (swiping_out && offset >= height) {
            let close = on_close.clone();
            let focus = focus.clone();
            window.defer(cx, move |window, cx| {
                if bottom_sheet_focus(window, cx).as_ref() == Some(&focus) {
                    close_bottom_sheet(window, cx);
                    close(cx);
                }
            });
        } else if visible < 1. {
            window.request_animation_frame();
        }
        let dismiss = pull.clone();
        let back = title.back.as_ref().map(|(_, action)| action.clone());
        let scroll = if back.is_some() {
            window.use_keyed_state("sheet-subpage-scroll", cx, |_, _| ScrollHandle::default()).read(cx).clone()
        } else {
            main_scroll.clone()
        };
        let area = v_flex()
            .id("sheet-area")
            .size_full()
            .overflow_y_scroll()
            .lock_scroll_axis()
            .track_scroll(&scroll)
            .child(v_flex().id("sheet-body").test_support().flex_none().w_full().min_h_full().px(px(16.)).child(body));
        let content = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(ScrollBounce::new("sheet-bounce", &scroll, area))
            .vertical_scrollbar(&scroll);
        let pull = pull.clone();
        let capture = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch || window.has_active_dialog(cx) {
                        return;
                    }
                    let y = event.position.y;
                    let eligible = y >= bottom - height + offset && y <= bottom && (y <= bounds.bottom() || scroll.offset().y >= -px(0.5));
                    pull.borrow_mut().scroll(event, eligible, height, window, cx);
                });
            },
        )
        .absolute()
        .inset_0();
        let colors = cx.theme().colors;
        let surface = v_flex()
            .id("sheet-content")
            .test_support()
            .absolute()
            .occlude()
            .role(Role::Dialog)
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .left(insets.left)
            .right(insets.right)
            .h(height)
            .bg(colors.sidebar)
            .rounded_t(SHEET_RADIUS)
            .child(title.render(cx).child(capture))
            .child(content)
            .when(close_at.is_some() || swiping_out, |panel| panel.child(div().absolute().inset_0().occlude()))
            .bottom(insets.bottom - offset - SLIDE_DISTANCE * (1. - visible))
            .opacity(visible);
        let sheet = Sheet::new(cx)
            .focus_handle(focus.clone())
            .overlay(div().absolute().inset_0().bg(colors.overlay).opacity(visible).occlude())
            .request_close(move |window, cx| {
                let mut pull = dismiss.borrow_mut();
                if pull.close_at.is_none() && !pull.swipe.dismissing {
                    // Reverse even a partially completed entrance from its current position.
                    let now = cx.background_executor().now();
                    pull.close_at = Some(now + now.saturating_duration_since(opened).min(SLIDE_DURATION));
                    window.refresh();
                }
            })
            .surface(surface);
        div()
            .when_some(back, |host, back| {
                host.capture_action(move |_: &gpui_kit::base::actions::Cancel, window, cx| {
                    cx.stop_propagation();
                    back(&Default::default(), window, cx);
                })
            })
            .child(sheet)
            .into_any_element()
    });
    layer.update(cx, |layer, cx| {
        let previous = layer.0.take().map_or(previous, |active| active.previous);
        layer.0 = Some(ActiveSheet { build: render, previous, focus });
        cx.notify();
    });
}

/// Long press on touch, secondary click or the context-menu key with a keyboard.
pub trait ContextSheetExt: InteractiveElement + ParentElement + Styled + Sized {
    fn context_sheet(self, show: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let show = Rc::new(show);
        let (keyboard, mouse) = (show.clone(), show.clone());
        self.on_action(move |_: &ShowContextMenu, window, cx| keyboard(window, cx))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                mouse(window, cx);
            })
            .on_long_press(move |_, window, cx| show(window, cx))
    }

    /// `act` on a long press on touch, given where it was, from the element's top left corner.
    fn on_long_press(self, act: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.relative().child(
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hit, window, _| {
                    window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                        if phase.bubble() && event.phase == TouchPhase::Started && !window.default_prevented() && hit.is_hovered(window)
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                            act(event.start_position - bounds.origin, window, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

impl<T: InteractiveElement + ParentElement + Styled> ContextSheetExt for T {}

/// Render the same flat, callback-based commands as the desktop popup.
/// Labels and separators start a new group. A row without an action is information.
pub fn open_menu(header: SheetHeader, items: Vec<PopupMenuItem>, on_close: impl Fn(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    open_grouped_menu(header, |_| MenuSection::default(), items, on_close, window, cx);
}

/// How a section of a menu looks.
#[derive(Clone, Copy)]
pub struct MenuSection {
    /// The icon before the section's label.
    icon: Option<IconName>,
    /// How many things it lists, in a tag after the label.
    count: Option<usize>,
    /// Whether the rows that open something end in an arrow.
    arrows: bool,
    /// Whether the menu stays open once one of the rows is chosen.
    stays: bool,
}

impl Default for MenuSection {
    fn default() -> Self {
        Self { icon: None, count: None, arrows: true, stays: false }
    }
}

impl MenuSection {
    /// A section with `icon` before its label.
    pub fn of(icon: IconName) -> Self {
        Self { icon: Some(icon), ..Self::default() }
    }

    /// The section with a tag after its label saying it lists `count` things.
    pub fn counting(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// The section with no arrow at the end of its rows.
    pub fn without_arrows(mut self) -> Self {
        self.arrows = false;
        self
    }

    /// The section with rows that leave the menu open, for what shows above it.
    pub fn staying_open(mut self) -> Self {
        self.stays = true;
        self
    }
}

/// The tag of a section's count, as large as the sheet's text asks for.
fn sheet_count(count: usize) -> Div {
    count_tag(count).min_w(px(22.)).h(px(20.)).px(px(6.)).text_size(px(12.))
}

/// A menu whose sections look as `section` says for their labels.
pub fn open_grouped_menu(
    header: SheetHeader,
    section: impl Fn(&str) -> MenuSection + 'static,
    items: Vec<PopupMenuItem>,
    on_close: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_close = Rc::new(on_close);
    let close = on_close.clone();
    bottom_sheet(
        window,
        cx,
        move |cx| close(cx),
        move |window, cx| {
            let c = cx.theme().colors;
            let mut body = sheet_body();
            let mut rows: Vec<AnyElement> = Vec::new();
            let mut height = FOOT;
            let mut shown = MenuSection::default();
            for (ix, item) in items.iter().enumerate() {
                let (content, disabled, handler, checked) = match item {
                    PopupMenuItem::Separator | PopupMenuItem::Label(_) => {
                        if !rows.is_empty() {
                            body = body.child(sheet_group(std::mem::take(&mut rows), cx));
                            height += GAP;
                        }
                        shown = MenuSection::default();
                        if let PopupMenuItem::Label(label) = item {
                            shown = section(label);
                            body = body.child(sheet_heading(label.clone(), shown.icon, cx).children(shown.count.map(sheet_count)));
                            height += SECTION_HEIGHT + GAP;
                        }
                        continue;
                    }
                    PopupMenuItem::Item { icon, label, danger, disabled, handler, checked, .. } => {
                        let content = h_flex()
                            .gap(px(14.))
                            .items_center()
                            .text_color(if *danger {
                                c.danger
                            } else if *checked {
                                c.primary
                            } else {
                                c.foreground
                            })
                            .children(icon.clone().map(|icon| icon.with_size(px(20.)).mr_0()))
                            .child(div().flex_1().min_w_0().child(label.clone()));
                        (content.into_any_element(), *disabled, handler, *checked)
                    }
                    PopupMenuItem::ElementItem { render, disabled, handler, checked, .. } => {
                        (render(window, cx), *disabled, handler, *checked)
                    }
                    PopupMenuItem::Submenu { .. } => continue,
                };
                height += ROW_HEIGHT + if rows.is_empty() {
                    px(0.)
                } else {
                    px(1.)
                };
                let arrow = shown.arrows && matches!(item, PopupMenuItem::ElementItem { handler: Some(_), .. });
                let row = sheet_row()
                    .when(disabled, |d| d.opacity(0.5))
                    .when(checked, |row| row.text_color(c.primary).font_weight(FontWeight::SEMIBOLD))
                    .child(div().min_w_0().flex_1().child(content))
                    .when(checked, |row| {
                        let check = Icon::new(IconName::Check).with_size(px(22.)).text_color(c.primary);
                        row.child(div().id(("sheet-check", ix)).test_support().flex_none().child(check))
                    })
                    .when(arrow, |row| row.child(Icon::new(IconName::ChevronRight).with_size(px(16.)).text_color(c.muted_foreground)));
                let Some(handler) = handler.clone().filter(|_| !disabled) else {
                    rows.push(row.into_any_element());
                    continue;
                };
                let close = (!shown.stays).then(|| on_close.clone());
                let row = row
                    .id(("sheet-item", ix))
                    .role(Role::Button)
                    .when_some(
                        match item {
                            PopupMenuItem::Item { label, .. } => Some(label.clone()),
                            PopupMenuItem::ElementItem { accessibility_label, .. } => accessibility_label.clone(),
                            _ => None,
                        },
                        |row, label| row.aria_label(label),
                    )
                    .test_support();
                let row = div().child(row);
                rows.push(pressable(("sheet-action", ix), row, ROW_HEIGHT, c.foreground, move |event, window, cx| {
                    if let Some(close) = &close {
                        close_bottom_sheet(window, cx);
                        close(cx);
                    }
                    handler(event, window, cx);
                }));
            }
            if !rows.is_empty() {
                body = body.child(sheet_group(rows, cx));
            }
            (header.clone(), height, body)
        },
    );
}
