//! The desktop user interface of code-code: one implementation of a frontend for
//! the engine (`code-code-core`). It draws what the engine holds and turns the
//! user's clicks and keys into calls on it; the engine does the work.
//!
//! The engine runs on the UI thread: its tasks are driven from GPUI's foreground
//! executor, and its events reach the views through the `shell::Shell`.

mod network;
mod palettes;
mod panels;
mod shell;
mod terminal;
mod theme;
mod ui;
mod updates;
mod workspace;

use std::future;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::plugin::Plugins;
use code_code_core::plugin::icons::KindLook;
use code_code_core::runtime;
use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::*;

/// Open the window and run until the app quits; `open` is a project file or folder
/// to show, `plugins` the kinds of project the app knows. The window shows this machine's own
/// code-code, which goes on when it closes unless a UI started it.
pub fn run(open: Option<PathBuf>, plugins: Plugins) -> anyhow::Result<()> {
    let looks = plugins.looks();
    let (pages, opened_pages) = smol::channel::unbounded();
    let ide = Ide::attached(plugins, "desktop", |ide| Rc::new(shell::DesktopWindow::new(ide, pages)))?;
    let assets = ui::icons::AppAssets::new(&looks);
    gpui_kit::application()
        .with_assets(assets)
        .run(move |cx| {
            init(looks, cx);
            if let Some(dir) = code_code_chat::kept::outbox_dir() {
                agent_chat_ui::outbox::keep_unsent_in(&dir, cx);
            }
            updates::start(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1400.), px(900.)), cx)),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| shell::Shell::new(ide, open, opened_pages, window, cx)))
                .detach_and_log_err(cx);
        });
    Ok(())
}

/// Set up what the window needs: the components, the kinds of project as `looks` draws
/// them, the theme, the keys, the chat's runtime, and the engine's tasks, driven from the
/// UI loop.
fn init(looks: Vec<KindLook>, cx: &mut App) {
    gpui_kit::init(cx);
    cx.set_global(ui::icons::KindLooks(looks));
    Theme::change(ThemeMode::Dark, None, cx);
    theme::apply(cx);
    workspace::bind_keys(cx);
    shell::bind_keys(cx);
    // After the app's own keys: it keeps them, and binds the chat's in the chat's context.
    agent_chat_ui::keymap::apply_embedded(cx);
    agent_chat_ui::windows::init(code_code_chat::runtime::handle(), cx);
    cx.set_global(agent_chat_ui::theme::EmbeddedBackground(rgb(theme::CHAT_BACKGROUND).into()));
    cx.foreground_executor().spawn(runtime::run(future::pending::<()>())).detach();
}
