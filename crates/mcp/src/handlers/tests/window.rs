//! What agents ask a window for, when the windows are attached to the engine from
//! processes of their own.

use std::cell::RefCell;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::events::FrontendId;
use code_code_core::ide::ProjectRef;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::remote::Window;
use code_code_core::runtime::{self, LocalFuture, Model};
use code_code_core::testing::Scratch;
use serde_json::{Value, json};

use super::super::{Asker, call_tool};
use crate::layout::SHOW_CHAT;
use crate::window::OPEN_IN_BROWSER;
use crate::{Tool, ToolArgs, ToolId};

/// A window with one tool, which remembers what it was asked.
struct FakeWindow {
    tool: &'static str,
    called: RefCell<Vec<String>>,
    shown: RefCell<Vec<ProjectRef>>,
}

impl FakeWindow {
    /// A window with `tool`, attached to `ide` as the one used last.
    fn attached(ide: &Model<Ide>, tool: &'static str) -> Rc<Self> {
        let window = Rc::new(Self { tool, called: RefCell::default(), shown: RefCell::default() });
        ide.update(|ide| ide.attach_window(FrontendId::next(), window.clone()));
        window
    }
}

impl Window for FakeWindow {
    fn tools(&self) -> Vec<String> {
        vec![self.tool.to_string()]
    }

    fn call(&self, name: String, _: Value) -> LocalFuture<anyhow::Result<Value>> {
        self.called.borrow_mut().push(name);
        Box::pin(async { Ok(json!({ "done": true })) })
    }

    fn show(&self, project: ProjectRef, _: Option<String>) -> LocalFuture<anyhow::Result<()>> {
        self.shown.borrow_mut().push(project);
        Box::pin(async { Ok(()) })
    }

    fn open_file(&self, _: ProjectRef, _: Value) -> LocalFuture<anyhow::Result<Value>> {
        Box::pin(async { anyhow::bail!("No project of another machine is open") })
    }
}

fn call(ide: &Model<Ide>, tool: ToolId, args: Value) -> anyhow::Result<Value> {
    runtime::block_on(call_tool(ide, tool, &ToolArgs::new(args), Asker::Free { home: None }, None))
}

#[test]
fn a_window_tool_runs_in_the_window_used_last_that_has_it() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let show_chat = || call(&ide, ToolId::Window(SHOW_CHAT.into()), json!({}));
    assert!(show_chat().unwrap_err().to_string().contains("No window"));
    let desktop = FakeWindow::attached(&ide, SHOW_CHAT);
    let terminal = FakeWindow::attached(&ide, SHOW_CHAT);
    let browser = FakeWindow::attached(&ide, OPEN_IN_BROWSER);
    assert_eq!(show_chat().unwrap(), json!({ "done": true }));
    assert_eq!(*terminal.called.borrow(), [SHOW_CHAT]);
    assert!(desktop.called.borrow().is_empty() && browser.called.borrow().is_empty());
}

#[test]
fn a_file_an_agent_opens_shows_its_project_in_the_window_used_last() {
    let scratch = Scratch::new("window-open-file");
    std::fs::create_dir_all(&scratch.0).unwrap();
    std::fs::write(scratch.0.join("note.txt"), "a note").unwrap();
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;
    let project = ide.read().projects()[ix].reference();
    let first = FakeWindow::attached(&ide, SHOW_CHAT);
    let last = FakeWindow::attached(&ide, SHOW_CHAT);
    let file = json!({ "path": project.path.join("note.txt") });
    call(&ide, ToolId::Server(Tool::ReadFile), file.clone()).unwrap();
    assert!(last.shown.borrow().is_empty());
    call(&ide, ToolId::Server(Tool::OpenFile), file).unwrap();
    assert_eq!(*last.shown.borrow(), [project]);
    assert!(first.shown.borrow().is_empty());
}
