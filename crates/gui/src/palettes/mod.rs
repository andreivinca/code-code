//! What the palettes list: the contents of a [`Palette`](crate::ui::palette::Palette)
//! each, which yields what the user chose to whoever shows it.

pub mod commands;
pub mod flow;
pub mod implementations;
pub mod question;
pub mod quick_open;
pub mod references;
pub mod rename;

use std::path::Path;

use gpui_kit::component::command::CommandItem;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::*;

use code_code_core::paths;

use crate::ui::icons;
use crate::ui::palette::PaletteRow;

/// A row of a place in the code, `File.cs:12:5` and the text of its line, found by
/// its file, folder or text; choosing it yields `choice`.
pub(super) fn place_row<C>(path: &Path, line: u32, column: u32, text: &str, choice: C, cx: &App) -> PaletteRow<C> {
    let theme = cx.theme();
    let (fg, muted) = (theme.foreground, theme.muted_foreground);
    let name = paths::file_name(path);
    let (icon, color) = icons::file_icon(&name);
    let place = format!("{name}:{line}:{column}");
    let (text, folder) = (text.to_string(), path.display().to_string());
    let item = CommandItem::new().label(place.clone()).keywords(vec![text.clone(), folder]).child(move |_, _| {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(Icon::new(icon).small().text_color(color))
            .child(div().flex_none().text_color(fg).child(place.clone()))
            .child(div().min_w_0().truncate().text_sm().text_color(muted).child(text.clone()))
    });
    PaletteRow { item, choice }
}
