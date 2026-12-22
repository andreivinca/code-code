//! The document tabs and the explorer that opens them.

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
fn enter_opens_the_file_selected_with_the_explorer_arrows(cx: &mut TestAppContext) {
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
    press(if cfg!(target_os = "macos") {
        "cmd-shift-e"
    } else {
        "ctrl-shift-e"
    }, cx);
    press("down", cx);
    press("up", cx);
    let current = fixture.ide.read().current().unwrap();
    assert!(current.read().docs().is_empty());
    press("enter", cx);
    assert_eq!(current.read().docs().active().map(|doc| doc.path.clone()), Some(fixture.app.join("lib.rs")));
    press("enter", cx);
    assert_eq!(current.read().docs().len(), 1);
}
