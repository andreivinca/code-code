//! What a plugin shows besides files, as data every frontend draws the same way: the form
//! that adds one of its projects, the tree in place of the file explorer, grids of rows
//! (read-only or edited, as tabs of the editor or of the bottom panel), text, and the
//! completions of a document. A plugin answers what the user does with [`Effect`]s, which
//! the workspace applies, so a window, an agent and another machine all see the result.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::runtime::LocalFuture;

/// Work a plugin does for the engine; it runs on the engine's thread, between its awaits.
pub type PluginFuture<T> = LocalFuture<anyhow::Result<T>>;

/// The values typed in a [`Form`], by field id; a checkbox's is `true` or `false`.
pub type FormValues = BTreeMap<String, String>;

/// The fields a plugin asks for to add one of its projects (a SQL server's address).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Form {
    pub title: String,
    pub fields: Vec<FormField>,
    /// The label of the button that adds the project.
    pub submit: String,
    /// The label of the button that tries the values first, when the plugin can.
    pub test: Option<String>,
}

impl Form {
    /// Fail, naming the field, when a required field that `values` show is empty.
    pub fn ensure_required(&self, values: &FormValues) -> anyhow::Result<()> {
        for field in self.fields.iter().filter(|field| field.required) {
            let shown = field.applies(values);
            anyhow::ensure!(!shown || values.get(&field.id).is_some_and(|value| !value.trim().is_empty()), "{} is required", field.label);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FormField {
    pub id: String,
    pub label: String,
    pub kind: FieldKind,
    /// What it holds before the user types.
    pub value: String,
    /// What it shows while empty.
    pub placeholder: String,
    pub required: bool,
    /// The values of other fields this one is shown for: `(field, value)`.
    pub shown_when: Option<(String, String)>,
    /// Shown only once the user asks for the advanced fields.
    pub advanced: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    Text,
    Number,
    /// Typed hidden.
    Password,
    /// One of these `(value, label)`s.
    Choice(Vec<(String, String)>),
    /// One of these `(value, label)`s, picked from a list that opens.
    Dropdown(Vec<(String, String)>),
    Checkbox,
}

impl FormField {
    /// A field of `kind`, empty, optional and always shown.
    pub fn new(id: &str, label: &str, kind: FieldKind) -> Self {
        Self { id: id.into(), label: label.into(), kind, value: String::new(), placeholder: String::new(), required: false, shown_when: None, advanced: false }
    }

    pub fn value(mut self, value: &str) -> Self {
        self.value = value.into();
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// The condition shared by the form's controls and required-field validation.
    pub fn applies(&self, values: &FormValues) -> bool {
        self.shown_when.as_ref().is_none_or(|(other, value)| values.get(other) == Some(value))
    }

    pub fn shown_when(mut self, field: &str, value: &str) -> Self {
        self.shown_when = Some((field.into(), value.into()));
        self
    }

    pub fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }
}

/// An item of a plugin's tree (a database, a table, a column), whose children the plugin
/// gives when it is first expanded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreeItem {
    /// The plugin's id of the item, unique in its tree.
    pub id: String,
    pub label: String,
    /// What is drawn dimmed after the label (a column's type, a table's row count).
    pub detail: String,
    /// What it is, in the plugin's words, as agents read it (`table`, `column`).
    pub kind: String,
    pub icon: ItemIcon,
    pub expandable: bool,
}

/// The shape a tree item is drawn with: one of those every frontend draws, which the
/// plugin picks for what its item is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemIcon {
    /// A store of data: a server, a database.
    Database,
    /// A group of items, drawn open while expanded.
    Folder,
    Table,
    /// What shows others' data: a view.
    Eye,
    /// Steps run in order: a procedure.
    Workflow,
    Function,
    Column,
    Key,
    /// What refers to something else: a foreign key.
    Link,
    /// An ordered list: an index.
    List,
    /// Anything else, and a shape a newer plugin draws that this frontend does not know.
    #[default]
    #[serde(other)]
    Other,
}

/// An item of the tree as the workspace keeps it: its children once loaded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreeNode {
    pub item: TreeItem,
    /// The entries of its context menu.
    pub actions: Vec<ItemAction>,
    /// `None` until first expanded.
    pub children: Option<Vec<TreeNode>>,
    pub loading: bool,
    /// Why its children could not be read.
    pub error: Option<String>,
}

impl TreeNode {
    /// The node of `item`, with the entries of its context menu.
    pub fn new(item: TreeItem, actions: Vec<ItemAction>) -> Self {
        Self { item, actions, children: None, loading: false, error: None }
    }

    /// The node `id`, here or below.
    pub fn find_mut<'a>(nodes: &'a mut [TreeNode], id: &str) -> Option<&'a mut TreeNode> {
        for node in nodes {
            if node.item.id == id {
                return Some(node);
            }
            if let Some(found) = node.children.as_deref_mut().and_then(|children| Self::find_mut(children, id)) {
                return Some(found);
            }
        }
        None
    }

    /// The node `id`, here or below.
    pub fn find<'a>(nodes: &'a [TreeNode], id: &str) -> Option<&'a TreeNode> {
        for node in nodes {
            if node.item.id == id {
                return Some(node);
            }
            if let Some(found) = node.children.as_deref().and_then(|children| Self::find(children, id)) {
                return Some(found);
            }
        }
        None
    }
}

/// A plugin's tree, as the right panel shows it in place of the files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginTree {
    /// The panel's title ("Databases").
    pub title: String,
    /// The top items; `None` until read.
    pub roots: Option<Vec<TreeNode>>,
    pub loading: bool,
    pub error: Option<String>,
}

/// The shape the entry of an action is drawn with: one of those every frontend draws, which
/// the plugin picks for what its action does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionIcon {
    /// Shows the item's rows.
    Rows,
    Edit,
    /// Shows what the item is made of.
    Design,
    /// Opens a query to write.
    Query,
    /// Writes the text that makes or uses the item.
    Script,
    Refresh,
    /// Anything else, and a shape a newer plugin draws that this frontend does not know.
    #[default]
    #[serde(other)]
    Other,
}

/// An entry of a tree item's context menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemAction {
    /// The plugin's id of the action, which it gets back.
    pub id: String,
    pub label: String,
    /// `Other` from a machine too old to say.
    #[serde(default)]
    pub icon: ActionIcon,
    /// Whether double-clicking the item does it.
    pub default: bool,
    /// The key of the tab it opens (a view's, or a text's); while that tab is open, the
    /// action shows it again rather than opening another.
    pub opens: Option<String>,
}

impl ItemAction {
    pub fn new(id: &str, label: &str, icon: ActionIcon) -> Self {
        Self { id: id.into(), label: label.into(), icon, default: false, opens: None }
    }

    pub fn by_default(mut self) -> Self {
        self.default = true;
        self
    }

    /// The action opens the tab with `key`.
    pub fn opening(mut self, key: impl Into<String>) -> Self {
        self.opens = Some(key.into());
        self
    }
}

/// A cell of a grid: its text, or no value at all.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub text: String,
    /// Whether it holds no value (SQL's `NULL`), which is not the empty text.
    pub null: bool,
}

impl Cell {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), null: false }
    }

    pub fn null() -> Self {
        Self { text: String::new(), null: true }
    }

    /// The cell as a grid shows it: `NULL` for no value.
    pub fn shown(&self) -> &str {
        match self.null {
            true => "NULL",
            false => &self.text,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridColumn {
    pub name: String,
    /// Drawn dimmed after the name (`int`, `nvarchar(200)`).
    pub type_name: String,
    /// Aligned to the right.
    pub numeric: bool,
    /// Part of what finds a row (a primary key).
    pub key: bool,
    /// Whether its cells can be changed, in an editable grid.
    pub editable: bool,
    /// The values its cells may take, offered when editing (`YES`/`NO`); free text when empty.
    pub choices: Vec<String>,
}

impl GridColumn {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>) -> Self {
        Self { name: name.into(), type_name: type_name.into(), numeric: false, key: false, editable: false, choices: Vec::new() }
    }
}

/// What happened to a row of an edited grid since it was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowState {
    #[default]
    Unchanged,
    Changed,
    Added,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridRow {
    pub cells: Vec<Cell>,
    pub state: RowState,
    /// The cells as they were read, for a changed or deleted row.
    pub original: Option<Vec<Cell>>,
}

impl GridRow {
    pub fn new(cells: Vec<Cell>) -> Self {
        Self { cells, state: RowState::Unchanged, original: None }
    }

    /// Whether the cell at `column` differs from what was read.
    pub fn is_changed(&self, column: usize) -> bool {
        match (&self.original, self.state) {
            (Some(original), RowState::Changed) => original.get(column) != self.cells.get(column),
            (_, RowState::Added) => true,
            _ => false,
        }
    }
}

/// Rows under columns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub columns: Vec<GridColumn>,
    pub rows: Vec<GridRow>,
    /// Whether there were more rows than it holds.
    pub truncated: bool,
    /// Whether its cells can be changed and rows added and deleted, then applied.
    pub editable: bool,
}

impl Grid {
    /// Whether rows were changed, added or deleted.
    pub fn has_changes(&self) -> bool {
        self.rows.iter().any(|row| row.state != RowState::Unchanged)
    }

    /// How many rows were changed, added or deleted.
    pub fn change_count(&self) -> usize {
        self.rows.iter().filter(|row| row.state != RowState::Unchanged).count()
    }

    /// Set the cell at `row`, `column`; `None` is no value.
    pub fn set_cell(&mut self, row: usize, column: usize, value: Option<String>) -> anyhow::Result<()> {
        anyhow::ensure!(self.editable, "These rows cannot be edited");
        let editable = self.columns.get(column).ok_or_else(|| anyhow::anyhow!("No column {column}"))?.editable;
        anyhow::ensure!(editable, "Column {} cannot be edited", self.columns[column].name);
        let row = self.rows.get_mut(row).ok_or_else(|| anyhow::anyhow!("No row {row}"))?;
        anyhow::ensure!(row.state != RowState::Deleted, "The row is deleted");
        let cell = match value {
            Some(text) => Cell::text(text),
            None => Cell::null(),
        };
        if row.state == RowState::Unchanged {
            row.original = Some(row.cells.clone());
            row.state = RowState::Changed;
        }
        row.cells[column] = cell;
        if row.state == RowState::Changed && row.original.as_ref() == Some(&row.cells) {
            row.state = RowState::Unchanged;
            row.original = None;
        }
        Ok(())
    }

    /// The rows at `rows` as lines of text, their cells separated by tabs; the column
    /// names first when `header` is set.
    pub fn lines(&self, rows: impl IntoIterator<Item = usize>, header: bool) -> Vec<String> {
        let names = header.then(|| self.columns.iter().map(|column| column.name.as_str()).collect::<Vec<_>>().join("\t"));
        let rows = rows.into_iter().filter_map(|index| self.rows.get(index)).map(|row| row.cells.iter().map(Cell::shown).collect::<Vec<_>>().join("\t"));
        names.into_iter().chain(rows).collect()
    }

    /// Add an empty row at the end; its index.
    pub fn add_row(&mut self) -> anyhow::Result<usize> {
        anyhow::ensure!(self.editable, "Rows cannot be added here");
        let cells = self.columns.iter().map(|_| Cell::null()).collect();
        self.rows.push(GridRow { cells, state: RowState::Added, original: None });
        Ok(self.rows.len() - 1)
    }

    /// Mark the rows at `rows` deleted; an added row goes at once.
    pub fn delete_rows(&mut self, rows: &[usize]) -> anyhow::Result<()> {
        anyhow::ensure!(self.editable, "Rows cannot be deleted here");
        let mut sorted = rows.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        for &index in sorted.iter().rev() {
            let row = self.rows.get_mut(index).ok_or_else(|| anyhow::anyhow!("No row {index}"))?;
            match row.state {
                RowState::Added => {
                    self.rows.remove(index);
                }
                RowState::Changed => {
                    row.state = RowState::Deleted;
                }
                RowState::Unchanged => {
                    row.original = Some(row.cells.clone());
                    row.state = RowState::Deleted;
                }
                RowState::Deleted => {}
            }
        }
        Ok(())
    }

    /// Undo every change: added rows go, changed and deleted rows get back what was read.
    pub fn revert(&mut self) {
        self.rows.retain(|row| row.state != RowState::Added);
        for row in &mut self.rows {
            if let Some(original) = row.original.take() {
                row.cells = original;
            }
            row.state = RowState::Unchanged;
        }
    }
}

/// What a view shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ViewBody {
    Grid(Grid),
    /// Lines of text (the messages of a query).
    Text(String),
}

/// A grid or text a plugin shows in a tab: of the editor (a table's rows to edit, its
/// design), or of the bottom panel (a query's results).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The plugin's key of the view (`data:CRM.dbo.Customers`), which it gets back when the
    /// view is refreshed or applied; opening a view with the key of an open one replaces it.
    pub key: String,
    pub title: String,
    pub body: ViewBody,
    /// What is drawn under it (`50 rows · 42 ms`).
    pub status: String,
    /// What went wrong, drawn in place of the status.
    pub error: Option<String>,
}

impl View {
    pub fn grid(&self) -> Option<&Grid> {
        match &self.body {
            ViewBody::Grid(grid) => Some(grid),
            ViewBody::Text(_) => None,
        }
    }

    pub fn grid_mut(&mut self) -> Option<&mut Grid> {
        match &mut self.body {
            ViewBody::Grid(grid) => Some(grid),
            ViewBody::Text(_) => None,
        }
    }

    /// The view as lines of text: a grid's column names, then its rows, separated by tabs.
    pub fn text_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = match &self.body {
            ViewBody::Text(text) => text.lines().map(str::to_string).collect(),
            ViewBody::Grid(grid) => grid.lines(0..grid.rows.len(), true),
        };
        match &self.error {
            Some(error) => lines.push(error.clone()),
            None => lines.push(self.status.clone()),
        }
        lines
    }
}

/// A word a document's completion offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    pub label: String,
    /// What it is: `keyword`, `table`, `view`, `column`, `function`, `schema`, `database`.
    pub kind: String,
    /// Drawn dimmed beside it (a column's type and table).
    pub detail: String,
    /// What is typed when it is picked, when it is not the label (a quoted name).
    pub insert: Option<String>,
}

/// How a plugin's projects run the text of their documents (a SQL server's queries).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextRunner {
    /// The extension of the documents it runs, which their highlighting follows (`sql`).
    pub extension: String,
    /// What a document's context is called (`Database`): where its text runs.
    pub context_label: String,
}

/// What a plugin asks the workspace to do once it has done its part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    /// Show `view` in a tab of the editor, replacing an open one with its key.
    OpenView(View),
    /// Open a new text tab that is never saved (a query), with its context; run its text
    /// at once when `run` is set. Untitled, it is numbered (`Query 3.sql`). Its `key`, when
    /// it has one, is what an [`ItemAction`] that opens it says.
    OpenText { title: Option<String>, key: Option<String>, text: String, context: Option<String>, run: bool },
    /// Show these views under the document whose run made them, in place of its earlier
    /// results.
    Results(Vec<View>),
    /// Read the children of the tree item again (the whole tree for `None`).
    RefreshItem(Option<String>),
    Status(String),
}
