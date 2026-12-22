//! Choosing the project of a thread not started yet.

use super::*;

#[gpui_kit::test]
fn the_thread_project_picker_searches_folded_machines_and_resets_on_reopen(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let app = fixture.ide.read().index_of(&Fixture::owner(&fixture.app)).unwrap();
    let notes = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    let machine = ("thread-project-machine", 0usize);
    let current = ("thread-project-option", app);
    let other = ("thread-project-option", notes);
    fixture.click("thread-project", cx);
    assert!(fixture.shows(current, cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert_eq!(window.find(current).selected(), Some(true));
        assert_eq!(window.find(other).selected(), Some(false));
        assert_eq!(window.find(machine).expanded(), Some(true));
        assert!(window.find(machine).bounds().top() >= window.find("thread-project").bounds().bottom());
    }).unwrap();
    fixture.click(machine, cx);
    assert!(!fixture.shows(other, cx));
    cx.update_window(fixture.window, |_, window, cx| window.input("NotEs", cx)).unwrap();
    assert!(fixture.shows(other, cx));
    assert!(!fixture.shows(current, cx));
    cx.update_window(fixture.window, |_, window, cx| window.input("xyz", cx)).unwrap();
    assert!(fixture.shows("thread-project-empty", cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    assert!(!fixture.shows("thread-project-empty", cx));
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click("thread-project", cx);
    assert!(fixture.shows(current, cx));
    assert!(fixture.shows(other, cx));
    fixture.click(current, cx);
    assert!(!fixture.shows(machine, cx));
    fixture.until_both_show(&id, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_thread_project_picker_accepts_a_search_from_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click("thread-project", cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("notes", cx)).unwrap();
    let ix = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    assert!(fixture.shows(("thread-project-option", ix), cx));
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.until("the filtered project opens", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    assert_eq!(fixture.shown_dir().as_ref(), Some(&fixture.notes));
    assert!(!fixture.thread(&id).is_started());
}

#[gpui_kit::test]
fn the_thread_project_picker_moves_an_unsent_message_and_closes_the_empty_source(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let ix = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    fixture.wait("thread-project", false, cx);
    fixture.click(format!("thread-composer-{id}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("draft", cx)).unwrap();
    fixture.click("thread-project", cx);
    fixture.click(("thread-project-option", ix), cx);
    assert_eq!(fixture.shown_dir().as_ref(), Some(&fixture.notes));
    fixture.until("the notes thread has the draft", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx)
            && this.chat_thread(&this.notes, cx).is_some_and(|id| this.thread(&id).draft_text() == Some("draft"))
    });
    fixture.until("the empty source closes", cx, |this, _| {
        let source = this.thread(&id);
        source.active_at_ms == Some(0) && source.draft_text().is_none()
    });
    let target = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    assert_eq!(canonical(Path::new(&fixture.thread(&target).cwd)).unwrap(), fixture.notes);
    fixture.wait("thread-project", false, cx);
    fixture.click(format!("thread-composer-{target}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.until("the new project receives the message", cx, |this, _| this.thread(&target).is_started());
    fixture.wait("thread-project", true, cx);
    assert!(!fixture.thread(&id).is_started());
}

#[gpui_kit::test]
fn leaving_a_pending_thread_project_change_keeps_the_source_draft(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.click(format!("thread-composer-{id}"), cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("keep", cx)).unwrap();
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes is open", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    let (source, target, store) = cx.update(|cx| {
        let chats = &fixture.shell.read(cx).chat.read(cx).chats;
        let notes = &chats[&Fixture::owner(&fixture.notes)];
        (chats[&Fixture::owner(&fixture.app)].view.downgrade(), notes.view.clone(), notes.store.clone())
    });
    let ready = cx.update(|cx| store.read(cx).creation().clone());
    cx.update(|cx| {
        store.update(cx, |store, cx| store.set_creation(CreationState::Loading, cx));
        target.update(cx, |view, cx| view.start_new_from(source, id.clone(), cx));
    });
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    cx.update(|cx| store.update(cx, |store, cx| store.set_creation(ready, cx)));
    fixture.until("the background creation finishes", cx, |this, cx| this.chat_thread(&this.notes, cx).is_some());
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.until("the original draft remains", cx, |this, _| this.thread(&id).draft_text() == Some("keep"));
    fixture.until_both_show(&id, &fixture.app, cx);
}
