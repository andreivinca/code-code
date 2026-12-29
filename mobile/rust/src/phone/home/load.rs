//! How busy a machine is, in full: the sheet its bars open, with what is used of each of its
//! parts and, at its top, the button that has the machine measure itself again. It follows the machine
//! while it is open.

use agent_chat_ui::spinner::Spinner;
use code_code_core::plugin::remote::LoadBar;
use code_code_touch_kit::{SheetHeader, bottom_sheet, sheet_body, sheet_group, sheet_row};
use code_code_view_ui::load_color;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window, div, px, relative,
};

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::ui;

/// The height of the row of a machine's part.
const PART_HEIGHT: Pixels = px(64.);

/// The height of the bar under a part's name.
const BAR_HEIGHT: Pixels = px(6.);

/// The space under the parts.
const FOOT: Pixels = px(16.);

/// The size of the icon of the button that measures again.
const REFRESH_ICON: Pixels = px(18.);

/// Show how busy `machine` is.
pub(super) fn open(machine: &Entity<Machine>, window: &mut Window, cx: &mut App) {
    let name = SharedString::from(machine.read(cx).name());
    let parts = machine.read(cx).connection().load().map_or(0, |load| load.bars().count());
    let height = PART_HEIGHT * parts as f32 + FOOT;
    let details = cx.new(|cx| LoadDetails { machine: machine.clone(), _changes: cx.observe(machine, |_, _, cx| cx.notify()) });
    let machine = machine.clone();
    bottom_sheet(window, cx, |_| {}, move |_, _| {
        let machine = machine.clone();
        let header = SheetHeader::named(name.clone()).end(move |cx| refresh_button(&machine, cx));
        (header, height, details.clone())
    });
}

/// What the sheet shows.
struct LoadDetails {
    machine: Entity<Machine>,
    _changes: Subscription,
}

/// The button that has `machine` measure itself again, a spinner in it until it did.
fn refresh_button(machine: &Entity<Machine>, cx: &App) -> AnyElement {
    let p = Palette::of(cx);
    let refreshing = machine.read(cx).connection().is_refreshing_load();
    let drawing = match refreshing {
        true => Spinner::new().with_size(REFRESH_ICON).color(p.muted_foreground).into_any_element(),
        false => Icon::new(IconName::RefreshCw).with_size(REFRESH_ICON).text_color(p.foreground).into_any_element(),
    };
    let machine = machine.clone();
    let button = ui::drawn_action("refresh-load", drawing, "Refresh", &p, move |_, _, cx| {
        if !refreshing {
            machine.update(cx, |machine, cx| machine.refresh_load(cx));
        }
    });
    button.into_any_element()
}

/// The row of the part `bar` is of: its name, how much of it is used, and that as a bar.
fn part(bar: LoadBar, p: &Palette) -> AnyElement {
    let used = bar.usage.map(|usage| usage.describe());
    let label = format!("{} {}%", bar.name, bar.percent);
    let filled = div().h_full().w(relative(f32::from(bar.percent) / 100.)).rounded_full().bg(load_color(bar, p.foreground));
    let words = h_flex()
        .w_full()
        .gap_2()
        .child(div().font_weight(FontWeight::MEDIUM).child(bar.name))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.muted_foreground).children(used))
        .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}%", bar.percent)));
    sheet_row()
        .id(SharedString::from(format!("load-part-{}", bar.name)))
        .aria_label(label)
        .test_support()
        .h(PART_HEIGHT)
        .child(v_flex().w_full().gap_2().child(words).child(div().w_full().h(BAR_HEIGHT).rounded_full().bg(p.foreground.opacity(0.15)).child(filled)))
        .into_any_element()
}

impl Render for LoadDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let parts = match self.machine.read(cx).connection().load() {
            Some(load) => sheet_group(load.bars().map(|bar| part(bar, &p)), cx),
            None => ui::note("The machine isn't connected", p.muted_foreground, &p),
        };
        sheet_body().text_color(p.foreground).child(parts)
    }
}
