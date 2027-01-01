//! The terminal user interface of code-code: a frontend for the engine
//! (`code-code-core`) beside the desktop's (`code-code-gui`), laid out as it is. It draws
//! what the engine holds and turns the user's keys and clicks into calls on it; the engine
//! does the work, in this machine's own code-code (`code-code serve`), which this one is
//! attached to.
//!
//! Everything runs on the engine's thread: the `App` draws, then waits for a key,
//! an event of the engine or an answer of its own, and draws again.

mod app;
mod bars;
mod chats;
mod documents;
mod input;
mod layout;
mod overlays;
mod panels;
mod screen;
mod ui;
mod workspace;

use std::path::PathBuf;
use std::rc::Rc;

use agent_chat_model::outbox::Outbox;
use code_code_chat::kept::outbox_dir;
use code_code_core::Ide;
use code_code_core::plugin::Plugins;
use code_code_core::runtime;
use code_code_mcp::LayoutWindow;
use code_code_tui_kit::theme::Colors;

/// Show the engine in this terminal until the user quits; `open` is a project file or
/// folder to show, `plugins` the kinds of project the app knows.
pub fn run(open: Option<PathBuf>, plugins: Plugins) -> anyhow::Result<()> {
    // The projects' terminals change what the environment says of the terminal.
    let colors = Colors::of_terminal();
    runtime::block_on(async move {
        let looks = plugins.looks();
        let ide = Ide::attached(plugins, "tui", |ide| Rc::new(LayoutWindow::new(ide)))?;
        let outbox = outbox_dir().map(|dir| Outbox::open(&dir)).unwrap_or_default();
        let screen = screen::Screen::open(colors)?;
        app::App::new(ide, outbox, looks, colors).run(open, screen).await
    })
}
