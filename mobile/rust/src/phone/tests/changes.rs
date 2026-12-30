//! A project's changed files: listed, counted, shown and reverted.

use super::*;

#[gpui_kit::test]
fn a_change_opens_its_diff_and_run_starts_the_project(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.tap("change-0", cx);
    fixture.wait("diff-lines", false, cx);
    fixture.wait("diff-context-3", false, cx);
    fixture.tap("context-more", cx);
    fixture.wait("diff-context-4", false, cx);
    fixture.tap("context-less", cx);
    fixture.wait("diff-context-3", false, cx);
    for _ in 0..4 {
        fixture.tap("context-less", cx);
    }
    fixture.wait("diff-context-0", false, cx);
    fixture.tap("back", cx);
    fixture.tap("change-0", cx);
    fixture.wait("diff-context-0", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 0);
    fixture.tap_label("View file", cx);
    fixture.wait("file-lines", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 1);
    fixture.tap("back", cx);
    fixture.wait("diff-context-0", false, cx);
    fixture.tap("back", cx);
    fixture.tap(destination("run"), cx);
    fixture.tap("start", cx);
    fixture.wait("stop", false, cx);
    assert!(!fixture.machine.debugging());
    fixture.tap("stop", cx);
    fixture.wait("start", false, cx);
}

#[gpui_kit::test]
fn the_changes_show_as_a_tree_or_a_list_filter_and_revert(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait_for_badge(cx);
    fixture.wait("changes-count", false, cx);
    fixture.finish_page_entrance(cx);
    for width in [gpui_kit::px(320.), gpui_kit::px(360.)] {
        cx.simulate_window_resize(fixture.window, gpui_kit::size(width, gpui_kit::px(780.)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let mut edge = gpui_kit::px(0.);
            assert!(window.try_find(destination("search")).is_none());
            assert!(window.try_find(destination("home")).is_none());
            for id in [destination("explorer"), destination("changes"), destination("run"), destination("chat")] {
                let bounds = window.find(id.clone()).bounds();
                assert!(bounds.left() >= edge && bounds.right() <= width, "{id:?} overlaps or leaves the screen at {bounds:?}");
                assert!(bounds.size.width >= gpui_kit::px(44.) && bounds.size.height >= gpui_kit::px(44.), "{id:?} too small at {bounds:?}");
                edge = bounds.right();
            }
            let first = window.find(destination("explorer")).bounds();
            let last = window.find(destination("run")).bounds();
            let chat = window.find(destination("chat")).bounds();
            assert!(first.left() >= gpui_kit::px(22.), "the toolbar needs its outer margin and inner padding");
            assert_eq!(last.size.height, code_code_touch_kit::TOUCH_TARGET);
            assert_eq!(width - chat.right(), first.left());
            assert_eq!(chat.size.height, last.size.height);
            assert!((chat.size.width - last.size.width).abs() <= gpui_kit::px(1.));
            let since = window.find("changes-since").bounds();
            assert_eq!(since.size.height, code_code_touch_kit::TOUCH_TARGET);
            assert!(since.right() <= window.find("changes-as-list").bounds().left());
            for id in ["changes-as-list", "changes-as-tree"] {
                let bounds = window.find(id).bounds();
                assert_eq!(bounds.size, gpui_kit::size(gpui_kit::px(44.), gpui_kit::px(44.)), "{id}");
            }
        }).unwrap();
    }
    const LAYOUTS: [(&str, &str); 2] = [("changes-as-list", "List"), ("changes-as-tree", "Tree")];
    let initial = cx.update_window(fixture.window, |_, window, _| segment_shapes(window, LAYOUTS)).unwrap();
    fixture.tap("change-folder-src/", cx);
    fixture.wait("change-0", true, cx);
    fixture.tap("changes-as-list", cx);
    fixture.wait("change-0", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(segment_shapes(window, LAYOUTS), initial);
    }).unwrap();
    assert!(!fixture.shows(&"change-folder-src/".into(), cx), "the list shows folders");

    fixture.tap_label("Filter changes", cx);
    fixture.type_text("readme", cx);
    fixture.wait("change-0", true, cx);
    for _ in "readme".chars() {
        cx.update_window(fixture.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("backspace").unwrap(), cx)).unwrap();
    }
    fixture.type_text("SESSION", cx);
    fixture.wait("change-0", false, cx);

    fixture.long_press("change-0", cx);
    fixture.check_sheet_header("File changes", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("change-0", true, cx);
}

/// Of thousands of changes only the rows on the screen are drawn, the last
/// ones once scrolled to; a file's whole width comes in sideways.
#[gpui_kit::test]
fn thousands_of_changes_draw_only_the_rows_on_the_screen(cx: &mut TestAppContext) {
    use gpui_kit::px;
    const ADDED: usize = 2000;
    let fixture = Fixture::for_navigation(cx);
    cx.simulate_window_resize(fixture.window, gpui_kit::size(px(360.), px(780.)));
    let api = fixture.the_project_named(PROJECT);
    for ix in 0..ADDED {
        std::fs::write(api.dir.join(format!("src/z{ix:04}.txt")), "").unwrap();
    }
    std::fs::write(api.dir.join(format!("src/y{}.txt", "-wide".repeat(20))), "").unwrap();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.finish_page_entrance(cx);
    let drawn = |fixture: &Fixture, cx: &mut TestAppContext| -> Vec<usize> {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            (0..ADDED + 2).filter(|ix| window.try_find(SharedString::from(format!("change-{ix}"))).is_some()).collect()
        }).unwrap()
    };
    let first = drawn(&fixture, cx);
    assert!(!first.is_empty() && first.len() < 40, "{} rows drawn", first.len());

    let left = |fixture: &Fixture, cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("change-0").bounds().left()
    }).unwrap();
    let start = left(&fixture, cx);
    let width = cx.update_window(fixture.window, |_, window, _| window.find("change-0").bounds().size.width).unwrap();
    assert!(width > px(300.), "a row can be tapped only on its name: {width:?}");
    fixture.pan(300., -200., 0., TouchPhase::Ended, cx);
    assert!(left(&fixture, cx) <= start - px(150.), "the widest row, off the screen, doesn't let the rows scroll sideways");

    fixture.pan(180., 0., -200_000., TouchPhase::Ended, cx);
    let last = drawn(&fixture, cx);
    assert!(last.len() < 40 && last.iter().all(|ix| !first.contains(ix)), "{last:?}");

    fixture.tap_label("Filter changes", cx);
    fixture.type_text("session", cx);
    fixture.wait("change-0", false, cx);
    assert_eq!(drawn(&fixture, cx), [0]);
}

/// Reverting a folder while the filter hides some of its files reverts only
/// those shown, and the confirmation says which.
#[gpui_kit::test]
fn reverting_a_filtered_folder_leaves_its_hidden_files(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let hidden = api.dir.join("src/notes.txt");
    std::fs::write(&hidden, "mine").unwrap();
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-1", false, cx);
    fixture.tap_label("Filter changes", cx);
    fixture.type_text("session", cx);
    fixture.wait("change-1", true, cx);

    fixture.long_press("change-folder-src/", cx);
    fixture.check_sheet_header("Folder changes", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("change-0", true, cx);
    assert_eq!(std::fs::read_to_string(&hidden).unwrap(), "mine");
}

/// A revert confirmed while the machine is away is refused, rather than
/// waiting for the next connection to undo what was written since.
#[gpui_kit::test]
fn a_revert_goes_only_through_the_connection_it_was_seen_through(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let file = api.dir.join("src/session.rs");
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap("back", cx);
    fixture.wait("chat-back", false, cx);
    std::fs::write(&file, "new work").unwrap();
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait_connection("connected", |connection| matches!(connection, Connection::Connected { .. }), cx);
    fixture.wait_until("the changes read again", || fixture.machine.calls("get_git_changes") >= 2, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new work");
}

/// A file edited on the computer while the question of its revert is open
/// keeps the edit: the machine refuses the revert, as the file isn't what the
/// phone showed any more, and the phone says so over the changes read again.
#[gpui_kit::test]
fn a_revert_of_a_file_edited_since_it_was_shown_is_refused(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let file = api.dir.join("src/session.rs");
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    std::fs::write(&file, "new work from the desktop").unwrap();
    fixture.tap_label("Revert", cx);
    fixture.wait("changes-error", false, cx);
    fixture.wait_until("the changes read again", || fixture.machine.calls("get_git_changes") >= 2, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new work from the desktop");
}

/// The changes shown again while a revert runs aren't read meanwhile: what
/// shows after it is what it answered with, never a read from before it.
#[gpui_kit::test]
fn changes_shown_again_while_a_revert_runs_are_what_it_left(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    let read = fixture.machine.calls("get_git_changes");
    let gate = fixture.machine.hold_next("revert_git_changes");
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("changes"), cx);
    gate.notify_one();
    fixture.wait_until("the revert", || fixture.machine.calls("revert_git_changes") == 1, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("get_git_changes"), read, "the changes were read while the revert ran");
    fixture.wait("change-0", true, cx);
}

/// A revert sent just before a draft moved must fail on the machine, even when
/// the phone has not received the new workspace yet.
#[gpui_kit::test]
fn a_revert_in_flight_cannot_follow_a_draft_to_another_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (dir, other) = new_git_draft(&fixture, cx);
    let draft = fixture.threads_in(&dir).into_iter().find(|thread| thread.checkout_origin.is_some()).unwrap();
    let file = std::path::Path::new(&dir).join("src/session.rs");
    let before = std::fs::read(&file).unwrap();
    fixture.tap(destination("changes"), cx);
    fixture.wait("change-0", false, cx);
    let gate = fixture.machine.hold_next("revert_git_changes");
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait_until("the pending revert", || fixture.machine.received_held("revert_git_changes"), cx);
    let reads = fixture.machine.calls("get_git_changes in a thread");
    let destination = WorkIn::Existing { path: other.to_string_lossy().into_owned() };
    fixture.runtime.block_on(fixture.machine.host().move_thread(draft.id, draft.workspace_revision, destination)).unwrap();
    gate.notify_one();
    fixture.wait_until("the new workspace read", || fixture.machine.calls("get_git_changes in a thread") > reads, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert_eq!(std::fs::read(file).unwrap(), before);
}

/// The badge of the changes is of the workspace the pages show: shown another
/// thread's, the badge of the one before goes until the new one's count is in.
#[gpui_kit::test]
fn the_changes_badge_waits_for_the_count_of_the_thread_shown(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let conversation = fixture.conversation();
    let api = fixture.the_project_named(PROJECT);
    let binding = IdeBinding {
        project_path: api.path.to_string_lossy().into_owned(),
        project_kind: api.kind.clone(),
        choice: LOCAL_CHOICE.to_owned(),
        provisioning: REUSE_ORIGINAL.to_owned(),
        settings: None,
        label: None,
        files: true,
        request_id: "bound".to_owned(),
        made_as: None,
    };
    let dir = api.dir.to_string_lossy().into_owned();
    let bound = fixture.runtime.block_on(fixture.machine.host().draft_thread(dir, Some(binding), "Look around")).unwrap();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.tap(conversation.clone(), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait_for_badge(cx);

    let held = fixture.machine.hold_next("get_git_changes");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(SharedString::from(format!("thread-{bound}")), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait(destination("explorer"), false, cx);
    assert!(!fixture.has_badge(cx), "the badge of the thread shown before stayed");
    fixture.wait_until("the second thread's request", || fixture.machine.received_held("get_git_changes"), cx);

    // Return to the first thread before the other count arrives.
    let returning = fixture.machine.hold_next("get_git_changes");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(conversation, cx);
    fixture.tap(destination("explorer"), cx);
    held.notify_one();
    fixture.wait_until("the first thread's new request", || fixture.machine.received_held("get_git_changes"), cx);
    assert!(!fixture.has_badge(cx), "the late count of the second thread appeared");
    returning.notify_one();
    fixture.wait_for_badge(cx);
}

/// A thread's row in the list says how many files it changed where it works.
#[gpui_kit::test]
fn a_thread_s_row_counts_the_files_it_changed(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let thread = fixture.runtime.block_on(Watcher::of(fixture.machine.host())).thread_id().clone();
    let api = fixture.the_project_named(PROJECT);
    let init = std::process::Command::new("git").arg("-C").arg(&api.dir).args(["init", "-q"]).status().unwrap();
    assert!(init.success());
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.wait(SharedString::from(format!("thread-changes-{thread}")), false, cx);
}

/// A machine whose code-code gives no versions to revert by gets no revert
/// from the phone, which says why and keeps showing the change.
#[gpui_kit::test]
fn a_machine_without_revert_versions_gets_no_revert(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.omit_versions();
    let api = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    fixture.wait("changes-error", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
    assert!(fixture.shows(&"change-0".into(), cx));
}

#[gpui_kit::test]
fn changes_switches_between_thread_and_working_tree(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.finish_page_entrance(cx);
    fixture.tap("changes-since", cx);
    fixture.wait(("sheet-check", 3usize), false, cx);
    fixture.tap_label("Thread Changes", cx);
    fixture.settle(cx);
    fixture.tap("changes-since", cx);
    fixture.wait(("sheet-check", 1usize), false, cx);
    fixture.tap_label("Last Commit", cx);
    fixture.wait("change-0", false, cx);
}

#[gpui_kit::test]
fn branch_picker_returns_to_changes_before_closing(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("changes", cx);
    fixture.wait("change-0", false, cx);
    fixture.finish_page_entrance(cx);
    fixture.tap("changes-since", cx);
    for system_back in [true, false] {
        fixture.tap_label("Branch Diff", cx);
        fixture.wait("changes-menu-back", false, cx);
        if system_back {
            assert!(fixture.back(cx));
        } else {
            fixture.tap("changes-menu-back", cx);
        }
        fixture.wait(("sheet-check", 3usize), false, cx);
    }
    assert!(fixture.back(cx));
    fixture.wait(("sheet-check", 3usize), true, cx);
    fixture.wait("changes-since", false, cx);
}

#[gpui_kit::test]
fn a_turn_s_open_diff_chooses_that_turn(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("composer-card", false, cx);
    let store = fixture.phone.read_with(cx, |phone, cx| {
        let (_, project) = phone.shown_project().unwrap();
        project.read(cx).chat_store().unwrap().clone()
    });
    let turn = store.update(cx, |store, cx| {
        let thread = store.selected_thread().unwrap();
        thread.update(cx, |thread, _| {
            let turn = &mut thread.model.as_mut().unwrap().turns[0];
            turn.checkpoint_before = Some("a".repeat(40));
            turn.checkpoint_after = Some("b".repeat(40));
            turn.changes = serde_json::from_value(serde_json::json!([{ "path": "only-here.rs", "added": 1, "removed": 0, "binary": false }])).unwrap();
            turn.clone()
        })
    });
    store.update(cx, |store, cx| store.open_turn_diff(turn.thread_id, turn.id, None, cx));
    fixture.wait("changes-since", false, cx);
    fixture.wait("change-0", false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        window.find_by_label(&format!("Turn {}", turn.ordinal));
        assert!(window.try_find("change-1").is_none(), "the working tree's changes show");
    })
    .unwrap();
}
