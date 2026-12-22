//! A grid of rows on the Results page: its columns wider than the screen scroll sideways
//! together, its rows are drawn as they come into view, and one of them shows whole, a
//! line for each column.

use std::ops::Range;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    UniformListScrollHandle, div, px, uniform_list,
};

use super::results::ResultsView;
use crate::phone::colors::Palette;
use crate::phone::ui;
use crate::tools::data::{Column, Row, View};

/// What a missing value is shown as.
const NULL: &str = "NULL";

/// The height of the columns' names, and of a row, as tall as a finger needs.
const ROW_HEIGHT: Pixels = px(44.);

/// How wide the rows' numbers are.
const NUMBER_WIDTH: Pixels = px(48.);

/// The room between a cell's text and its sides.
const CELL_PADDING: Pixels = px(8.);

/// How wide a column may be.
const COLUMN_WIDTHS: Range<Pixels> = px(72.)..px(260.);

/// About how wide a character of a cell is.
const CHAR_WIDTH: f32 = 8.;

/// How close to the last row read a row shown asks for those after it.
const READ_AHEAD: usize = 20;

/// The rows of a grid read so far, from its first.
pub(super) struct Grid {
    columns: Vec<Column>,
    rows: Vec<Row>,
    total: usize,
    widths: Vec<Pixels>,
    /// Where the user scrolled it, up and down and sideways.
    down: UniformListScrollHandle,
    across: ScrollHandle,
}

impl Grid {
    /// The grid `view` starts, with its first rows.
    pub(super) fn new(view: View) -> Self {
        let widths = widths(&view.columns, &view.rows);
        Self { columns: view.columns, rows: view.rows, total: view.total_rows, widths, down: UniformListScrollHandle::new(), across: ScrollHandle::new() }
    }

    /// The rows after those read so far.
    pub(super) fn extend(&mut self, view: View) {
        self.rows.extend(view.rows);
        self.total = view.total_rows;
    }

    pub(super) fn read(&self) -> usize {
        self.rows.len()
    }

    /// Whether showing `range` needs rows not read yet.
    fn wants_more(&self, range: &Range<usize>) -> bool {
        self.rows.len() < self.total && range.end + READ_AHEAD >= self.rows.len()
    }

    pub(super) fn render(&self, p: &Palette, cx: &mut Context<ResultsView>) -> AnyElement {
        let width = self.widths.iter().fold(NUMBER_WIDTH, |total, width| total + *width);
        let names = self.columns.iter().zip(&self.widths).map(|(column, width)| cell(*width, p).gap_1().child(div().flex_none().child(column.name.clone())).child(ui::detail(column.type_name.clone(), p.muted_foreground)));
        let header = h_flex().flex_none().h(ROW_HEIGHT).bg(p.elevated).text_sm().child(div().w(NUMBER_WIDTH).flex_none()).children(names);
        let view = cx.entity();
        let mut rows = uniform_list("grid-rows", self.rows.len(), move |range, _, cx| view.update(cx, |view, cx| view.rows(range, cx))).track_scroll(&self.down).flex_1().min_h_0();
        // Otherwise a finger moving sideways over the rows scrolls them down.
        rows.style().restrict_scroll_to_axis = Some(true);
        div()
            .id("grid")
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.across)
            .child(v_flex().w(width).min_w_full().h_full().child(header).child(rows))
            .test_support()
            .into_any_element()
    }

    /// Row `index`, its cells cut to their columns, showing whole once tapped.
    fn row(&self, index: usize, p: &Palette, cx: &mut Context<ResultsView>) -> Option<AnyElement> {
        let row = self.rows.get(index)?;
        let cells = row.cells.iter().zip(&self.widths).map(|(value, width)| {
            let text = value.as_deref().unwrap_or(NULL).lines().next().unwrap_or_default().to_owned();
            cell(*width, p).child(div().min_w_0().truncate().when(value.is_none(), |text| text.italic().text_color(p.muted_foreground)).child(text))
        });
        let number = div().w(NUMBER_WIDTH).flex_none().px(CELL_PADDING).child(ui::detail((index + 1).to_string(), p.muted_foreground));
        let row = h_flex()
            .id(("grid-row", index))
            .w_full()
            .h(ROW_HEIGHT)
            .border_t_1()
            .border_color(p.border)
            .text_sm()
            .cursor_pointer()
            .active(|row| row.bg(p.hover))
            .child(number)
            .children(cells)
            .on_click(cx.listener(move |view, _, _, cx| view.show_row(index, cx)))
            .test_support();
        Some(row.into_any_element())
    }

    /// Row `index` whole: each column's name over its value.
    pub(super) fn record(&self, index: usize, p: &Palette) -> Option<AnyElement> {
        let row = self.rows.get(index)?;
        let fields = self.columns.iter().zip(&row.cells).map(|(column, value)| {
            let kind = match column.key {
                true => format!("{} · {} · key", column.name, column.type_name),
                false => format!("{} · {}", column.name, column.type_name),
            };
            let value = match value {
                Some(value) => div().font_family(p.mono.clone()).child(value.clone()),
                None => div().italic().text_color(p.muted_foreground).child(NULL),
            };
            v_flex().px(p.gutter).py_3().gap_1().child(ui::detail(kind, p.muted_foreground)).child(value.text_sm()).into_any_element()
        });
        Some(ui::group(fields, p).id("row-fields").test_support().into_any_element())
    }
}

impl ResultsView {
    /// The rows `range` of the grid shown, those after them asked for as its end nears.
    fn rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let Some(grid) = self.grid() else {
            return Vec::new();
        };
        let wants_more = grid.wants_more(&range);
        let rows = range.filter_map(|index| grid.row(index, &p, cx)).collect();
        if wants_more {
            self.read_on(cx);
        }
        rows
    }
}

/// A place in a row `width` wide, a line from the one before.
fn cell(width: Pixels, p: &Palette) -> gpui_kit::Div {
    h_flex().w(width).h_full().flex_none().overflow_hidden().whitespace_nowrap().px(CELL_PADDING).border_l_1().border_color(p.border)
}

/// How wide each column is: as its name and type, or its longest cell among `rows`,
/// within [`COLUMN_WIDTHS`].
fn widths(columns: &[Column], rows: &[Row]) -> Vec<Pixels> {
    let width = |(index, column): (usize, &Column)| {
        let name = column.name.chars().count() + column.type_name.chars().count() + 1;
        let cells = rows.iter().filter_map(|row| row.cells.get(index)).map(|cell| cell.as_deref().unwrap_or(NULL).chars().count());
        let longest = cells.max().unwrap_or_default().max(name);
        (px(longest as f32 * CHAR_WIDTH) + CELL_PADDING * 2.).clamp(COLUMN_WIDTHS.start, COLUMN_WIDTHS.end)
    };
    columns.iter().enumerate().map(width).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of `total` rows, its first `read` read, each a number.
    fn grid(read: usize, total: usize) -> Grid {
        let rows = (0..read).map(|number| Row { cells: vec![Some(number.to_string())] }).collect();
        Grid::new(View { columns: vec![Column { name: "id".into(), type_name: "int".into(), key: true }], rows, total_rows: total, ..View::default() })
    }

    #[test]
    fn the_rows_after_those_read_are_wanted_near_the_end_until_all_are() {
        assert!(!grid(100, 250).wants_more(&(0..12)));
        assert!(grid(100, 250).wants_more(&(70..82)));
        assert!(!grid(100, 100).wants_more(&(88..100)));
    }

    #[test]
    fn a_column_is_as_wide_as_its_longest_text_within_reason() {
        let columns = ["id", "note"].map(|name| Column { name: name.into(), type_name: String::new(), key: false });
        let row = |note: &str| Row { cells: vec![None, Some(note.into())] };
        assert_eq!(widths(&columns, &[row("short")]), [COLUMN_WIDTHS.start, COLUMN_WIDTHS.start]);
        assert_eq!(widths(&columns, &[row("a note of twenty-six chars")])[1], px(26. * CHAR_WIDTH) + CELL_PADDING * 2.);
        assert_eq!(widths(&columns, &[row(&"long ".repeat(200))])[1], COLUMN_WIDTHS.end);
    }
}
