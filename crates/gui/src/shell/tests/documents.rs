//! The document tabs and the explorer that opens them.

use code_code_core::workspace::{Command, Unsaved};

use super::*;

#[gpui_kit::test]
fn the_close_tab_key_closes_the_subagent_shown_and_not_the_file_behind_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let thread = fixture.new_thread(cx);
    fixture.until_both_show(&thread, &fixture.app, cx);
    let file = fixture.app.join("lib.rs");
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update_window(fixture.window, |_, window, cx| {
        let view = fixture.shell.read(cx).current_view().unwrap();
        view.update(cx, |view, cx| view.open_file(file, window, cx));
    })
    .unwrap();
    let open_files = |this: &Fixture| this.ide.read().current().unwrap().read().docs().len();
    fixture.until("the file is open", cx, |this, _| open_files(this) == 1);
    fixture.update(cx, |shell, cx| {
        let subagent = cx.new(|cx| AgentView::new(store, thread, ItemId::new(), cx));
        shell.current_view().unwrap().update(cx, |view, cx| view.show_subagent(subagent, cx));
    });
    assert!(fixture.shows(("agent-tab", 0_usize), cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("ctrl-f4", cx)).unwrap();
    assert!(!fixture.shows(("agent-tab", 0_usize), cx));
    assert_eq!(open_files(&fixture), 1);
}

#[gpui_kit::test]
fn enter_opens_the_file_selected_with_the_explorer_arrows_and_gives_it_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    fixture.until("the explorer loaded", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.read().explorer().is_some())
    });
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        }).unwrap();
        cx.run_until_parked();
    };
    let explorer = if cfg!(target_os = "macos") {
        "cmd-shift-e"
    } else {
        "ctrl-shift-e"
    };
    press(explorer, cx);
    press("down", cx);
    press("up", cx);
    let current = fixture.ide.read().current().unwrap();
    assert!(current.read().docs().is_empty());
    press("enter", cx);
    assert_eq!(current.read().docs().active().map(|doc| doc.path.clone()), Some(fixture.app.join("lib.rs")));
    press("x", cx);
    assert_eq!(current.read().docs()[0].text(), Some("xfn main() {}\n"));
    press(explorer, cx);
    press("enter", cx);
    press("y", cx);
    assert_eq!(current.read().docs().len(), 1);
    assert_eq!(current.read().docs()[0].text(), Some("xyfn main() {}\n"));
}

#[gpui_kit::test]
fn a_file_open_again_under_another_id_keeps_its_editor(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let path = fixture.app.join("lib.rs");
    let current = fixture.ide.read().current().unwrap();
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    drop(current.send(Command::OpenFile { path: path.clone(), focus: true }));
    cx.run_until_parked();
    press("down", cx);
    let id = current.read().docs()[0].id();
    drop(current.send(Command::CloseDocument { id, unsaved: Unsaved::Keep }));
    drop(current.send(Command::OpenFile { path, focus: true }));
    cx.run_until_parked();
    assert_ne!(current.read().docs()[0].id(), id);
    press("x", cx);
    assert_eq!(current.read().docs()[0].text(), Some("fn main() {}\nx"));
    press(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" }, cx);
    assert_eq!(current.read().docs()[0].text(), Some("fn main() {}\n"));
}
