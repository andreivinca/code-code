//! What pasting text in a grid changes: its lines go in rows and their cells, separated by
//! tabs, in columns, as Copy writes them and spreadsheets do.

use anyhow::{Result, ensure};
use code_code_core::plugin::view::{Cell, Grid, RowState};
use code_code_core::workspace::GridEdit;

use super::selection::Selection;

/// The edits that paste `text` in `grid` where `selection` is. Whole rows go from the first
/// column on, others from the selected cell on, over the rows there and then in new ones;
/// what falls in a column that cannot be edited is left out. A text without tabs goes in the
/// selected cell as it is.
pub(super) fn edits(grid: &Grid, selection: &Selection, text: &str) -> Result<Vec<GridEdit>> {
    ensure!(grid.editable, "These rows cannot be edited");
    let selected = selection.chosen_rows().first().copied().filter(|row| *row < grid.rows.len());
    let (Some(top), Some((_, column))) = (selected, selection.cell) else {
        anyhow::bail!("Select the row or the cell to paste in");
    };
    let whole_rows = !selection.rows.is_empty();
    let text = text.trim_end_matches(['\r', '\n']);
    if !whole_rows && !text.contains('\t') {
        return Ok(vec![GridEdit::SetCell { row: top, column, value: Some(text.to_string()) }]);
    }

    let columns = grid.columns.len();
    let rows = pasted_rows(text, columns)?;
    let width = rows.first().map_or(0, Vec::len);
    let left = match whole_rows || width == columns {
        true => 0,
        false => column,
    };
    ensure!(left + width <= columns, "The pasted rows have {width} cells, more than the {} columns from the selected one on", columns - left);
    let mut edits = Vec::new();
    for (row, cells) in (top..).zip(rows) {
        match grid.rows.get(row) {
            Some(over) => ensure!(over.state != RowState::Deleted, "Row {} is deleted", row + 1),
            None => edits.push(GridEdit::AddRow),
        }
        let editable = (left..).zip(cells).filter(|(column, _)| grid.columns[*column].editable);
        edits.extend(editable.map(|(column, text)| GridEdit::SetCell { row, column, value: value(text) }));
    }
    ensure!(edits.iter().any(|edit| matches!(edit, GridEdit::SetCell { .. })), "There is nothing to paste in columns that can be edited");
    Ok(edits)
}

/// The cells of each row of `text`. Lines of different lengths are one row of all the
/// `columns` whose cells hold line breaks.
fn pasted_rows(text: &str, columns: usize) -> Result<Vec<Vec<&str>>> {
    let rows: Vec<Vec<&str>> = text.lines().map(|line| line.split('\t').collect()).collect();
    if rows.windows(2).all(|pair| pair[0].len() == pair[1].len()) {
        return Ok(rows);
    }
    let row: Vec<&str> = text.split('\t').collect();
    ensure!(row.len() == columns, "The pasted rows do not all have the same number of cells");
    Ok(vec![row])
}

/// What a pasted cell sets: no value for what a copied row shows for none.
fn value(text: &str) -> Option<String> {
    (text != Cell::null().shown()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, RowState};

    use super::super::selection::{RowPick, Selection};
    use super::edits;

    /// Two rows of an id the server fills in, a name and a note, and an added one.
    fn grid() -> Grid {
        let column = |name: &str, editable: bool| GridColumn { editable, ..GridColumn::new(name, "text") };
        let row = |cells: [&str; 3]| GridRow::new(cells.map(Cell::text).to_vec());
        let mut grid = Grid { columns: vec![column("id", false), column("name", true), column("note", true)], rows: vec![row(["1", "Ada", "x"]), row(["2", "Bob", "y"])], truncated: false, editable: true };
        grid.add_row().unwrap();
        grid
    }

    fn selected(at: (usize, usize), whole_row: bool) -> Selection {
        let mut selection = Selection::default();
        selection.select(at, whole_row, RowPick::Only);
        selection
    }

    /// The cells of `grid` once `text` is pasted at `selection`, as they show.
    fn pasted(mut grid: Grid, selection: &Selection, text: &str) -> anyhow::Result<Vec<Vec<String>>> {
        for edit in edits(&grid, selection, text)? {
            edit.apply(&mut grid)?;
        }
        Ok(grid.rows.iter().map(|row| row.cells.iter().map(|cell| cell.shown().to_string()).collect()).collect())
    }

    #[test]
    fn a_copied_row_fills_the_added_one_but_for_what_the_server_fills_in() {
        for selection in [selected((2, 1), true), selected((2, 1), false)] {
            let rows = pasted(grid(), &selection, "32\tGrace\tNULL\n").unwrap();
            assert_eq!(rows[2], ["NULL", "Grace", "NULL"]);
            assert_eq!(rows.len(), 3);
        }
    }

    #[test]
    fn rows_past_the_last_one_are_added() {
        let rows = pasted(grid(), &selected((2, 0), true), "7\tGrace\ta\r\n8\tLinus\tb\r\n").unwrap();
        assert_eq!(rows[2..], [["NULL", "Grace", "a"], ["NULL", "Linus", "b"]]);
    }

    #[test]
    fn fewer_cells_than_columns_start_at_the_selected_one() {
        assert_eq!(pasted(grid(), &selected((0, 1), false), "Grace\tz").unwrap()[0], ["1", "Grace", "z"]);
        let error = pasted(grid(), &selected((0, 2), false), "Grace\tz").unwrap_err().to_string();
        assert!(error.contains("2 cells"), "{error}");
    }

    #[test]
    fn a_text_without_tabs_goes_whole_in_the_cell() {
        assert_eq!(pasted(grid(), &selected((1, 2), false), "one\ntwo").unwrap()[1], ["2", "Bob", "one\ntwo"]);
    }

    #[test]
    fn a_row_keeps_the_line_breaks_of_its_cells() {
        assert_eq!(pasted(grid(), &selected((2, 0), true), "9\tGrace\tone\ntwo").unwrap()[2], ["NULL", "Grace", "one\ntwo"]);
        assert!(pasted(grid(), &selected((2, 0), true), "9\tGrace\n10").is_err());
    }

    #[test]
    fn nothing_is_pasted_without_a_row_to_paste_in() {
        assert!(edits(&grid(), &Selection::default(), "a\tb").is_err());
        assert!(edits(&grid(), &selected((3, 0), true), "a\tb").is_err());
        assert!(edits(&grid(), &selected((0, 0), true), "7").is_err());
        assert!(edits(&Grid { editable: false, ..grid() }, &selected((0, 1), false), "a").is_err());
        let mut deleted = grid();
        deleted.delete_rows(&[0]).unwrap();
        assert_eq!(deleted.rows[0].state, RowState::Deleted);
        assert!(edits(&deleted, &selected((0, 0), true), "1\ta\tb").is_err());
    }
}
