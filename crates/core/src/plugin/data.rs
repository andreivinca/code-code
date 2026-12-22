//! Projects of data, such as a SQL server: a tree in place of the files, texts that
//! run (queries), and grids of rows the user changes and applies.

use super::view::{Completion, Effect, Grid, ItemAction, PluginFuture, TextRunner, TreeItem};

/// The data of an open project that is a server, as its plugin reads and changes it.
pub trait DataModel {
    /// The title of the tree the right panel shows in place of the files.
    fn tree_title(&self) -> &str;

    /// The children of tree item `parent`, or the top items for `None`.
    fn tree_children(&self, parent: Option<&str>) -> PluginFuture<Vec<TreeItem>>;

    /// The entries of tree item `item`'s context menu.
    fn item_actions(&self, item: &TreeItem) -> Vec<ItemAction>;

    /// Do action `action` of tree item `item`.
    fn run_item_action(&self, item: &TreeItem, action: &str) -> PluginFuture<Vec<Effect>>;

    /// How the text of its documents runs.
    fn text_runner(&self) -> TextRunner;

    /// The contexts a document's text can run in (the server's databases).
    fn contexts(&self) -> PluginFuture<Vec<String>>;

    /// The context a new document runs in, until the user picks another.
    fn default_context(&self) -> Option<String>;

    /// Run `text` in `context`; `source` names where it came from (a document's title).
    fn run_text(&self, text: &str, context: Option<&str>, source: &str) -> PluginFuture<Vec<Effect>>;

    /// Stop the text that runs.
    fn cancel_run(&self) -> PluginFuture<()>;

    /// What may be typed at byte `offset` of `text`, a document running in `context`.
    fn completions(&self, text: &str, offset: usize, context: Option<&str>) -> PluginFuture<Vec<Completion>>;

    /// What applying the changes of `grid`, the grid of view `key`, would do, as the user
    /// reads it before applying (the statements that will run).
    fn describe_changes(&self, key: &str, grid: &Grid) -> anyhow::Result<String>;

    /// Apply the changes of `grid`, the grid of view `key`; the effects show it again.
    fn apply_changes(&self, key: &str, grid: &Grid) -> PluginFuture<Vec<Effect>>;

    /// Read view `key` again.
    fn refresh_view(&self, key: &str) -> PluginFuture<Vec<Effect>>;
}
