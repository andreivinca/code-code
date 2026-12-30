//! The IDE below the chat shows where the thread shown works.

use code_code_chat::changes::past_turns;
use code_code_core::workspace::Content;

use super::*;

#[gpui_kit::test]
fn a_new_threads_worktree_shows_beside_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    let worktree = fixture.move_to_new_worktree(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    let kept = fixture.thread(&first);
    assert!(matches!(&kept.workspace, ThreadWorkspace::Worktree { path, .. } if canonical(Path::new(path)).unwrap() == worktree), "the host keeps {:?}", kept.workspace);
    fixture.send(&first, cx);
    let cwds = fixture.cwds.lock().unwrap().clone();
    assert_eq!(cwds.iter().map(|cwd| canonical(cwd).unwrap()).collect::<Vec<_>>(), vec![worktree], "the agent worked elsewhere");
}

#[gpui_kit::test]
fn what_a_threads_chat_asks_is_done_in_its_workspace(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |_, cx| cx.emit(StoreEvent::OpenFile { thread_id: first.clone(), rel_path: "lib.rs".into() })));
    let file = worktree.join("lib.rs");
    fixture.until("the worktree's file opens", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.read().docs().active().is_some_and(|doc| doc.path == file))
    });
    cx.update(|cx| store.update(cx, |_, cx| cx.emit(StoreEvent::RunCommand { thread_id: first.clone(), title: "Here".into(), command: "echo ok > terminal-ran.txt".into() })));
    fixture.until("the command runs in the worktree", cx, |this, _| {
        worktree.join("terminal-ran.txt").exists()
            && this.ide.read().current().is_some_and(|current| current.read().terminal_tabs().iter().any(|tab| tab.title == "Here"))
    });
    assert!(!fixture.app.join("terminal-ran.txt").exists());
}

#[gpui_kit::test]
fn a_thread_whose_worktree_is_gone_says_why_until_the_original_is_asked_for(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    std::fs::write(fixture.app.join("local.rs"), "local").unwrap();
    fixture.until("the original has one change", cx, |this, cx| this.changed_files(cx) == Some(1));
    assert!(fixture.shows("toggle-editor-area", cx));
    fixture.remove_worktree(&worktree);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until("a notice says why", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(first.clone()));
    assert_ne!(fixture.shown_dir().as_deref(), Some(worktree.as_path()), "the gone worktree shows");
    assert!(!fixture.shows("toggle-editor-area", cx), "the status bar acts on the workspace behind the notice");
    assert!(cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().read(cx).git().is_none()), "the chat still reports the original's changes");
    fixture.click(("thread-notice-action", 1usize), cx);
    fixture.until("app shows its own files without starting a thread", cx, |this, cx| this.shows_files_only(&this.app, cx));
    fixture.until("the original's change returns", cx, |this, cx| this.changed_files(cx) == Some(1));
}

impl Fixture {
    /// How many files are changed in the workspace shown, as its Changes panel and the
    /// chat of `app` both count them; `None` until they agree.
    fn changed_files(&self, cx: &App) -> Option<usize> {
        let view = self.shell.read(cx).current_view()?;
        let shown = view.read(cx).git(cx)?.changed_files;
        let chat = self.store(&self.app, cx)?.read(cx).git()?.changed_files;
        (shown == chat).then_some(shown)
    }
}

#[gpui_kit::test]
fn the_changes_shown_are_those_of_where_the_thread_shown_works(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    std::fs::write(worktree.join("new.rs"), "fn new() {}\n").unwrap();
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.until("the worktree's change shows", cx, |this, cx| this.changed_files(cx) == Some(1));
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    fixture.until("the project's own changes show", cx, |this, cx| this.changed_files(cx) == Some(0));
}

#[gpui_kit::test]
fn another_project_picked_while_a_threads_workspace_opens_stays(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    let (row, notes) = (format!("active-{first}"), fixture.project_row(&fixture.notes));
    assert!(fixture.shows(row.clone(), cx) && fixture.shows(notes.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| {
        window.click(row, cx);
        window.click(notes, cx);
    })
    .unwrap();
    fixture.until("notes shows", cx, |this, cx| this.shown_dir().as_deref() == Some(this.notes.as_path()) && this.notice(cx).is_none());
    std::thread::sleep(Duration::from_millis(200));
    fixture.until("notes still shows", cx, |this, cx| this.shows_files_only(&this.notes, cx));
}

#[gpui_kit::test]
fn a_restart_with_the_chat_hidden_shows_the_thread_shown_last_where_it_works(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    let fixture = fixture.restart(cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.ide.read().chat_shown().is_none(), "the restart showed the chat");
}

#[gpui_kit::test]
fn first_visit_finds_closed_history_without_a_saved_selection(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
        let id = agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap();
        client.request(loft_protocol::Request::SetThreadActive {
            thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Close, stop: false
        }).await.unwrap();
        id
    });
    fixture.show_chat_of(&fixture.notes, cx);
    fixture.until("the existing thread reopens", cx, |this, cx| {
        this.chat_thread(&this.notes, cx).as_ref() == Some(&id)
            && this.thread(&id).active_at_ms.is_some_and(|at| at > 0)
    });
    assert_eq!(cx.update(|cx| fixture.store(&fixture.notes, cx).unwrap().read(cx).listed_threads().count()), 1);
}

/// The same ID and revision can outlive a checkout removed outside the IDE.
#[gpui_kit::test]
fn picking_the_current_thread_again_checks_its_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    let worktree = fixture.move_to_new_worktree(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.send(&first, cx);
    fixture.show_active_threads(cx);
    fixture.remove_worktree(&worktree);
    fixture.click(format!("active-{first}"), cx);
    fixture.until("the deleted worktree is unavailable", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    assert!(!worktree.join(".git").exists());
}

/// The branch picker uses the same machine and chat host as the thread it shows.
#[gpui_kit::test]
fn a_branch_change_reaches_the_selected_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    git(&fixture.app, &["branch", "feature"]);
    let id = fixture.new_thread(cx);
    let worktree = fixture.move_to_new_worktree(&id, cx);
    fixture.until_both_show(&id, &worktree, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.set_thread_branch(id.clone(), Some("feature".into()), cx)));
    fixture.until("the chat sees the new branch", cx, |_, cx| store.read(cx).git().and_then(|git| git.branch.as_deref()) == Some("feature"));
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "feature");
    assert_eq!(git(&fixture.app, &["branch", "--show-current"]), "main");
}

#[gpui_kit::test]
fn changes_offers_thread_changes_separately_from_thread_start(cx: &mut TestAppContext) {
    use gpui_kit::test::TestQueryExt as _;

    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.send(&id, cx);
    cx.update(|cx| {
        let view = fixture.shell.read(cx).current_view().unwrap();
        view.update(cx, |view, cx| view.show_changes(Since::Commit, None, cx));
    });
    fixture.click("changes-since", cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label("Thread Start");
        window.find_by_label("Thread Changes");
    }).unwrap();
}

#[gpui_kit::test]
fn a_turn_s_open_diff_shows_what_that_turn_edited(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.say(&id, "Write turn.rs", cx);
    let edited = |this: &Fixture, cx: &App| {
        let thread = this.store(&this.app, cx)?.read(cx).threads.get(&id)?.read(cx);
        past_turns(thread.model.as_ref()?).first().map(|turn| turn.id.clone())
    };
    fixture.until("the turn lists the file it wrote", cx, |this, cx| edited(this, cx).is_some());
    let turn = cx.update(|cx| edited(&fixture, cx)).unwrap();
    std::fs::write(fixture.app.join("turn.rs"), "edited later\n").unwrap();
    std::fs::write(fixture.app.join("another.rs"), "").unwrap();

    fixture.click(format!("turn-diff-{turn}"), cx);
    let current = fixture.ide.read().current().unwrap();
    fixture.until("the diff of the file in that turn is open", cx, |_, _| {
        let workspace = current.read();
        let shown = workspace.docs().active().filter(|doc| doc.path == fixture.app.join("turn.rs")).map(|doc| doc.content());
        matches!(shown, Some(Content::Diff { patch: Some(patch), .. }) if patch.contains("+written by the agent") && !patch.contains("edited later"))
    });
}
