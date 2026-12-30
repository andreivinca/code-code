//! The document tabs and the explorer that opens them.

use std::any::type_name;

use code_code_core::explorer::{ancestors_of, file_id};
use code_code_core::state::{ChangesLayout, RightPanelTab};
use code_code_core::workspace::{Command, Unsaved};
use gpui_kit::component::list::ListItem;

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

#[gpui_kit::test]
fn a_changed_file_is_revealed_in_the_explorer_from_its_menu(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let file = fixture.app.join("src").join("new.rs");
    std::fs::create_dir(fixture.app.join("src")).unwrap();
    std::fs::write(&file, "").unwrap();
    let current = fixture.ide.read().current().unwrap();
    fixture.until("the explorer lists the file", cx, |_, _| {
        let workspace = current.read();
        workspace.explorer().is_some_and(|root| ancestors_of(root, &file_id(&file), &mut Vec::new()))
    });
    fixture.ide.update(|ide| ide.change_window(|window| window.set_changes_layout(ChangesLayout::List)));
    fixture.update(cx, |shell, cx| {
        shell.current_view().unwrap().update(cx, |view, cx| view.show_changes(Since::Commit, None, cx));
    });
    let row = 0_usize;
    fixture.until("the changes list the file", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| !window.find_all(row).is_empty()).unwrap()
    });
    cx.update_window(fixture.window, |_, window, cx| window.within(type_name::<ListItem>()).right_click(row, cx)).unwrap();
    cx.run_until_parked();
    let reveal = 0_usize;
    fixture.wait("popup-menu", false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.within("popup-menu").click(reveal, cx)).unwrap();
    fixture.until("the explorer shows the file", cx, |this, _| {
        this.ide.read().window().right_panel_tab() == RightPanelTab::Explorer && current.read().reveal_request().0 == Some(file.as_path())
    });
}

#[gpui_kit::test]
fn a_file_is_saved_from_its_menu_where_the_user_picks(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    fixture.until("the explorer loaded", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.read().explorer().is_some())
    });
    let explorer = if cfg!(target_os = "macos") {
        "cmd-shift-e"
    } else {
        "ctrl-shift-e"
    };
    for key in [explorer, "down", "up", "shift-f10"] {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    let save_as = 3_usize;
    fixture.wait("popup-menu", false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.within("popup-menu").click(save_as, cx)).unwrap();
    cx.run_until_parked();
    let target = fixture.notes.join("copy.rs");
    cx.simulate_new_path_selection(|_| Some(target.clone()));
    fixture.until("the copy is written", cx, |_, _| std::fs::read_to_string(&target).is_ok_and(|text| text == "fn main() {}\n"));
}
