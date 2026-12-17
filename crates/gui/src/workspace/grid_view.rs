//! The views plugins show in a tab of the editor or of the bottom panel (a query's
//! results, a table's rows to edit, its design): a grid of rows under columns, or text.
//! The grid is drawn from the workspace's state; this keeps what is the window's own:
//! the cell and the rows selected, and the cell being typed in. An editable grid marks its changed,
//! added and deleted rows until they are applied or reverted.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{Cell, Grid, GridColumn, RowState, View, ViewBody};
use code_code_core::workspace::{Command, GridEdit, Reply, ViewTarget};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::button::Button;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::WorkspaceView;
use crate::theme;
use crate::ui::{buttons, prompts};

/// The height of a row of a grid.
const ROW_HEIGHT: Pixels = px(24.);
/// The width of the column of row numbers.
const NUMBER_WIDTH: Pixels = px(48.);
/// About how wide a character of a cell is.
const CHAR_WIDTH: f32 = 7.5;
/// How narrow and how wide a column starts.
const COLUMN_WIDTHS: Range<f32> = 60.0..360.0;
/// How many rows the widths of the columns are measured on.
const MEASURED_ROWS: usize = 100;

/// What the window keeps of one grid.
pub(super) struct GridUi {
    selection: Selection,
    /// The cell being typed in.
    editing: Option<CellEditor>,
    focus: FocusHandle,
    /// Up and down through the rows.
    scroll: UniformListScrollHandle,
    /// Across the columns, when they are wider than the view.
    columns_scroll: ScrollHandle,
}

/// What is selected in a grid: a cell, and rows.
#[derive(Default)]
struct Selection {
    /// The cell selected: its row and column.
    cell: Option<(usize, usize)>,
    /// The rows selected whole (their numbers clicked, or picked with Shift or Ctrl); empty
    /// while only the cell is.
    rows: BTreeSet<usize>,
    /// The row a range of rows picked with Shift starts from.
    anchor: usize,
}

impl Selection {
    /// The rows Delete and Copy act on: those selected whole, else the selected cell's.
    fn chosen_rows(&self) -> Vec<usize> {
        match self.rows.is_empty() {
            true => self.cell.map(|(row, _)| row).into_iter().collect(),
            false => self.rows.iter().copied().collect(),
        }
    }

    /// Select the cell `at`, and its row as `pick` says; `whole_row` when the row's number
    /// was clicked.
    fn select(&mut self, at: (usize, usize), whole_row: bool, pick: RowPick) {
        let row = at.0;
        match pick {
            RowPick::Range => {
                self.rows = (self.anchor.min(row)..=self.anchor.max(row)).collect();
            }
            RowPick::Toggle => {
                if self.rows.is_empty()
                    && let Some((current, _)) = self.cell
                {
                    self.rows.insert(current);
                }
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = row;
            }
            RowPick::Only => {
                self.rows = match whole_row {
                    true => BTreeSet::from([row]),
                    false => BTreeSet::new(),
                };
                self.anchor = row;
            }
        }
        self.cell = Some(at);
    }

    /// Select every one of `count` rows.
    fn select_all(&mut self, count: usize) {
        self.rows = (0..count).collect();
        self.anchor = 0;
    }
}

/// How a click or a key picks rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowPick {
    /// Only the row clicked, or none when a cell was.
    Only,
    /// The rows from the anchor to this one (Shift).
    Range,
    /// This row too, or no longer (Ctrl).
    Toggle,
}

impl RowPick {
    fn of(modifiers: Modifiers) -> Self {
        if modifiers.shift {
            RowPick::Range
        } else if modifiers.control || modifiers.platform {
            RowPick::Toggle
        } else {
            RowPick::Only
        }
    }
}

/// The text box over a cell being typed in.
struct CellEditor {
    row: usize,
    column: usize,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// The grids of the views open in the window, by view.
#[derive(Default)]
pub(super) struct GridUis(HashMap<ViewTarget, GridUi>);

impl GridUis {
    /// Keep one for each of `targets`, the views open now.
    pub(super) fn sync(&mut self, targets: &[ViewTarget], cx: &mut App) {
        self.0.retain(|target, _| targets.contains(target));
        for target in targets {
            self.0.entry(*target).or_insert_with(|| GridUi { selection: Selection::default(), editing: None, focus: cx.focus_handle(), scroll: UniformListScrollHandle::new(), columns_scroll: ScrollHandle::new() });
        }
    }
}

impl WorkspaceView {
    /// The views open in the editor, and the results under the queries that ran.
    pub(super) fn view_targets(&self) -> Vec<ViewTarget> {
        let workspace = self.model.read();
        let documents = workspace.docs().iter().filter(|doc| doc.view().is_some()).map(|doc| ViewTarget::Document(doc.id()));
        let results = workspace.docs().iter().flat_map(|doc| doc.results().iter()).map(|result| ViewTarget::Result(result.id));
        documents.chain(results).collect()
    }

    /// Draw the view `target`: its toolbar when its grid is edited or it can be read
    /// again, its grid or text, and its status.
    pub(super) fn render_view(&self, target: ViewTarget, cx: &mut Context<Self>) -> AnyElement {
        let workspace = self.model.read();
        let Some(view) = workspace.view_at(target) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let toolbar = self.render_view_toolbar(target, view, cx);
        let body = match &view.body {
            ViewBody::Grid(grid) => self.render_grid(target, grid, cx),
            ViewBody::Text(text) => render_text(target, text, cx),
        };
        let pending = view.grid().map_or(0, Grid::change_count);
        let status = match (&view.error, pending) {
            (Some(error), _) => div().text_color(rgb(theme::ERROR)).child(error.clone()),
            (None, 0) => div().child(view.status.clone()),
            (None, count) => div().child(format!("{} · {count} rows changed, not applied yet", view.status)),
        };
        v_flex()
            .size_full()
            .children(toolbar)
            .child(div().flex_1().min_h_0().child(body))
            .child(h_flex().flex_none().h(px(24.)).px_2().border_t_1().border_color(border).text_xs().text_color(muted).child(status.truncate()))
            .into_any_element()
    }

    /// The buttons over a view: an editable grid's edits on the left; on the right, a
    /// grid's exports and a document's Refresh.
    fn render_view_toolbar(&self, target: ViewTarget, view: &View, cx: &mut Context<Self>) -> Option<Div> {
        let grid = view.grid().is_some();
        let editable = view.grid().is_some_and(|grid| grid.editable);
        let refreshable = matches!(target, ViewTarget::Document(_));
        if !grid && !refreshable {
            return None;
        }
        let muted = cx.theme().muted_foreground;
        let pending = view.grid().map_or(0, Grid::change_count);
        let border = cx.theme().border;
        let edit = |edit: GridEdit| move |this: &mut Self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>| this.send(Command::EditGrid { target, edit: edit.clone() }, window, cx);
        let toolbar = h_flex()
            .flex_none()
            .h(px(32.))
            .px_1()
            .gap_0p5()
            .border_b_1()
            .border_color(border)
            .when(editable, |el| {
                el.child(buttons::icon_button("grid-add-row", IconName::ListPlus, "Add Row", cx).on_click(cx.listener(edit(GridEdit::AddRow))))
                    .child(buttons::icon_button("grid-delete-row", IconName::Trash, "Delete the Selected Rows (Delete)", cx).on_click(cx.listener(move |this, _, window, cx| this.delete_selected_rows(target, window, cx))))
                    .child(buttons::icon_button("grid-revert", IconName::Undo2, "Revert All Changes", cx).on_click(cx.listener(edit(GridEdit::Revert))))
                    .child(buttons::icon_button("grid-preview", IconName::ScrollText, "Show the Statements That Apply the Changes", cx).on_click(cx.listener(move |this, _, window, cx| this.preview_changes(target, window, cx))))
                    .child(
                        buttons::ghost_button(Button::new("grid-apply"), cx)
                            .icon(IconName::Check)
                            .label(format!("Apply ({pending})"))
                            .disabled(pending == 0)
                            .tooltip("Apply the changes to the database, all or none")
                            .on_click(cx.listener(move |this, _, window, cx| this.send(Command::ApplyChanges { target }, window, cx))),
                    )
            })
            .child(div().flex_1())
            .when(grid, |el| {
                let export = |format: ExportFormat, label: &'static str, tooltip: &'static str| {
                    buttons::ghost_button(Button::new(label), cx).label(label).tooltip(tooltip).on_click(cx.listener(move |this, _, window, cx| this.export_view(target, format, window, cx)))
                };
                el.child(div().text_xs().text_color(muted).child("Export"))
                    .child(export(ExportFormat::Csv, "CSV", "Save the Rows as CSV..."))
                    .child(export(ExportFormat::Json, "JSON", "Save the Rows as JSON..."))
                    .child(export(ExportFormat::Text, "Text", "Save the Rows as Text in Columns, Each Underlined with Dashes..."))
            })
            .when(refreshable, |el| el.child(buttons::icon_button("grid-refresh", IconName::RefreshCw, "Refresh", cx).on_click(cx.listener(move |this, _, window, cx| this.send(Command::RefreshView { target }, window, cx)))));
        Some(toolbar)
    }

    /// The header and the rows of `grid`, wider than the view when they need to be.
    fn render_grid(&self, target: ViewTarget, grid: &Grid, cx: &mut Context<Self>) -> AnyElement {
        let Some(ui) = self.grids.0.get(&target) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (muted, border, header_bg) = (theme.muted_foreground, theme.border, theme.sidebar);
        let widths = column_widths(grid);
        let total = NUMBER_WIDTH + widths.iter().copied().fold(px(0.), |total, width| total + width);
        let header = h_flex()
            .flex_none()
            .h(ROW_HEIGHT)
            .bg(header_bg)
            .border_b_1()
            .border_color(border)
            .text_xs()
            .child(div().w(NUMBER_WIDTH).flex_none())
            .children(grid.columns.iter().zip(&widths).map(|(column, width)| header_cell(column, *width, muted, border)));
        let entity = cx.entity();
        let rows = uniform_list(element_id("grid-rows", target), grid.rows.len(), move |range, _, cx| entity.update(cx, |this, cx| this.render_grid_rows(target, range, cx)))
            .track_scroll(&ui.scroll)
            .flex_1()
            .min_h_0();
        let menu = cx.weak_entity();
        let columns = div()
            .id(element_id("grid-columns", target))
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&ui.columns_scroll)
            .child(v_flex().w(total).h_full().text_sm().child(header).child(rows));
        div()
            .id(element_id("grid", target))
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&ui.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| this.grid_key(target, event, window, cx)))
            .child(columns)
            .vertical_scrollbar(&ui.scroll)
            .horizontal_scrollbar(&ui.columns_scroll)
            .context_menu(move |popup, _, _| grid_menu(popup, target, menu.clone()))
            .into_any_element()
    }

    /// The rows at `range` of the grid of view `target`.
    fn render_grid_rows(&mut self, target: ViewTarget, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let workspace = self.model.read();
        let Some(grid) = workspace.view_at(target).and_then(View::grid) else {
            return Vec::new();
        };
        let Some(ui) = self.grids.0.get(&target) else {
            return Vec::new();
        };
        let theme = cx.theme();
        let colors = RowColors { muted: theme.muted_foreground, border: theme.border, hover: theme.list_hover, selection: theme.selection };
        let widths = column_widths(grid);
        range
            .filter_map(|row| grid.rows.get(row).map(|grid_row| (row, grid_row)))
            .map(|(row, grid_row)| {
                let tint = match grid_row.state {
                    RowState::Added => Some(rgb(theme::ADDED)),
                    RowState::Deleted => Some(rgb(theme::DELETED)),
                    RowState::Changed | RowState::Unchanged => None,
                };
                let row_selected = ui.selection.rows.contains(&row);
                let column = ui.selection.cell.map_or(0, |(_, column)| column);
                let number = div()
                    .w(NUMBER_WIDTH)
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_1()
                    .text_xs()
                    .text_color(colors.muted)
                    .child((row + 1).to_string())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| this.select_cell(target, (row, column), true, RowPick::of(event.modifiers), window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| this.select_for_menu(target, (row, column), true, window, cx)));
                let cells = grid_row.cells.iter().enumerate().zip(&widths).map(|((column, cell), width)| {
                    let selected = ui.selection.cell == Some((row, column));
                    let editing = ui.editing.as_ref().filter(|editor| editor.row == row && editor.column == column).map(|editor| editor.input.clone());
                    let changed = grid_row.is_changed(column);
                    let numeric = grid.columns.get(column).is_some_and(|c| c.numeric);
                    let deleted = grid_row.state == RowState::Deleted;
                    self.render_cell(target, (row, column), cell, CellLook { width: *width, selected, changed, numeric, deleted, colors }, editing, cx)
                });
                h_flex()
                    .id(("grid-row", row))
                    .h(ROW_HEIGHT)
                    .w_full()
                    .border_b_1()
                    .border_color(colors.border)
                    .when_some(tint, |el, tint| el.bg(Hsla::from(tint).opacity(0.14)))
                    .when(row_selected, |el| el.bg(colors.selection))
                    .when(!row_selected, |el| el.hover(|style| style.bg(colors.hover)))
                    .child(number)
                    .children(cells)
                    .into_any_element()
            })
            .collect()
    }

    /// One cell: its text (`NULL` dimmed), or the box it is typed in.
    fn render_cell(&self, target: ViewTarget, at: (usize, usize), cell: &Cell, look: CellLook, editing: Option<Entity<InputState>>, cx: &mut Context<Self>) -> AnyElement {
        let accent: Hsla = rgb(theme::ACCENT).into();
        let base = div().id(("grid-cell", at.1)).w(look.width).h_full().flex_none().px_1().flex().items_center().border_r_1().border_color(look.colors.border);
        if let Some(input) = editing {
            let escape = cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.cancel_cell_edit(target, window, cx);
                }
            });
            return base.px_0().capture_key_down(escape).child(Input::new(&input).focus_bordered(false).h(ROW_HEIGHT).text_sm()).into_any_element();
        }
        let modified: Hsla = rgb(theme::MODIFIED).into();
        base.when(look.selected, |el| el.border_1().border_color(accent))
            .when(look.changed, |el| el.bg(modified.opacity(0.18)))
            .when(look.numeric, |el| el.justify_end())
            .when(look.deleted, |el| el.line_through())
            .when(cell.null, |el| el.italic().text_color(look.colors.muted))
            .child(div().truncate().child(cell.shown().replace('\n', " ")))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let pick = RowPick::of(event.modifiers);
                    this.select_cell(target, at, false, pick, window, cx);
                    if event.click_count >= 2 && pick == RowPick::Only {
                        this.start_cell_edit(target, window, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| this.select_for_menu(target, at, false, window, cx)))
            .into_any_element()
    }

    /// Select the cell `at`, and rows as `pick` says; `whole_row` when its row's number was clicked.
    fn select_cell(&mut self, target: ViewTarget, at: (usize, usize), whole_row: bool, pick: RowPick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ui) = self.grids.0.get_mut(&target) else {
            return;
        };
        if ui.editing.as_ref().is_some_and(|editor| (editor.row, editor.column) != at) {
            self.commit_cell_edit(target, window, cx);
        }
        let Some(ui) = self.grids.0.get_mut(&target) else {
            return;
        };
        ui.selection.select(at, whole_row, pick);
        if ui.editing.is_none() {
            ui.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Select what a right-click on `at` acts on: the rows selected when it is one of them,
    /// else the cell (and its row, for a row's number).
    fn select_for_menu(&mut self, target: ViewTarget, at: (usize, usize), whole_row: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.grids.0.get(&target).is_some_and(|ui| ui.selection.rows.contains(&at.0)) {
            return;
        }
        self.select_cell(target, at, whole_row, RowPick::Only, window, cx);
    }

    /// The keys of a grid: the arrows move the selection (Shift+Up and Shift+Down pick
    /// rows), Ctrl+A picks every row, Enter or F2 type in the cell, Delete deletes the rows,
    /// Ctrl+0 empties the cell (no value), Ctrl+C copies the rows or the cell.
    fn grid_key(&mut self, target: ViewTarget, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ui) = self.grids.0.get(&target) else {
            return;
        };
        if ui.editing.is_some() {
            return;
        }
        let (rows, columns) = {
            let workspace = self.model.read();
            workspace.view_at(target).and_then(View::grid).map_or((0, 0), |grid| (grid.rows.len(), grid.columns.len()))
        };
        let (row, column) = ui.selection.cell.unwrap_or((0, 0));
        let control = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let key = event.keystroke.key.as_str();
        let pick = match event.keystroke.modifiers.shift && matches!(key, "up" | "down") {
            true => RowPick::Range,
            false => RowPick::Only,
        };
        let moved = match key {
            "up" => Some((row.saturating_sub(1), column)),
            "down" => Some(((row + 1).min(rows.saturating_sub(1)), column)),
            "left" => Some((row, column.saturating_sub(1))),
            "right" => Some((row, (column + 1).min(columns.saturating_sub(1)))),
            "enter" | "f2" => {
                self.start_cell_edit(target, window, cx);
                None
            }
            "delete" => {
                self.delete_selected_rows(target, window, cx);
                None
            }
            "a" if control => {
                self.select_all_rows(target, rows, cx);
                None
            }
            "0" if control => {
                self.set_selected_cell(target, None, window, cx);
                None
            }
            "c" if control => {
                self.copy_selection(target, false, cx);
                None
            }
            _ => return,
        };
        cx.stop_propagation();
        if let (Some(at), Some(ui)) = (moved.filter(|_| rows > 0 && columns > 0), self.grids.0.get_mut(&target)) {
            ui.selection.select(at, false, pick);
            ui.scroll.scroll_to_item(at.0, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Type in the selected cell, when its column can be edited.
    fn start_cell_edit(&mut self, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, column)) = self.grids.0.get(&target).and_then(|ui| ui.selection.cell) else {
            return;
        };
        let text = {
            let workspace = self.model.read();
            let Some(grid) = workspace.view_at(target).and_then(View::grid) else {
                return;
            };
            let editable = grid.editable && grid.columns.get(column).is_some_and(|c| c.editable) && grid.rows.get(row).is_some_and(|r| r.state != RowState::Deleted);
            if !editable {
                return;
            }
            grid.rows[row].cells.get(column).map(|cell| cell.text.clone()).unwrap_or_default()
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let subscription = cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_cell_edit(target, window, cx),
            InputEvent::Blur => this.commit_cell_edit(target, window, cx),
            InputEvent::Change | InputEvent::Focus => {}
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        if let Some(ui) = self.grids.0.get_mut(&target) {
            ui.editing = Some(CellEditor { row, column, input, _subscription: subscription });
        }
        cx.notify();
    }

    /// Set the cell typed in to what was typed.
    fn commit_cell_edit(&mut self, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.grids.0.get_mut(&target).and_then(|ui| ui.editing.take()) else {
            return;
        };
        let value = editor.input.read(cx).value().to_string();
        let unchanged = {
            let workspace = self.model.read();
            let cell = workspace.view_at(target).and_then(View::grid).and_then(|grid| grid.rows.get(editor.row)).and_then(|row| row.cells.get(editor.column).cloned());
            cell.is_some_and(|cell| !cell.null && cell.text == value)
        };
        if !unchanged {
            self.send(Command::EditGrid { target, edit: GridEdit::SetCell { row: editor.row, column: editor.column, value: Some(value) } }, window, cx);
        }
        if let Some(ui) = self.grids.0.get(&target) {
            ui.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn cancel_cell_edit(&mut self, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ui) = self.grids.0.get_mut(&target) {
            ui.editing = None;
            ui.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Set the selected cell to `value`; `None` is no value (`NULL`).
    fn set_selected_cell(&mut self, target: ViewTarget, value: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((row, column)) = self.grids.0.get(&target).and_then(|ui| ui.selection.cell) {
            self.send(Command::EditGrid { target, edit: GridEdit::SetCell { row, column, value } }, window, cx);
        }
    }

    /// Select every row of the grid, which has `count`.
    fn select_all_rows(&mut self, target: ViewTarget, count: usize, cx: &mut Context<Self>) {
        if let Some(ui) = self.grids.0.get_mut(&target) {
            ui.selection.select_all(count);
            cx.notify();
        }
    }

    /// Delete the selected rows, or the selected cell's.
    fn delete_selected_rows(&mut self, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ui) = self.grids.0.get_mut(&target) else {
            return;
        };
        let rows = ui.selection.chosen_rows();
        ui.selection.rows.clear();
        if !rows.is_empty() {
            self.send(Command::EditGrid { target, edit: GridEdit::DeleteRows { rows } }, window, cx);
        }
    }

    /// Copy the selected rows, their cells separated by tabs, with the column names first
    /// when `header` is set; else the selected cell's text.
    fn copy_selection(&self, target: ViewTarget, header: bool, cx: &mut Context<Self>) {
        let Some(ui) = self.grids.0.get(&target) else {
            return;
        };
        let workspace = self.model.read();
        let Some(grid) = workspace.view_at(target).and_then(View::grid) else {
            return;
        };
        let text = match (ui.selection.rows.is_empty() && !header, ui.selection.cell) {
            (true, Some((row, column))) => grid.rows.get(row).and_then(|row| row.cells.get(column)).map(|cell| cell.text.clone()),
            (true, None) => None,
            (false, _) => Some(grid.lines(ui.selection.chosen_rows(), header).join("\n")),
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Copy the whole view as text: its column names, then its rows, separated by tabs.
    fn copy_view(&self, target: ViewTarget, cx: &mut Context<Self>) {
        let text = self.model.read().view_at(target).map(|view| view.text_lines().join("\n"));
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Write the grid of view `target` in `format` to a file the user picks.
    fn export_view(&mut self, target: ViewTarget, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let (text, name) = {
            let workspace = self.model.read();
            let Some(view) = workspace.view_at(target) else {
                return;
            };
            let Some(grid) = view.grid() else {
                return;
            };
            let runs = workspace.text_runner().map(|runner| runner.extension);
            (format.write(grid), format!("{}.{}", file_stem(&view.title, runs.as_deref()), format.extension()))
        };
        let directory = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let picked = prompts::pick_new_path(&directory, &name, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await else {
                return;
            };
            if let Err(error) = std::fs::write(&path, text) {
                let error = anyhow::anyhow!("Could not write {}: {error}", path.display());
                let _ = this.update(cx, |this, _| this.report(&error));
            }
        })
        .detach();
    }

    /// Open the statements that would apply the grid's changes as a new query, to read
    /// them, or to change and run them by hand.
    fn preview_changes(&mut self, target: ViewTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.send_then(Command::DescribeChanges { target }, window, cx, |this, reply, window, cx| {
            if let Reply::Text(Some(text)) = reply {
                this.send(Command::NewText { text, context: None, run: false }, window, cx);
            }
        });
    }
}

/// The context menu of a grid, for its selected rows or cell.
fn grid_menu(menu: gpui_kit::component::menu::PopupMenu, target: ViewTarget, weak: WeakEntity<WorkspaceView>) -> gpui_kit::component::menu::PopupMenu {
    let (w1, w2, w3, w4, w5, w6) = (weak.clone(), weak.clone(), weak.clone(), weak.clone(), weak.clone(), weak);
    menu.item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
        let _ = w1.update(cx, |this, cx| this.copy_selection(target, false, cx));
    }))
    .item(PopupMenuItem::new("Copy with Headers").on_click(move |_, _, cx| {
        let _ = w6.update(cx, |this, cx| this.copy_selection(target, true, cx));
    }))
    .item(PopupMenuItem::new("Copy All").on_click(move |_, _, cx| {
        let _ = w2.update(cx, |this, cx| this.copy_view(target, cx));
    }))
    .separator()
    .item(PopupMenuItem::new("Edit Cell").on_click(move |_, window, cx| {
        let _ = w3.update(cx, |this, cx| this.start_cell_edit(target, window, cx));
    }))
    .item(PopupMenuItem::new("Set to NULL").on_click(move |_, window, cx| {
        let _ = w4.update(cx, |this, cx| this.set_selected_cell(target, None, window, cx));
    }))
    .item(PopupMenuItem::new("Delete Rows").on_click(move |_, window, cx| {
        let _ = w5.update(cx, |this, cx| this.delete_selected_rows(target, window, cx));
    }))
}

/// The colors a row's cells share.
#[derive(Clone, Copy)]
struct RowColors {
    muted: Hsla,
    border: Hsla,
    hover: Hsla,
    /// The background of a selected row.
    selection: Hsla,
}

/// How a cell is drawn.
#[derive(Clone, Copy)]
struct CellLook {
    width: Pixels,
    selected: bool,
    /// It differs from what was read.
    changed: bool,
    numeric: bool,
    /// Its row is deleted, until applied.
    deleted: bool,
    colors: RowColors,
}

/// A column's name, its type dimmed, and a key for a key column.
fn header_cell(column: &GridColumn, width: Pixels, muted: Hsla, border: Hsla) -> Div {
    h_flex()
        .w(width)
        .h_full()
        .flex_none()
        .px_1()
        .gap_1()
        .border_r_1()
        .border_color(border)
        .when(column.key, |el| el.child(Icon::new(IconName::KeyRound).xsmall().text_color(rgb(theme::MODIFIED))))
        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(column.name.clone()))
        .when(!column.type_name.is_empty(), |el| el.child(div().text_color(muted).truncate().child(column.type_name.clone())))
}

/// How wide each column starts: as its name and type, or its longest cell of the first
/// rows, within [`COLUMN_WIDTHS`].
fn column_widths(grid: &Grid) -> Vec<Pixels> {
    grid.columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let header = column.name.chars().count() + column.type_name.chars().count() + 3;
            let cells = grid.rows.iter().take(MEASURED_ROWS).filter_map(|row| row.cells.get(index)).map(|cell| cell.shown().chars().count()).max().unwrap_or(0);
            px((header.max(cells) as f32 * CHAR_WIDTH + 12.0).clamp(COLUMN_WIDTHS.start, COLUMN_WIDTHS.end))
        })
        .collect()
}

/// A view's text, its lines as they are, scrolled.
fn render_text(target: ViewTarget, text: &str, cx: &App) -> AnyElement {
    let font = cx.theme().mono_font_family.clone();
    div()
        .id(element_id("view-text", target))
        .size_full()
        .overflow_y_scroll()
        .p_2()
        .font_family(font)
        .text_sm()
        .children(text.lines().map(|line| div().whitespace_nowrap().child(line.to_string())))
        .into_any_element()
}

/// `title` as a file name, without `extension`, that of the documents the project runs:
/// the characters file systems refuse made `_`.
fn file_stem(title: &str, extension: Option<&str>) -> String {
    let refused = |c: char| r#"<>:"/\|?*"#.contains(c) || c.is_control();
    let suffix = extension.map(|extension| format!(".{extension}"));
    let title = suffix.as_deref().and_then(|suffix| title.strip_suffix(suffix)).unwrap_or(title);
    let stem = title.replace(refused, "_");
    match stem.trim().is_empty() {
        true => "results".to_string(),
        false => stem.trim().to_string(),
    }
}

/// The id of the element `name` of view `target`.
fn element_id(name: &str, target: ViewTarget) -> ElementId {
    let id = match target {
        ViewTarget::Document(id) => format!("{name}-doc-{id:?}"),
        ViewTarget::Result(id) => format!("{name}-result-{id}"),
    };
    ElementId::Name(id.into())
}

#[cfg(test)]
mod tests {
    use super::{RowPick, Selection};

    fn rows(selection: &Selection) -> Vec<usize> {
        selection.rows.iter().copied().collect()
    }

    #[test]
    fn a_cell_alone_acts_on_its_row() {
        let mut selection = Selection::default();
        selection.select((3, 1), false, RowPick::Only);
        assert!(selection.rows.is_empty());
        assert_eq!(selection.chosen_rows(), [3]);
    }

    #[test]
    fn shift_picks_the_rows_from_the_anchor() {
        let mut selection = Selection::default();
        selection.select((5, 0), true, RowPick::Only);
        selection.select((2, 0), false, RowPick::Range);
        assert_eq!(rows(&selection), [2, 3, 4, 5]);
        selection.select((7, 0), true, RowPick::Range);
        assert_eq!(rows(&selection), [5, 6, 7]);
    }

    #[test]
    fn ctrl_adds_and_removes_rows() {
        let mut selection = Selection::default();
        selection.select((1, 0), false, RowPick::Only);
        selection.select((4, 0), false, RowPick::Toggle);
        assert_eq!(rows(&selection), [1, 4]);
        selection.select((1, 0), true, RowPick::Toggle);
        assert_eq!(rows(&selection), [4]);
        selection.select((6, 0), false, RowPick::Range);
        assert_eq!(rows(&selection), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_plain_click_drops_the_rows() {
        let mut selection = Selection::default();
        selection.select_all(10);
        selection.select((8, 2), false, RowPick::Only);
        assert!(selection.rows.is_empty());
        selection.select((8, 2), true, RowPick::Only);
        assert_eq!(rows(&selection), [8]);
    }
}
