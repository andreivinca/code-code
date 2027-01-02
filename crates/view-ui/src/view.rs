//! A view a plugin shows in a tab of the editor or of the bottom panel (a query's
//! results, a table's rows to edit, its design): a grid of rows under columns, or text.
//! It is drawn from the state its source keeps; this keeps what is the window's own: the cell
//! and the rows selected, and the cell being typed in. An editable grid marks its
//! changed, added and deleted rows until they are applied or reverted.

mod paste;
mod selection;

use std::ops::Range;

use code_code_core::plugin::export::ExportFormat;
use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow, RowState, View, ViewBody};
use code_code_core::workspace::GridEdit;
use code_code_touch_kit::{ContextSheetExt as _, RoomyContextMenu as _, SheetHeader, menu_entry, open_menu};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::button::Button;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{Pointer, buttons, colors};
use selection::{RowPick, Selection};

/// The width of the column of row numbers.
const NUMBER_WIDTH: Pixels = px(48.);
/// How narrow and how wide a column starts.
const COLUMN_WIDTHS: Range<f32> = 60.0..360.0;
/// How many rows the widths of the columns are measured on.
const MEASURED_ROWS: usize = 100;

/// Where a view is kept: the workspace it shows in, or a copy of another machine's.
pub trait ViewSource: 'static {
    /// What `read` reads of the view as it is now; `None` once it closed.
    fn read<R>(&self, read: impl FnOnce(&View) -> R) -> Option<R>;

    /// What tells its elements from those of the other views shown.
    fn id(&self) -> String;

    /// Whether it can be read again: a document of its own can, a query's result can't.
    fn refreshes(&self) -> bool;

    /// Whether all its rows are here: until they are, it is not edited, exported or copied
    /// whole.
    fn complete(&self) -> bool {
        true
    }
}

/// What a view asks its owner to do.
pub enum PluginViewEvent {
    /// Change its grid, one edit after the other: all or none.
    Edit(Vec<GridEdit>),
    /// Apply the changes of its grid.
    Apply,
    /// Open the statements that would apply the changes, to read them, or to change and
    /// run them by hand.
    Preview,
    /// Read it again.
    Refresh,
    /// Write its grid in this format to a file the user picks ([`crate::exported`]).
    Export(ExportFormat),
    /// Say why what the user asked for was not done.
    Refused(anyhow::Error),
}

/// A view of a plugin.
pub struct PluginView<S> {
    source: S,
    pointer: Pointer,
    selection: Selection,
    /// The cell being typed in.
    editing: Option<CellEditor>,
    focus: FocusHandle,
    /// Up and down through the rows.
    scroll: UniformListScrollHandle,
    /// Across the columns, when they are wider than the view.
    columns_scroll: ScrollHandle,
    /// The row being added, to scroll to once its source has it.
    adding: Option<usize>,
    /// How much of the window the keyboard on its screen covered when last drawn.
    keyboard: Pixels,
}

/// The text box over a cell being typed in.
struct CellEditor {
    /// The cell: its row and column.
    at: (usize, usize),
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl<S: ViewSource> EventEmitter<PluginViewEvent> for PluginView<S> {}

impl<S: ViewSource> PluginView<S> {
    pub fn new(source: S, pointer: Pointer, cx: &mut Context<Self>) -> Self {
        Self {
            source,
            pointer,
            selection: Selection::default(),
            editing: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            columns_scroll: ScrollHandle::new(),
            adding: None,
            keyboard: Pixels::ZERO,
        }
    }

    /// What `read` reads of the grid as its source has it now; `None` when it shows no
    /// grid.
    fn with_grid<R>(&self, read: impl FnOnce(&Grid) -> R) -> Option<R> {
        self.source.read(|view| view.grid().map(read)).flatten()
    }

    /// The id of the element `name` of this view.
    fn element_id(&self, name: &str) -> ElementId {
        ElementId::Name(format!("{name}-{}", self.source.id()).into())
    }

    /// The buttons over a view: an editable grid's edits on the left; on the right, a
    /// grid's exports and a document's Refresh; they scroll sideways when they don't fit.
    /// `None` for a view without any.
    fn render_toolbar(&self, view: &View, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let refreshable = self.source.refreshes();
        if view.grid().is_none() && !refreshable {
            return None;
        }
        let (pointer, complete) = (self.pointer, self.source.complete());
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let edits = view.grid().filter(|grid| grid.editable).map(|grid| self.render_edit_buttons(grid.change_count(), cx));
        let exports = view.grid().map(|_| {
            let export = |format: ExportFormat, label: &'static str, tooltip: &'static str| {
                pointer
                    .sized(buttons::ghost_button(Button::new(label), cx))
                    .label(label)
                    .tooltip(tooltip)
                    .disabled(!complete)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PluginViewEvent::Export(format))))
            };
            h_flex()
                .flex_none()
                .gap_0p5()
                .child(div().text_xs().text_color(muted).child("Export"))
                .child(export(ExportFormat::Csv, "CSV", "Save the Rows as CSV..."))
                .child(export(ExportFormat::Json, "JSON", "Save the Rows as JSON..."))
                .child(export(ExportFormat::Text, "Text", "Save the Rows as Text in Columns, Each Underlined with Dashes..."))
        });
        let refresh = refreshable.then(|| {
            pointer
                .sized_icon(buttons::icon_button("grid-refresh", IconName::RefreshCw, "Refresh", cx))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PluginViewEvent::Refresh)))
        });
        let bar = h_flex()
            .flex_none()
            .min_w_full()
            .h_full()
            .px_1()
            .gap_0p5()
            .children(edits)
            .child(div().flex_1())
            .children(exports)
            .children(refresh);
        let bar = div()
            .id(self.element_id("grid-toolbar"))
            .flex()
            .flex_none()
            .h(pointer.bar_height())
            .border_b_1()
            .border_color(border)
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .child(bar);
        Some(bar)
    }

    /// The buttons that edit a grid, with `pending` changes not applied yet.
    fn render_edit_buttons(&self, pending: usize, cx: &mut Context<Self>) -> Div {
        let complete = self.source.complete();
        let button = |id: &'static str, icon: IconName, tooltip: &'static str| self.pointer.sized_icon(buttons::icon_button(id, icon, tooltip, cx)).disabled(!complete);
        let emits = |event: fn() -> PluginViewEvent| move |_: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| cx.emit(event());
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(button("grid-add-row", IconName::ListPlus, "Add Row").on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))))
            .child(button("grid-delete-row", IconName::Trash, "Delete the Selected Rows (Delete)").on_click(cx.listener(|this, _, _, cx| this.delete_selected_rows(cx))))
            .child(button("grid-revert", IconName::Undo2, "Revert All Changes").on_click(cx.listener(emits(|| PluginViewEvent::Edit(vec![GridEdit::Revert])))))
            .child(button("grid-preview", IconName::ScrollText, "Show the Statements That Apply the Changes").on_click(cx.listener(emits(|| PluginViewEvent::Preview))))
            .child(
                self.pointer
                    .sized(buttons::ghost_button(Button::new("grid-apply"), cx))
                    .icon(IconName::Check)
                    .label(format!("Apply ({pending})"))
                    .disabled(pending == 0)
                    .tooltip("Apply the changes to the database, all or none")
                    .on_click(cx.listener(emits(|| PluginViewEvent::Apply))),
            )
    }

    /// The header and the rows of `grid`, wider than the view when they need to be.
    fn render_grid(&self, grid: &Grid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border, header_bg) = (theme.muted_foreground, theme.border, theme.sidebar);
        let widths = column_widths(grid, self.pointer);
        let total = NUMBER_WIDTH + widths.iter().copied().fold(px(0.), |total, width| total + width);
        let header = h_flex()
            .flex_none()
            .h(self.pointer.row_height())
            .bg(header_bg)
            .border_b_1()
            .border_color(border)
            .text_xs()
            .child(div().w(NUMBER_WIDTH).flex_none())
            .children(grid.columns.iter().zip(&widths).map(|(column, width)| header_cell(column, *width, muted, border)));
        let entity = cx.entity();
        let mut rows = uniform_list(self.element_id("grid-rows"), grid.rows.len(), move |range, _, cx| entity.update(cx, |this, cx| this.render_grid_rows(range, cx)))
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0();
        // Otherwise a finger moving sideways over the rows scrolls them down.
        rows.style().restrict_scroll_to_axis = Some(true);
        let menu = cx.weak_entity();
        let columns = div()
            .id(self.element_id("grid-columns"))
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.columns_scroll)
            .child(v_flex().w(total).h_full().text_sm().child(header).child(rows));
        let grid = div()
            .id(self.element_id("grid"))
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .child(columns)
            .vertical_scrollbar(&self.scroll)
            .horizontal_scrollbar(&self.columns_scroll);
        match self.pointer {
            Pointer::Mouse => grid.roomy_context_menu(move |popup, _, _| grid_menu(&menu).into_iter().fold(popup, PopupMenu::item)).into_any_element(),
            Pointer::Finger => grid.into_any_element(),
        }
    }

    /// The rows at `range` of the grid.
    fn render_grid_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let colors = RowColors { muted: theme.muted_foreground, border: theme.border, hover: theme.list_hover, selection: theme.selection };
        let rows = self.with_grid(|grid| {
            let widths = column_widths(grid, self.pointer);
            range
                .filter_map(|row| grid.rows.get(row).map(|grid_row| (row, grid_row)))
                .map(|(row, grid_row)| self.render_row(row, grid_row, grid, &widths, colors, cx))
                .collect()
        });
        rows.unwrap_or_default()
    }

    /// The row `grid_row` of `grid`, its number `row` first, its cells as wide as `widths`.
    fn render_row(&self, row: usize, grid_row: &GridRow, grid: &Grid, widths: &[Pixels], row_colors: RowColors, cx: &mut Context<Self>) -> AnyElement {
        let tint = match grid_row.state {
            RowState::Added => Some(rgb(colors::ADDED)),
            RowState::Deleted => Some(rgb(colors::DELETED)),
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
            .text_color(row_colors.muted)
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
                colors: row_colors,
            };
            self.render_cell((row, column), cell, look, cx)
        });
        let row_element = h_flex()
            .id(("grid-row", row))
            .h(self.pointer.row_height())
            .w_full()
            .border_b_1()
            .border_color(row_colors.border)
            .when_some(tint, |el, tint| el.bg(Hsla::from(tint).opacity(0.14)))
            .when(selected, |el| el.bg(row_colors.selection))
            .when(!selected, |el| el.hover(|style| style.bg(row_colors.hover)))
            .child(number)
            .children(cells)
            .test_support();
        match self.pointer {
            Pointer::Mouse => row_element.into_any_element(),
            Pointer::Finger => {
                let (view, widths) = (cx.weak_entity(), widths.to_vec());
                let show_menu = move |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |this, cx| this.show_menu(row, column_at(&widths, at.x), window, cx));
                };
                row_element.on_long_press(show_menu).into_any_element()
            }
        }
    }

    /// Offer on a sheet what can be done with the cell of `row` at `column`, or with the row
    /// when its number was pressed.
    fn show_menu(&mut self, row: usize, column: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.select_for_menu((row, column.unwrap_or(0)), column.is_none(), window, cx);
        let pressed = self.with_grid(|grid| {
            let column = column?;
            Some((grid.columns.get(column)?.name.clone(), grid.rows.get(row)?.cells.get(column)?.shown().to_string()))
        });
        let header = match pressed.flatten() {
            Some((name, value)) => SheetHeader::new(name, IconName::Columns3).subtitle(None, value),
            None => SheetHeader::new(format!("Row {}", row + 1), IconName::Table),
        };
        open_menu(header, grid_menu(&cx.weak_entity()), |_| {}, window, cx);
    }

    /// One cell: its text (`NULL` dimmed), or the box it is typed in.
    fn render_cell(&self, at: (usize, usize), cell: &Cell, look: CellLook, cx: &mut Context<Self>) -> AnyElement {
        let accent = cx.theme().primary;
        let base = div().id(("grid-cell", at.1)).w(look.width).h_full().flex_none().px_1().flex().items_center().border_r_1().border_color(look.colors.border);
        if let Some(editor) = self.editing.as_ref().filter(|editor| editor.at == at) {
            let escape = cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.cancel_cell_edit(window, cx);
                }
            });
            return base.px_0().capture_key_down(escape).child(Input::new(&editor.input).focus_bordered(false).h(self.pointer.row_height()).text_sm()).test_support().into_any_element();
        }
        let modified: Hsla = rgb(colors::MODIFIED).into();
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
                        // Otherwise the grid takes the focus back from the box typed in.
                        window.prevent_default();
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
    /// Ctrl+0 empties the cell (no value), Ctrl+C copies the rows or the cell, Ctrl+V pastes
    /// over them, Escape gives up the added rows selected.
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
            "v" if control => self.paste(cx),
            // A phone's Back comes as Escape: it leaves the page, and the rows as they are.
            "escape" if self.pointer == Pointer::Mouse => {
                let added = self.selected_added_rows();
                if added.is_empty() {
                    return;
                }
                self.give_up_rows(added, cx);
            }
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
        let Some(at) = self.selection.cell.filter(|_| self.source.complete()) else {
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
            self.edit(vec![GridEdit::SetCell { row, column, value: Some(value) }], cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn cancel_cell_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Ask for `edits` of the grid, once all its rows are here.
    fn edit(&self, edits: Vec<GridEdit>, cx: &mut Context<Self>) {
        if self.source.complete() {
            cx.emit(PluginViewEvent::Edit(edits));
        }
    }

    /// Add a row at the end and select it, for what is pasted or typed next to go in it.
    fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_cell_edit(window, cx);
        let Some(at) = self.with_grid(|grid| (grid.rows.len(), grid.columns.iter().position(|column| column.editable).unwrap_or(0))) else {
            return;
        };
        self.edit(vec![GridEdit::AddRow], cx);
        self.adding = Some(at.0);
        self.select_cell(at, true, RowPick::Only, window, cx);
    }

    /// Paste the clipboard's text over the selected rows, or from the selected cell on.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        match self.with_grid(|grid| paste::edits(grid, &self.selection, &text)) {
            Some(Ok(edits)) => self.edit(edits, cx),
            Some(Err(error)) => cx.emit(PluginViewEvent::Refused(error)),
            None => {}
        }
    }

    /// The added rows, not applied yet, among those selected.
    fn selected_added_rows(&self) -> Vec<usize> {
        let mut rows = self.selection.chosen_rows();
        self.with_grid(|grid| rows.retain(|row| grid.rows.get(*row).is_some_and(|row| row.state == RowState::Added)));
        rows
    }

    /// Take out the added rows at `rows`, and select the cell over them.
    fn give_up_rows(&mut self, rows: Vec<usize>, cx: &mut Context<Self>) {
        let (Some(first), Some((_, column))) = (rows.first(), self.selection.cell) else {
            return;
        };
        self.selection.select((first.saturating_sub(1), column), false, RowPick::Only);
        self.edit(vec![GridEdit::DeleteRows { rows }], cx);
        cx.notify();
    }

    /// Leave the selected cell without a value (`NULL`).
    fn empty_selected_cell(&mut self, cx: &mut Context<Self>) {
        if let Some((row, column)) = self.selection.cell {
            self.edit(vec![GridEdit::SetCell { row, column, value: None }], cx);
        }
    }

    /// Delete the selected rows, or the selected cell's.
    fn delete_selected_rows(&mut self, cx: &mut Context<Self>) {
        let rows = self.selection.chosen_rows();
        self.selection.rows.clear();
        if !rows.is_empty() {
            self.edit(vec![GridEdit::DeleteRows { rows }], cx);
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
        if !self.source.complete() {
            return;
        }
        if let Some(text) = self.source.read(|view| view.text_lines().join("\n")) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Keep the cell typed in where it shows once the keyboard on the screen covers some of
    /// the window.
    fn follow_keyboard(&mut self, window: &Window) {
        let keyboard = window.insets().ime.bottom;
        if keyboard == self.keyboard {
            return;
        }
        self.keyboard = keyboard;
        if let Some(editor) = &self.editing {
            self.scroll.scroll_to_item(editor.at.0, ScrollStrategy::Nearest);
        }
    }

    /// Scroll to the row being added once its source has it.
    fn follow_added_row(&mut self) {
        if let Some(row) = self.adding
            && self.with_grid(|grid| row < grid.rows.len()).unwrap_or(false)
        {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            self.adding = None;
        }
    }

    /// The view's toolbar, when its grid is edited or it can be read again, its grid or
    /// text, and its status.
    fn render_view(&self, view: &View, cx: &mut Context<Self>) -> Div {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let pending = view.grid().map_or(0, Grid::change_count);
        let status = match (&view.error, pending) {
            (Some(error), _) => div().text_color(rgb(colors::ERROR)).child(error.clone()),
            (None, 0) => div().child(view.status.clone()),
            (None, count) => div().child(format!("{} · {count} rows changed, not applied yet", view.status)),
        };
        let shown = match &view.body {
            ViewBody::Grid(grid) => self.render_grid(grid, cx),
            ViewBody::Text(text) => render_text(self.element_id("view-text"), text, cx),
        };
        v_flex()
            .size_full()
            .children(self.render_toolbar(view, cx))
            .child(div().flex_1().min_h_0().child(shown))
            .child(h_flex().id("view-status").flex_none().h(px(24.)).px_2().border_t_1().border_color(border).text_xs().text_color(muted).child(status.truncate()).test_support())
    }
}

impl<S: ViewSource> Render for PluginView<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_keyboard(window);
        self.follow_added_row();
        self.source.read(|view| self.render_view(view, cx)).unwrap_or_else(|| v_flex().size_full())
    }
}

/// The context menu of the grid of `view`, for its selected rows or cell.
fn grid_menu<S: ViewSource>(view: &WeakEntity<PluginView<S>>) -> Vec<PopupMenuItem> {
    let item = |label: &'static str, icon: IconName, act: fn(&mut PluginView<S>, &mut Window, &mut Context<PluginView<S>>)| {
        let view = view.clone();
        menu_entry(label, icon).on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| act(view, window, cx));
        })
    };
    vec![
        item("Copy", IconName::Copy, |view, _, cx| view.copy_selection(false, cx)),
        item("Copy with Headers", IconName::Table, |view, _, cx| view.copy_selection(true, cx)),
        item("Copy All", IconName::CopyCheck, |view, _, cx| view.copy_all(cx)),
        item("Paste", IconName::ClipboardPaste, |view, _, cx| view.paste(cx)),
        PopupMenuItem::separator(),
        item("Edit Cell", IconName::Pencil, |view, window, cx| view.start_cell_edit(window, cx)),
        item("Set to NULL", IconName::CircleSlash, |view, _, cx| view.empty_selected_cell(cx)),
        item("Delete Rows", IconName::Trash, |view, _, cx| view.delete_selected_rows(cx)),
    ]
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
        .when(column.key, |el| el.child(Icon::new(IconName::KeyRound).xsmall().text_color(rgb(colors::MODIFIED))))
        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(column.name.clone()))
        .when(!column.type_name.is_empty(), |el| el.child(div().text_color(muted).truncate().child(column.type_name.clone())))
}

/// How wide each column starts: as its name and type, or its longest cell of the first
/// rows, within [`COLUMN_WIDTHS`].
fn column_widths(grid: &Grid, pointer: Pointer) -> Vec<Pixels> {
    grid.columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let header = column.name.chars().count() + column.type_name.chars().count() + 3;
            let cells = grid.rows.iter().take(MEASURED_ROWS).filter_map(|row| row.cells.get(index)).map(|cell| cell.shown().chars().count()).max().unwrap_or(0);
            px((header.max(cells) as f32 * pointer.char_width() + 12.0).clamp(COLUMN_WIDTHS.start, COLUMN_WIDTHS.end))
        })
        .collect()
}

/// The column that `x`, from the start of a row, is in, the columns as wide as `widths`;
/// `None` over the row's number, and past the last column.
fn column_at(widths: &[Pixels], x: Pixels) -> Option<usize> {
    let mut start = NUMBER_WIDTH;
    if x < start {
        return None;
    }
    widths.iter().position(|width| {
        start += *width;
        x < start
    })
}

/// A view's text, its lines as they are, scrolled, in the element `id`.
fn render_text(id: ElementId, text: &str, cx: &App) -> AnyElement {
    let font = cx.theme().mono_font_family.clone();
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .p_2()
        .font_family(font)
        .text_sm()
        .children(text.lines().map(|line| div().whitespace_nowrap().child(line.to_string())))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::view::{Cell, Grid, GridColumn, GridRow};
    use gpui_kit::px;

    use super::{COLUMN_WIDTHS, NUMBER_WIDTH, column_at, column_widths};
    use crate::Pointer;

    #[test]
    fn a_place_on_a_row_is_in_a_column_or_over_its_number() {
        let widths = [px(60.), px(100.)];
        assert_eq!(column_at(&widths, px(20.)), None);
        assert_eq!(column_at(&widths, NUMBER_WIDTH), Some(0));
        assert_eq!(column_at(&widths, NUMBER_WIDTH + px(60.)), Some(1));
        assert_eq!(column_at(&widths, NUMBER_WIDTH + px(160.)), None);
    }

    #[test]
    fn a_column_starts_as_wide_as_its_longest_text_within_reason() {
        let grid = |cell: &str| Grid { columns: vec![GridColumn::new("id", "int")], rows: vec![GridRow::new(vec![Cell::text(cell)])], ..Grid::default() };
        assert_eq!(column_widths(&grid("7"), Pointer::Mouse), [px(8. * 7.5 + 12.)]);
        assert_eq!(column_widths(&grid(&"long ".repeat(4)), Pointer::Mouse), [px(20. * 7.5 + 12.)]);
        assert_eq!(column_widths(&grid(&"long ".repeat(200)), Pointer::Finger), [px(COLUMN_WIDTHS.end)]);
    }
}
