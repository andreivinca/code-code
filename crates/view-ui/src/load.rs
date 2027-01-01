//! How busy a machine is: an upright bar for each of its parts, in place of the icon on its
//! row, and each part in full.

use std::f32::consts::TAU;
use std::time::Duration;

use code_code_core::plugin::remote::{LoadBar, MachineLoad};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const BAR_WIDTH: Pixels = px(4.);
const BAR_HEIGHT: Pixels = px(14.);

/// The height of the bar that lies under a part's name.
const PART_BAR_HEIGHT: Pixels = px(6.);

/// The radius of a bar's corners, and of its filled part's.
const BAR_RADIUS: Pixels = px(1.);

/// The least of a bar that is filled, so that one of a part at rest still shows.
const LEAST_FILLED: Pixels = px(2.);

/// The space between two bars.
const GAP: Pixels = px(3.);

/// How strong the part of a bar that is not filled is, beside the filled one.
const TRACK_OPACITY: f32 = 0.25;

/// The same of the bar under a part's name.
const PART_TRACK_OPACITY: f32 = 0.15;

/// The color of the filled part of a bar nearly used up.
const NEARLY_USED_UP: u32 = 0xef5d67;

/// How long the bars take to rise and fall once while the machine measures itself again.
const WAVE: Duration = Duration::from_millis(800);

/// How much of a wave each bar is behind the one before it.
const WAVE_STEP: f32 = 0.2;

/// How strong the bars are while the machine measures itself again, for a user who wants
/// no motion.
const STILL_OPACITY: f32 = 0.4;

/// The bars of `load`, filled from the bottom with `color`, one nearly used up in red. While
/// `refreshing`, they rise and fall one after the other instead.
pub fn load_bars(load: &MachineLoad, refreshing: bool, color: Hsla, cx: &App) -> Div {
    let still = cx.reduce_motion();
    let bars = load.bars().enumerate().map(|(ix, bar)| {
        let level = div().w_full().h(relative(f32::from(bar.percent) / 100.)).min_h(LEAST_FILLED).rounded(BAR_RADIUS).bg(load_color(bar, color));
        let level = match refreshing && !still {
            true => level.bg(color).with_animation(("load-wave", ix), Animation::new(WAVE).repeat(), move |level, at| level.h(relative(wave(at, ix)))).into_any_element(),
            false => level.into_any_element(),
        };
        div().flex().flex_col().justify_end().w(BAR_WIDTH).h(BAR_HEIGHT).rounded(BAR_RADIUS).bg(color.opacity(TRACK_OPACITY)).child(level)
    });
    h_flex().flex_none().gap(GAP).when(refreshing && still, |bars| bars.opacity(STILL_OPACITY)).children(bars)
}

/// The part of a machine `bar` is of, in full: its name, how much of it is used, in `muted`, and
/// the percents, over that as a bar, filled with `color`, or in red once it is nearly used up.
pub fn load_part(bar: LoadBar, color: Hsla, muted: Hsla) -> Div {
    let used = bar.usage.map(|usage| usage.describe());
    let filled = div().h_full().w(relative(f32::from(bar.percent) / 100.)).rounded_full().bg(load_color(bar, color));
    let words = h_flex()
        .w_full()
        .gap_2()
        .child(div().font_weight(FontWeight::MEDIUM).child(bar.name))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(muted).children(used))
        .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}%", bar.percent)));
    v_flex().w_full().gap_2().child(words).child(div().w_full().h(PART_BAR_HEIGHT).rounded_full().bg(color.opacity(PART_TRACK_OPACITY)).child(filled))
}

/// The color of the filled part of `bar`: `color`, or red once it is nearly used up.
fn load_color(bar: LoadBar, color: Hsla) -> Hsla {
    match bar.is_high() {
        true => rgb(NEARLY_USED_UP).into(),
        false => color,
    }
}

/// How much of the bar `ix` is filled `at` this part of a wave.
fn wave(at: f32, ix: usize) -> f32 {
    (1. - ((at - ix as f32 * WAVE_STEP) * TAU).cos()) / 2.
}
