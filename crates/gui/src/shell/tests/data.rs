//! A project that is a server with one table, for the grids plugins show: its rows typed
//! in, picked and deleted as a person does, then applied by the plugin.

use std::path::Path;
use std::sync::{Arc, Mutex};

use code_code_core::plugin::view::{Cell, Completion, Effect, Grid, GridColumn, GridRow, ItemAction, PluginFuture, RowState, TextRunner, TreeItem, View, ViewBody};
use code_code_core::plugin::{BuildPlan, BuildScope, DataModel, Plugins, ProjectFolder, ProjectModel, ProjectPlugin, RunMenu, Scan, StartPlan, ToolInstall};
use code_code_core::workspace::Command;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, ClipboardItem, TestAppContext};

use super::Fixture;

/// The grids whose changes were applied.
type Applied = Arc<Mutex<Vec<Grid>>>;

/// The databases the server answers with; it cannot be reached while there are none.
type Databases = Arc<Mutex<Option<Vec<String>>>>;

#[derive(Clone, Default)]
struct ServerPlugin {
    applied: Applied,
    databases: Databases,
}

impl ProjectPlugin for ServerPlugin {
    fn kind(&self) -> &'static str {
        "server"
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.join("lib.rs").is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(Server { folder: ProjectFolder::open(path)?, plugin: self.clone() }))
    }

    fn icon(&self) -> &'static str {
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }
}

struct Server {
    folder: ProjectFolder,
    plugin: ServerPlugin,
}

impl ProjectModel for Server {
    fn path(&self) -> &Path {
        &self.folder.dir
    }

    fn dir(&self) -> &Path {
        &self.folder.dir
    }

    fn name(&self) -> &str {
        &self.folder.name
    }

    fn noun(&self) -> &'static str {
        "Server"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.folder.dir.clone();
        Box::new(move || Scan::of_folder(&dir, Vec::new()))
    }

    fn run_menu(&self) -> Option<RunMenu> {
        None
    }

    fn build_plan(&self, _: &BuildScope, _: bool) -> anyhow::Result<BuildPlan> {
        anyhow::bail!("A server builds nothing")
    }

    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        anyhow::bail!("A server starts nothing")
    }

    fn data(&self) -> Option<&dyn DataModel> {
        Some(self)
    }
}

/// The table, whose rows are `names`.
fn table(names: &[&str]) -> View {
    let name = GridColumn { editable: true, ..GridColumn::new("Name", "text") };
    let rows = names.iter().map(|name| GridRow::new(vec![Cell::text(*name)])).collect();
    let grid = Grid { columns: vec![name], rows, truncated: false, editable: true };
    View { key: "table".into(), title: "People".into(), body: ViewBody::Grid(grid), status: String::new(), error: None }
}

fn done<T: 'static>(value: T) -> PluginFuture<T> {
    Box::pin(std::future::ready(Ok(value)))
}

impl DataModel for Server {
    fn tree_title(&self) -> &str {
        "Tables"
    }

    fn tree_children(&self, _: Option<&str>) -> PluginFuture<Vec<TreeItem>> {
        done(Vec::new())
    }

    fn item_actions(&self, _: &TreeItem) -> Vec<ItemAction> {
        Vec::new()
    }

    fn run_item_action(&self, _: &TreeItem, _: &str) -> PluginFuture<Vec<Effect>> {
        done(Vec::new())
    }

    fn text_runner(&self) -> TextRunner {
        TextRunner { extension: "sql".into(), context_label: "Database".into() }
    }

    fn contexts(&self) -> PluginFuture<Vec<String>> {
        let databases = self.plugin.databases.lock().unwrap().clone();
        Box::pin(std::future::ready(databases.ok_or_else(|| anyhow::anyhow!("The server cannot be reached"))))
    }

    fn default_context(&self) -> Option<String> {
        None
    }

    fn run_text(&self, _: &str, _: Option<&str>, _: &str) -> PluginFuture<Vec<Effect>> {
        done(vec![Effect::OpenView(table(&["Ada"]))])
    }

    fn cancel_run(&self) -> PluginFuture<()> {
        done(())
    }

    fn completions(&self, _: &str, _: usize, _: Option<&str>) -> PluginFuture<Vec<Completion>> {
        done(Vec::new())
    }

    fn describe_changes(&self, _: &str, _: &Grid) -> anyhow::Result<String> {
        Ok(String::new())
    }

    fn apply_changes(&self, _: &str, grid: &Grid) -> PluginFuture<Vec<Effect>> {
        self.plugin.applied.lock().unwrap().push(grid.clone());
        done(vec![Effect::OpenView(table(&["Grace"]))])
    }

    fn refresh_view(&self, _: &str) -> PluginFuture<Vec<Effect>> {
        done(vec![Effect::OpenView(table(&["Ada"]))])
    }
}

/// A window on the project of `plugin`, once its chat's first thread shows: that takes the
/// keyboard, which a query opened before would lose.
fn with_server(plugin: ServerPlugin, cx: &mut TestAppContext) -> Fixture {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(plugin)], vec![]), cx);
    fixture.until("the chat starts a thread", cx, |this, cx| this.shows_new_thread(&this.app, cx));
    fixture
}

/// The grid of the table open.
fn grid(fixture: &Fixture) -> Option<Grid> {
    let current = fixture.ide.read().current()?;
    current.read().docs().iter().find_map(|doc| doc.view()?.grid().cloned())
}

/// Open the table, as a query that ran does.
fn open_table(fixture: &Fixture, cx: &mut TestAppContext) {
    let current = fixture.ide.read().current().unwrap();
    drop(current.send(Command::NewText { text: "select".into(), context: None, run: true }));
    fixture.until("the table shows", cx, |this, _| grid(this).is_some());
}

#[gpui_kit::test]
fn a_cell_typed_in_a_grid_is_kept_until_applied(cx: &mut TestAppContext) {
    let plugin = ServerPlugin::default();
    let applied = plugin.applied.clone();
    let fixture = with_server(plugin, cx);
    open_table(&fixture, cx);
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.press(key, cx)).unwrap();
        cx.run_until_parked();
    };
    let select_all = match cfg!(target_os = "macos") {
        true => "cmd-a",
        false => "ctrl-a",
    };
    let type_name = |name: &str, cx: &mut TestAppContext| {
        press("f2", cx);
        press(select_all, cx);
        cx.update_window(fixture.window, |_, window, cx| window.input(name, cx)).unwrap();
    };

    fixture.click(("grid-cell", 0_usize), cx);
    type_name("Lovelace", cx);
    press("escape", cx);
    assert_eq!(grid(&fixture).unwrap().change_count(), 0, "Escape keeps what was read");

    type_name("Grace", cx);
    press("enter", cx);
    let changed = grid(&fixture).unwrap();
    assert_eq!((changed.rows[0].cells[0].text.as_str(), changed.rows[0].state), ("Grace", RowState::Changed));
    assert!(applied.lock().unwrap().is_empty());

    fixture.click("grid-apply", cx);
    fixture.until("the changes are applied", cx, |this, _| grid(this).is_some_and(|grid| grid.change_count() == 0));
    assert_eq!(applied.lock().unwrap()[0].rows[0].cells[0].text, "Grace");

    fixture.click(("grid-cell", 0_usize), cx);
    press("delete", cx);
    assert_eq!(grid(&fixture).unwrap().rows[0].state, RowState::Deleted);
    fixture.click("grid-revert", cx);
    fixture.until("the row is back", cx, |this, _| grid(this).is_some_and(|grid| grid.rows[0].state == RowState::Unchanged));
}

#[gpui_kit::test]
fn an_added_row_takes_what_is_pasted_and_goes_with_escape(cx: &mut TestAppContext) {
    let fixture = with_server(ServerPlugin::default(), cx);
    open_table(&fixture, cx);
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.press(key, cx)).unwrap();
        cx.run_until_parked();
    };
    let paste = match cfg!(target_os = "macos") {
        true => "cmd-v",
        false => "ctrl-v",
    };
    let names = || grid(&fixture).unwrap().rows.iter().map(|row| row.cells[0].shown().to_string()).collect::<Vec<_>>();

    fixture.click("grid-add-row", cx);
    fixture.until("the row is added", cx, |this, _| grid(this).is_some_and(|grid| grid.rows.len() == 2));
    cx.write_to_clipboard(ClipboardItem::new_string("Grace\nLinus\n".into()));
    press(paste, cx);
    assert_eq!(names(), ["Ada", "Grace", "Linus"]);

    press("f2", cx);
    press("escape", cx);
    assert_eq!(names(), ["Ada", "Grace", "Linus"], "Escape gives up what is typed first");
    press("escape", cx);
    assert_eq!(names(), ["Ada", "Linus"]);
    press("escape", cx);
    assert_eq!(names(), ["Ada", "Linus"], "The row read stays, and so do the rows not selected");
}

#[gpui_kit::test]
fn a_query_s_databases_are_asked_for_again_each_time_their_menu_opens(cx: &mut TestAppContext) {
    let plugin = ServerPlugin::default();
    let databases = plugin.databases.clone();
    let fixture = with_server(plugin, cx);
    let current = fixture.ide.read().current().unwrap();
    drop(current.send(Command::NewText { text: "select".into(), context: None, run: false }));
    let entry = |cx: &mut App| {
        cx.update_window(fixture.window, |_, window, _| {
            window.try_find("popup-menu")?;
            window.within("popup-menu").try_find(0_usize)?.label().map(str::to_owned)
        })
        .unwrap()
    };
    let press_escape = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    };

    fixture.click("query-context", cx);
    fixture.until("the menu says why it is empty", cx, |_, cx| entry(cx).as_deref() == Some("The server cannot be reached"));
    press_escape(cx);
    fixture.until("the menu is closed", cx, |_, cx| entry(cx).is_none());

    *databases.lock().unwrap() = Some(vec!["crm".to_string()]);
    fixture.click("query-context", cx);
    fixture.until("the menu lists the databases", cx, |_, cx| entry(cx).as_deref() == Some("crm"));
    cx.update_window(fixture.window, |_, window, cx| window.within("popup-menu").click(0_usize, cx)).unwrap();
    fixture.until("the query runs in the database picked", cx, |_, _| {
        current.read().docs().active().is_some_and(|doc| doc.context() == Some("crm"))
    });
}
