//! Phone menus share GPUI's modal sheet, Back handling and scrolling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenuItem, ShowContextMenu};
use gpui_kit::component::{ActiveTheme as _, Icon, Placement, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, DispatchPhase, FontWeight, HitboxBehavior, InteractiveElement, IntoElement, LongPressEvent, MouseButton,
    ParentElement, Pixels, Role, ScrollDelta, ScrollEvent, ScrollSource, StatefulInteractiveElement as _, Styled, TestSupportExt as _,
    TouchPhase, Window, canvas, div, px,
};

use super::sheet_style::{
    FOOT, GAP, HEADER_HEIGHT, ROW_HEIGHT, SECTION_HEIGHT, SheetHeader, sheet_body, sheet_group, sheet_heading, sheet_row,
};
use super::{pressable, swipe::Swipe};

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
}

impl Pull {
    /// GPUI sends the original touch position throughout a scroll. Decide
    /// ownership once, so reaching the top mid-scroll never closes the sheet.
    fn scroll(&mut self, event: &ScrollEvent, eligible: bool, height: Pixels, window: &mut Window, cx: &mut App) {
        let ScrollDelta::Pixels(delta) = event.delta else { return };
        if self.swipe.dismissing {
            cx.stop_propagation();
            return;
        }
        let mut phase = event.touch_phase;
        if phase == TouchPhase::Started {
            self.gesture = if eligible { Gesture::Pending } else { Gesture::Idle };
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
                    let active = window.has_active_sheet(cx);
                    started_on_sheet.read(cx).set(active);
                } else if started_on_sheet.read(cx).get() && !window.has_active_sheet(cx) {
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
    window.open_sheet_at(Placement::Bottom, cx, move |sheet, window, cx| {
        let (title, body_height, body) = build(window, cx);
        // GPUI adds a 1px top border and half a rem on each side of the title bar.
        let height = HEADER_HEIGHT + px(35.) + window.rem_size() + body_height;
        let insets = window.insets().effective();
        let bottom = window.viewport_size().height - insets.bottom;
        let height = height.min((bottom - insets.top).max(px(0.)) * 0.9);
        let offset = pull.borrow().swipe.offset(height, window, cx);
        if pull.borrow().swipe.dismissing && offset >= height {
            let close = on_close.clone();
            window.defer(cx, move |window, cx| {
                window.close_sheet(cx);
                close(cx);
            });
        }
        // The sheet owns its private scroll handle. Compare the first
        // child's top to the viewport clip after GPUI applies the scroll.
        let at_top = Rc::new(Cell::new(false));
        let probe = at_top.clone();
        let start = canvas(
            move |bounds, window, _| {
                probe.set(bounds.top() >= window.content_mask().bounds.top() - px(0.5));
            },
            |_, _, _, _| {},
        )
        .flex_none()
        .h_0();
        let pull = pull.clone();
        let capture = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch || window.has_active_dialog(cx) {
                        return;
                    }
                    let y = event.position.y;
                    let eligible = y >= bottom - height + offset && y <= bottom && (y <= bounds.bottom() || at_top.get());
                    pull.borrow_mut().scroll(event, eligible, height, window, cx);
                });
            },
        )
        .absolute()
        .inset_0();
        let colors = cx.theme().colors;
        // The title slot ends before GPUI's close button and starts one
        // rem from the edge. Center the handle on the whole sheet.
        let width = window.viewport_size().width - insets.left - insets.right;
        let title = div()
            .relative()
            .flex_1()
            .min_w_0()
            .pt(px(24.))
            .pb(px(10.))
            .text_size(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .absolute()
                    .id("sheet-handle")
                    .test_support()
                    .top(px(15.) - window.rem_size() / 2.)
                    .left((width - px(32.)) / 2. - window.rem_size())
                    .w(px(32.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(colors.muted_foreground.opacity(0.45)),
            )
            .child(title.render(cx))
            .child(capture);
        let close = on_close.clone();
        sheet
            .title(title)
            .resizable(false)
            .bg(colors.sidebar)
            .border_color(colors.sidebar)
            .rounded_t(px(28.))
            .size(height)
            .mb(-offset)
            .on_close(move |_, _, cx| close(cx))
            .child(start)
            .child(body)
    });
}

/// Long press on touch, secondary click or the context-menu key with a keyboard.
pub trait ContextSheetExt: InteractiveElement + ParentElement + Styled + Sized {
    fn context_sheet(self, show: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let show = Rc::new(show);
        let (keyboard, mouse) = (show.clone(), show.clone());
        self.relative()
            .on_action(move |_: &ShowContextMenu, window, cx| keyboard(window, cx))
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                mouse(window, cx);
            })
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    move |_, hit, window, _| {
                        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                            if phase.bubble() && event.phase == TouchPhase::Started && !window.default_prevented() && hit.is_hovered(window)
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                                show(window, cx);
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
    open_grouped_menu(header, |_| None, items, on_close, window, cx);
}

/// A menu with icons for its section labels.
pub fn open_grouped_menu(
    header: SheetHeader,
    section_icon: impl Fn(&str) -> Option<IconName> + 'static,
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
            for (ix, item) in items.iter().enumerate() {
                let (content, disabled, handler) = match item {
                    PopupMenuItem::Separator | PopupMenuItem::Label(_) => {
                        if !rows.is_empty() {
                            body = body.child(sheet_group(std::mem::take(&mut rows), cx));
                            height += GAP;
                        }
                        if let PopupMenuItem::Label(label) = item {
                            body = body.child(sheet_heading(label.clone(), section_icon(label), cx));
                            height += SECTION_HEIGHT + GAP;
                        }
                        continue;
                    }
                    PopupMenuItem::Item { icon, label, danger, disabled, handler, .. } => {
                        let content = h_flex()
                            .gap(px(14.))
                            .items_center()
                            .text_color(if *danger { c.danger } else { c.foreground })
                            .children(icon.clone().map(|icon| icon.with_size(px(20.))))
                            .child(div().flex_1().min_w_0().child(label.clone()));
                        (content.into_any_element(), *disabled, handler)
                    }
                    PopupMenuItem::ElementItem { render, disabled, handler, .. } => (render(window, cx), *disabled, handler),
                    PopupMenuItem::Submenu { .. } => continue,
                };
                height += ROW_HEIGHT + if rows.is_empty() { px(0.) } else { px(1.) };
                let opens = matches!(item, PopupMenuItem::ElementItem { handler: Some(_), .. });
                let row = sheet_row()
                    .when(disabled, |d| d.opacity(0.5))
                    .child(div().min_w_0().flex_1().child(content))
                    .when(opens, |row| row.child(Icon::new(IconName::ChevronRight).with_size(px(16.)).text_color(c.muted_foreground)));
                let Some(handler) = handler.clone().filter(|_| !disabled) else {
                    rows.push(row.into_any_element());
                    continue;
                };
                let close = on_close.clone();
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
                    window.close_sheet(cx);
                    close(cx);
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
