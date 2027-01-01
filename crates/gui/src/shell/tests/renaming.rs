//! Renaming a thread from the menu of its row, wherever a list has it.

use super::*;

impl Fixture {
    /// Right click the row `row` of a thread and choose Rename, which asks for the new title.
    fn choose_rename(&self, row: String, cx: &mut TestAppContext) {
        self.wait(row.clone(), false, cx);
        cx.update_window(self.window, |_, window, cx| window.right_click(row, cx)).unwrap();
        cx.run_until_parked();
        self.wait("popup-menu", false, cx);
        let rename = 0_usize;
        cx.update_window(self.window, |_, window, cx| window.within("popup-menu").click(rename, cx)).unwrap();
        cx.run_until_parked();
        self.wait("thread-title", false, cx);
    }

    /// Type `title` over the one asked about, then press `key`.
    fn type_title(&self, title: &str, key: &str, cx: &mut TestAppContext) {
        cx.simulate_input(self.window, title);
        cx.update_window(self.window, |_, window, cx| window.press(key, cx)).unwrap();
        self.wait("thread-title", true, cx);
    }

    /// What the title bar's list calls the thread `id`, closed or not.
    fn title_in_lists(&self, id: &ThreadId, cx: &App) -> Option<String> {
        use agent_chat_ui::active::ThreadSet;
        let threads = self.shell.read(cx).threads.read(cx);
        [ThreadSet::Active, ThreadSet::History].into_iter().flat_map(|set| threads.rows(set, cx)).find(|row| row.dot.id == *id).map(|row| row.dot.title)
    }

    fn until_titled(&self, id: &ThreadId, title: &str, cx: &mut TestAppContext) {
        self.until("the host has the title", cx, |this, cx| this.thread(id).title == title && this.title_in_lists(id, cx).as_deref() == Some(title));
    }
}

#[gpui_kit::test]
fn a_thread_is_renamed_from_its_row_in_the_projects_panel(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.send(&id, cx);
    let before = fixture.thread(&id).title;
    let row = format!("thread-row-{}-{id}", fixture.ide.read().active().unwrap());

    fixture.choose_rename(row.clone(), cx);
    fixture.type_title("Given up", "escape", cx);
    fixture.choose_rename(row.clone(), cx);
    fixture.type_title(" ", "enter", cx);
    assert_eq!(cx.update(|cx| fixture.title_in_lists(&id, cx)), Some(before.clone()));
    assert_eq!(fixture.thread(&id).title, before);

    fixture.choose_rename(row, cx);
    fixture.type_title("Release notes", "enter", cx);
    assert_eq!(cx.update(|cx| fixture.title_in_lists(&id, cx)).as_deref(), Some("Release notes"));
    fixture.until_titled(&id, "Release notes", cx);
}

#[gpui_kit::test]
fn the_title_switch_renames_open_and_closed_threads_and_stays_open(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    fixture.press_close(&first, cx);
    fixture.until("the first closes", cx, |this, _| this.thread(&first).active_at_ms == Some(0));

    for (row, id, title) in [(format!("active-{second}"), &second, "Still open"), (format!("closed-{first}"), &first, "Closed before")] {
        fixture.choose_rename(row.clone(), cx);
        fixture.type_title(title, "enter", cx);
        fixture.until_titled(id, title, cx);
        assert!(fixture.shows(row, cx), "the list closed");
    }
    assert_eq!(fixture.thread(&first).active_at_ms, Some(0), "the rename opened the thread");
}
