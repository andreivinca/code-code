//! A view a plugin shows in a tab of the editor or of the bottom panel (a query's
//! results, a table's rows to edit, its design): a grid of rows under columns, or text.
//! It is drawn from the workspace's state; this keeps what is the window's own: the cell
//! and the rows selected, and the cell being typed in. An editable grid marks its
//! changed, added and deleted rows until they are applied or reverted.

mod selection;

use std::ops::Range;

use code_code_core::handle::{WeakWorkspaceHandle, WorkspaceHandle};
use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, RowState, View, ViewBody};
use code_code_core::workspace::{GridEdit, ViewTarget};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::button::Button;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;
use crate::ui::{buttons, prompts};
use selection::{RowPick, Selection};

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

/// What a view asks its workspace to do.
pub enum PluginViewEvent {
    /// Change its grid.
    Edit(GridEdit),
    /// Apply the changes of its grid.
    Apply,
    /// Open the statements that would apply the changes, to read them, or to change and
    /// run them by hand.
    Preview,
    /// Read it again.
    Refresh,
    /// Tell the user why something could not be done.
    Failed(anyhow::Error),
}

/// A view of a plugin.
pub struct PluginView {
    workspace: WeakWorkspaceHandle,
    /// Where the workspace shows it.
    target: ViewTarget,
    selection: Selection,
    /// The cell being typed in.
    editing: Option<CellEditor>,
    focus: FocusHandle,
    /// Up and down through the rows.
    scroll: UniformListScrollHandle,
    /// Across the columns, when they are wider than the view.
    columns_scroll: ScrollHandle,
}

/// The text box over a cell being typed in.
struct CellEditor {
    /// The cell: its row and column.
    at: (usize, usize),
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl EventEmitter<PluginViewEvent> for PluginView {}

impl PluginView {
    pub fn new(workspace: WeakWorkspaceHandle, target: ViewTarget, cx: &mut Context<Self>) -> Self {
        Self { workspace, target, selection: Selection::default(), editing: None, focus: cx.focus_handle(), scroll: UniformListScrollHandle::new(), columns_scroll: ScrollHandle::new() }
    }

    /// What `read` reads of the grid as the workspace has it now; `None` when it shows no
    /// grid.
    fn with_grid<R>(&self, read: impl FnOnce(&Grid) -> R) -> Option<R> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read();
        workspace.view_at(self.target).and_then(View::grid).map(read)
    }

    /// The buttons over a view: an editable grid's edits on the left; on the right, a
    /// grid's exports and a document's Refresh. `None` for a view without any.
    fn render_toolbar(&self, view: &View, cx: &mut Context<Self>) -> Option<Div> {
        let refreshable = matches!(self.target, ViewTarget::Document(_));
        if view.grid().is_none() && !refreshable {
            return None;
        }
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let edits = view.grid().filter(|grid| grid.editable).map(|grid| Self::render_edit_buttons(grid.change_count(), cx));
        let exports = view.grid().map(|_| {
            let export = |format: ExportFormat, label: &'static str, tooltip: &'static str| {
                buttons::ghost_button(Button::new(label), cx).label(label).tooltip(tooltip).on_click(cx.listener(move |this, _, window, cx| this.export(format, window, cx)))
            };
            h_flex()
                .gap_0p5()
                .child(div().text_xs().text_color(muted).child("Export"))
                .child(export(ExportFormat::Csv, "CSV", "Save the Rows as CSV..."))
                .child(export(ExportFormat::Json, "JSON", "Save the Rows as JSON..."))
                .child(export(ExportFormat::Text, "Text", "Save the Rows as Text in Columns, Each Underlined with Dashes..."))
        });
        let refresh = refreshable.then(|| {
            buttons::icon_button("grid-refresh", IconName::RefreshCw, "Refresh", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(PluginViewEvent::Refresh)))
        });
        Some(h_flex().flex_none().h(px(32.)).px_1().gap_0p5().border_b_1().border_color(border).children(edits).child(div().flex_1()).children(exports).children(refresh))
    }

    /// The buttons that edit a grid, with `pending` changes not applied yet.
    fn render_edit_buttons(pending: usize, cx: &mut Context<Self>) -> Div {
        let emits = |event: fn() -> PluginViewEvent| move |_: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| cx.emit(event());
        h_flex()
            .gap_0p5()
            .child(buttons::icon_button("grid-add-row", IconName::ListPlus, "Add Row", cx).on_click(cx.listener(emits(|| PluginViewEvent::Edit(GridEdit::AddRow)))))
            .child(buttons::icon_button("grid-delete-row", IconName::Trash, "Delete the Selected Rows (Delete)", cx).on_click(cx.listener(|this, _, _, cx| this.delete_selected_rows(cx))))
            .child(buttons::icon_button("grid-revert", IconName::Undo2, "Revert All Changes", cx).on_click(cx.listener(emits(|| PluginViewEvent::Edit(GridEdit::Revert)))))
            .child(buttons::icon_button("grid-preview", IconName::ScrollText, "Show the Statements That Apply the Changes", cx).on_click(cx.listener(emits(|| PluginViewEvent::Preview))))
            .child(
                buttons::ghost_button(Button::new("grid-apply"), cx)
                    .icon(IconName::Check)
                    .label(format!("Apply ({pending})"))
                    .disabled(pending == 0)
                    .tooltip("Apply the changes to the database, all or none")
                    .on_click(cx.listener(emits(|| PluginViewEvent::Apply))),
            )
    }

    /// The header and the rows of `grid`, wider than the view when they need to be.
    fn render_grid(&self, grid: &Grid, cx: &mut Context<Self>) -> AnyElement {
        let target = self.target;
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
        let rows = uniform_list(element_id("grid-rows", target), grid.rows.len(), move |range, _, cx| entity.update(cx, |this, cx| this.render_grid_rows(range, cx)))
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0();
        let menu = cx.weak_entity();
        let columns = div()
            .id(element_id("grid-columns", target))
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.columns_scroll)
            .child(v_flex().w(total).h_full().text_sm().child(header).child(rows));
        div()
            .id(element_id("grid", target))
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .child(columns)
            .vertical_scrollbar(&self.scroll)
            .horizontal_scrollbar(&self.columns_scroll)
            .context_menu(move |popup, _, _| grid_menu(popup, &menu))
            .into_any_element()
    }

    /// The rows at `range` of the grid.
    fn render_grid_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read();
        let Some(grid) = workspace.view_at(self.target).and_then(View::grid) else {
            return Vec::new();
        };
        let theme = cx.theme();
        let colors = RowColors { muted: theme.muted_foreground, border: theme.border, hover: theme.list_hover, selection: theme.selection };
        let widths = column_widths(grid);
        range
            .filter_map(|row| grid.rows.get(row).map(|grid_row| (row, grid_row)))
            .map(|(row, grid_row)| self.render_row(row, grid_row, grid, &widths, colors, cx))
            .collect()
    }

    /// The row `grid_row` of `grid`, its number `row` first, its cells as wide as `widths`.
    fn render_row(&self, row: usize, grid_row: &GridRow, grid: &Grid, widths: &[Pixels], colors: RowColors, cx: &mut Context<Self>) -> AnyElement {
        let tint = match grid_row.state {
            RowState::Added => Some(rgb(theme::ADDED)),
            RowState::Deleted => Some(rgb(theme::DELETED)),
            RowState::Changed | RowState::Unchanged => None,
        };
        let selected = self.selection.rows.contains(&row);
        let column = self.selection.cell.map_or(0, |(_, column)| column);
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
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, window, cx| this.select_cell((row, column), true, RowPick::of(event.modifiers), window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| this.select_for_menu((row, column), true, window, cx)));
        let cells = grid_row.cells.iter().enumerate().zip(widths).map(|((column, cell), width)| {
            let look = CellLook {
                width: *width,
                selected: self.selection.cell == Some((row, column)),
                changed: grid_row.is_changed(column),
                numeric: grid.columns.get(column).is_some_and(|c| c.numeric),
                deleted: grid_row.state == RowState::Deleted,
                colors,
            };
            self.render_cell((row, column), cell, look, cx)
        });
        h_flex()
            .id(("grid-row", row))
            .h(ROW_HEIGHT)
            .w_full()
            .border_b_1()
            .border_color(colors.border)
            .when_some(tint, |el, tint| el.bg(Hsla::from(tint).opacity(0.14)))
            .when(selected, |el| el.bg(colors.selection))
            .when(!selected, |el| el.hover(|style| style.bg(colors.hover)))
            .child(number)
            .children(cells)
            .test_support()
            .into_any_element()
    }

    /// One cell: its text (`NULL` dimmed), or the box it is typed in.
    fn render_cell(&self, at: (usize, usize), cell: &Cell, look: CellLook, cx: &mut Context<Self>) -> AnyElement {
        let accent: Hsla = rgb(theme::ACCENT).into();
        let base = div().id(("grid-cell", at.1)).w(look.width).h_full().flex_none().px_1().flex().items_center().border_r_1().border_color(look.colors.border);
        if let Some(editor) = self.editing.as_ref().filter(|editor| editor.at == at) {
            let escape = cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.cancel_cell_edit(window, cx);
                }
            });
            return base.px_0().capture_key_down(escape).child(Input::new(&editor.input).focus_bordered(false).h(ROW_HEIGHT).text_sm()).test_support().into_any_element();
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
                    this.select_cell(at, false, pick, window, cx);
                    if event.click_count >= 2 && pick == RowPick::Only {
                        this.start_cell_edit(window, cx);
                    }
                }),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| this.select_for_menu(at, false, window, cx)))
            .test_support()
            .into_any_element()
    }

    /// Select the cell `at`, and rows as `pick` says; `whole_row` when its row's number was clicked.
    fn select_cell(&mut self, at: (usize, usize), whole_row: bool, pick: RowPick, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref().is_some_and(|editor| editor.at != at) {
            self.commit_cell_edit(window, cx);
        }
        self.selection.select(at, whole_row, pick);
        if self.editing.is_none() {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Select what a right-click on `at` acts on: the rows selected when it is one of them,
    /// else the cell (and its row, for a row's number).
    fn select_for_menu(&mut self, at: (usize, usize), whole_row: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.rows.contains(&at.0) {
            self.select_cell(at, whole_row, RowPick::Only, window, cx);
        }
    }

    /// The keys of a grid: the arrows move the selection (Shift+Up and Shift+Down pick
    /// rows), Ctrl+A picks every row, Enter or F2 type in the cell, Delete deletes the rows,
    /// Ctrl+0 empties the cell (no value), Ctrl+C copies the rows or the cell.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let control = modifiers.control || modifiers.platform;
        match event.keystroke.key.as_str() {
            key @ ("up" | "down" | "left" | "right") => self.move_selection(key, modifiers.shift, cx),
            "enter" | "f2" => self.start_cell_edit(window, cx),
            "delete" => self.delete_selected_rows(cx),
            "a" if control => {
                self.selection.select_all(self.with_grid(|grid| grid.rows.len()).unwrap_or(0));
                cx.notify();
            }
            "0" if control => self.empty_selected_cell(cx),
            "c" if control => self.copy_selection(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Move the selection one cell the way of the arrow `key`; `range` picks the rows it
    /// passes, up and down.
    fn move_selection(&mut self, key: &str, range: bool, cx: &mut Context<Self>) {
        let (rows, columns) = self.with_grid(|grid| (grid.rows.len(), grid.columns.len())).unwrap_or((0, 0));
        if rows == 0 || columns == 0 {
            return;
        }
        let (row, column) = self.selection.cell.unwrap_or((0, 0));
        let at = match key {
            "up" => (row.saturating_sub(1), column),
            "down" => ((row + 1).min(rows - 1), column),
            "left" => (row, column.saturating_sub(1)),
            _ => (row, (column + 1).min(columns - 1)),
        };
        let pick = match range && matches!(key, "up" | "down") {
            true => RowPick::Range,
            false => RowPick::Only,
        };
        self.selection.select(at, false, pick);
        self.scroll.scroll_to_item(at.0, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Type in the selected cell, when its column can be edited.
    fn start_cell_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.selection.cell else {
            return;
        };
        let (row, column) = at;
        let text = self.with_grid(|grid| {
            let editable = grid.editable && grid.columns.get(column).is_some_and(|c| c.editable);
            let grid_row = grid.rows.get(row).filter(|grid_row| editable && grid_row.state != RowState::Deleted)?;
            Some(grid_row.cells.get(column).map(|cell| cell.text.clone()).unwrap_or_default())
        });
        let Some(Some(text)) = text else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_cell_edit(window, cx),
            InputEvent::Change | InputEvent::Focus => {}
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(CellEditor { at, input, _subscription: subscription });
        cx.notify();
    }

    /// Set the cell typed in to what was typed.
    fn commit_cell_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editing.take() else {
            return;
        };
        let (row, column) = editor.at;
        let value = editor.input.read(cx).value().to_string();
        let unchanged = self.with_grid(|grid| grid.rows.get(row).and_then(|row| row.cells.get(column)).is_some_and(|cell| !cell.null && cell.text == value)).unwrap_or(false);
        if !unchanged {
            cx.emit(PluginViewEvent::Edit(GridEdit::SetCell { row, column, value: Some(value) }));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn cancel_cell_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Leave the selected cell without a value (`NULL`).
    fn empty_selected_cell(&mut self, cx: &mut Context<Self>) {
        if let Some((row, column)) = self.selection.cell {
            cx.emit(PluginViewEvent::Edit(GridEdit::SetCell { row, column, value: None }));
        }
    }

    /// Delete the selected rows, or the selected cell's.
    fn delete_selected_rows(&mut self, cx: &mut Context<Self>) {
        let rows = self.selection.chosen_rows();
        self.selection.rows.clear();
        if !rows.is_empty() {
            cx.emit(PluginViewEvent::Edit(GridEdit::DeleteRows { rows }));
        }
    }

    /// Copy the selected rows, their cells separated by tabs, with the column names first
    /// when `header` is set; else the selected cell's text.
    fn copy_selection(&self, header: bool, cx: &mut Context<Self>) {
        let text = self.with_grid(|grid| match (self.selection.rows.is_empty() && !header, self.selection.cell) {
            (true, Some((row, column))) => grid.rows.get(row).and_then(|row| row.cells.get(column)).map(|cell| cell.text.clone()),
            (true, None) => None,
            (false, _) => Some(grid.lines(self.selection.chosen_rows(), header).join("\n")),
        });
        if let Some(text) = text.flatten() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Copy the whole view as text: its column names, then its rows, separated by tabs.
    fn copy_all(&self, cx: &mut Context<Self>) {
        let text = self.workspace.upgrade().and_then(|workspace| workspace.read().view_at(self.target).map(|view| view.text_lines().join("\n")));
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Write the grid in `format` to a file the user picks.
    fn export(&mut self, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, name)) = self.workspace.upgrade().and_then(|workspace| exported(&workspace, self.target, format)) else {
            return;
        };
        let directory = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let picked = prompts::pick_new_path(&directory, &name, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await else {
                return;
            };
            if let Err(error) = std::fs::write(&path, text) {
                let error = anyhow::anyhow!("Could not write {}: {error}", path.display());
                let _ = this.update(cx, |_, cx| cx.emit(PluginViewEvent::Failed(error)));
            }
        })
        .detach();
    }
}

impl Render for PluginView {
    /// The view's toolbar, when its grid is edited or it can be read again, its grid or
    /// text, and its status.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = v_flex().size_full();
        let Some(workspace) = self.workspace.upgrade() else {
            return body;
        };
        let workspace = workspace.read();
        let Some(view) = workspace.view_at(self.target) else {
            return body;
        };
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let pending = view.grid().map_or(0, Grid::change_count);
        let status = match (&view.error, pending) {
            (Some(error), _) => div().text_color(rgb(theme::ERROR)).child(error.clone()),
            (None, 0) => div().child(view.status.clone()),
            (None, count) => div().child(format!("{} · {count} rows changed, not applied yet", view.status)),
        };
        let shown = match &view.body {
            ViewBody::Grid(grid) => self.render_grid(grid, cx),
            ViewBody::Text(text) => render_text(self.target, text, cx),
        };
        body.children(self.render_toolbar(view, cx))
            .child(div().flex_1().min_h_0().child(shown))
            .child(h_flex().flex_none().h(px(24.)).px_2().border_t_1().border_color(border).text_xs().text_color(muted).child(status.truncate()))
    }
}

/// The grid of view `target` of `workspace` written in `format`, and a name for its file;
/// `None` when it shows no grid.
fn exported(workspace: &WorkspaceHandle, target: ViewTarget, format: ExportFormat) -> Option<(String, String)> {
    let workspace = workspace.read();
    let view = workspace.view_at(target)?;
    let runs = workspace.text_runner().map(|runner| runner.extension);
    Some((format.write(view.grid()?), format!("{}.{}", file_stem(&view.title, runs.as_deref()), format.extension())))
}

/// The context menu of the grid of `view`, for its selected rows or cell.
fn grid_menu(menu: PopupMenu, view: &WeakEntity<PluginView>) -> PopupMenu {
    let item = |label: &'static str, act: fn(&mut PluginView, &mut Window, &mut Context<PluginView>)| {
        let view = view.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| act(view, window, cx));
        })
    };
    menu.item(item("Copy", |view, _, cx| view.copy_selection(false, cx)))
        .item(item("Copy with Headers", |view, _, cx| view.copy_selection(true, cx)))
        .item(item("Copy All", |view, _, cx| view.copy_all(cx)))
        .separator()
        .item(item("Edit Cell", |view, window, cx| view.start_cell_edit(window, cx)))
        .item(item("Set to NULL", |view, _, cx| view.empty_selected_cell(cx)))
        .item(item("Delete Rows", |view, _, cx| view.delete_selected_rows(cx)))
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
