//! The threads under a project's row in the Projects panel.

use code_code_core::plugin::FOLDER_KIND;
use code_code_core::plugin::remote::{Caller, SentTests};
use code_code_core::runtime::block_on;
use code_code_core::sent_files::FileList;

use super::*;
use gpui_kit::test::TestEventExt as _;

#[gpui_kit::test]
fn a_projects_chat_shown_again_resumes_the_last_thread_and_its_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.show_chat_of(&fixture.notes, cx);
    fixture.until("first visit starts a notes thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{first}"), cx);
    fixture.until("the background worktree thread closed", cx, |this, cx| this.chat_thread(&this.app, cx).is_none() && this.thread(&first).active_at_ms == Some(0));
    fixture.show_chat_of(&fixture.app, cx);
    fixture.reopen_shown(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    let ix = fixture.ide.read().projects().iter().position(|project| project.path() == fixture.app).unwrap();
    fixture.click(format!("thread-row-{ix}-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn a_click_on_a_project_shows_its_files_in_place_of_the_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    for (editor, right) in [(false, true), (true, true), (true, false), (false, false)] {
        fixture.click(format!("thread-row-{ix}-{first}"), cx);
        fixture.until_both_show(&first, &worktree, cx);
        fixture.ide.update(|ide| {
            ide.change_window(|window| window.set_editor_area_visible(editor));
            ide.change_window(|window| window.set_right_panel_visible(right));
        });
        let width = |cx: &mut TestAppContext| {
            assert!(fixture.shows("projects-panel", cx));
            cx.update_window(fixture.window, |_, window, _| window.find("projects-panel").bounds().size.width).unwrap()
        };
        let before = width(cx);
        fixture.click(fixture.project_row(&fixture.app), cx);
        fixture.until("the project's own files show without a chat", cx, |this, _| {
            this.shown_dir().as_ref() == Some(&this.app) && this.ide.read().chat_shown().is_none() && this.ide_thread().is_none()
        });
        assert!(!fixture.shows("chat-panel", cx));
        let shown = {
            let ide = fixture.ide.read();
            (ide.window().editor_area_visible(), ide.window().right_panel_visible())
        };
        assert_eq!(shown, (editor, right), "the click changed the other panels");
        if editor || right {
            assert_eq!(width(cx), before, "the Projects panel took the chat's room: editor={editor}, right={right}");
        }
        assert!(fixture.thread(&first).active_at_ms.is_some_and(|at| at > 0), "the click closed the thread");
        fixture.click("toggle-chat", cx);
        fixture.until_both_show(&first, &worktree, cx);
    }
}

/// A copy another machine sent to run its tests on is listed as a project, which no agent
/// works in.
#[gpui_kit::test]
fn a_copy_tests_run_on_has_a_row_and_no_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let copies = tempfile::tempdir().unwrap();
    fixture.ide.update(|ide| {
        ide.keep_test_copies_in(copies.path().to_path_buf());
        drop(ide.set_test_machine(None, true));
    });
    let tests = SentTests { root: "/src/shop".into(), project: String::new(), kind: FOLDER_KIND.into(), branch: "fix-login".into(), command: "echo ok".into() };
    let _heard = block_on(async {
        let (offer, _) = Ide::take_test_files(&fixture.ide, FileList::default()).await?;
        Ide::run_sent_tests(&fixture.ide, Arc::new(offer), &Caller::named("me@laptop"), tests).await
    })
    .unwrap();
    let ix = fixture.ide.read().projects().len() - 1;
    let says = |id: (&'static str, usize), cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).label().map(str::to_owned)
        })
        .unwrap()
    };
    assert_eq!(says(("project-branch", ix), cx).as_deref(), Some("fix-login · me@laptop"));
    assert!(!fixture.shows(("project-new-thread", ix), cx), "the copy starts a thread");
    assert!(fixture.shows(("project-new-thread", 0usize), cx));

    assert!(fixture.shows("chat-panel", cx));
    fixture.ide.update(|ide| ide.activate(ix)).unwrap();
    fixture.until("the copy shows without a chat", cx, |this, _| this.ide.read().active() == Some(ix) && this.ide.read().chat_shown().is_none());
    assert!(!fixture.shows("chat-panel", cx));
    assert!(fixture.ide.update(|ide| ide.show_chat(Some(ix), None)).is_err());
    fixture.ide.update(|ide| ide.activate(0)).unwrap();
    assert!(fixture.shows("chat-panel", cx), "the other projects lost their chat");
}

#[gpui_kit::test]
fn closing_the_selected_project_row_switches_threads_then_hides_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    let close = |id: &ThreadId, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.hover(format!("thread-row-{ix}-{id}"), cx)).unwrap();
        fixture.click(format!("thread-close-{ix}-{id}"), cx);
    };
    close(&second, cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(cx.update(|cx| fixture.shell.read(cx).chat.read(cx).is_visible()));
    close(&first, cx);
    fixture.until("the last thread closes with its worktree's workspace", cx, |this, cx| {
        this.ide.read().chat_shown().is_none() && this.chat_thread(&this.app, cx).is_none() && this.shown_dir().as_ref() == Some(&this.app)
    });
}

#[gpui_kit::test]
fn only_the_row_of_the_thread_shown_is_selected(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    let selected = |id: &ThreadId, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(format!("thread-row-{ix}-{id}")).selected()
        }).unwrap()
    };
    assert_eq!((selected(&first, cx), selected(&second, cx)), (Some(false), Some(true)));
    fixture.click(format!("thread-row-{ix}-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert_eq!((selected(&first, cx), selected(&second, cx)), (Some(true), Some(false)));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let row = |id: &ThreadId| window.find(format!("thread-row-{ix}-{id}")).bounds();
        let panel = window.find("projects-panel").bounds();
        assert!(row(&first).right() < panel.right(), "the row of the thread shown stays off the panel's edge");
        assert_eq!((row(&first).left(), row(&first).right()), (row(&second).left(), row(&second).right()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn only_the_hovered_project_thread_shows_a_close_button(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    let ix = fixture.ide.read().active().unwrap();
    let row = |id: &ThreadId| format!("thread-row-{ix}-{id}");
    let close = |id: &ThreadId| format!("thread-close-{ix}-{id}");
    for (hovered, other) in [(&second, &first), (&first, &second)] {
        cx.update_window(fixture.window, |_, window, cx| window.hover(row(hovered), cx)).unwrap();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find(close(hovered)).visible());
            assert!(!window.find(close(other)).visible());
            let bounds = window.find(row(hovered)).bounds();
            let button = window.find(close(hovered)).bounds();
            assert!(button.left() > bounds.center().x && button.right() <= bounds.right());
            assert!(button.top() >= bounds.top() && button.bottom() <= bounds.bottom());
        }).unwrap();
    }
    fixture.click(close(&first), cx);
    fixture.until("the other thread closed", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| window.try_find(row(&first)).is_none()).unwrap()
    });
    fixture.until_both_show(&second, &fixture.app, cx);
    fixture.until("the host closed it", cx, |this, _| this.thread(&first).active_at_ms == Some(0));
}

#[gpui_kit::test]
fn hovering_a_thread_shows_its_own_branch_and_changes(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    git(&worktree, &["switch", "-c", "hover-test"]);
    std::fs::write(worktree.join("sample.txt"), "changed").unwrap();
    let ix = fixture.ide.read().active().unwrap();
    let row = format!("thread-row-{ix}-{first}");
    assert!(fixture.shows(row.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| window.hover(row, cx)).unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.until("the background thread's checkout in the tooltip", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| {
            window.try_find("thread-tooltip-git").is_some_and(|git| git.label() == Some("hover-test · 1 file changed"))
        }).unwrap()
    });
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn a_project_row_follows_its_branch(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    fixture.click(fixture.project_row(&fixture.app), cx);
    let ix = fixture.ide.read().projects().iter().position(|project| project.path() == fixture.app).unwrap();
    let shows = |this: &Fixture, branch: &str, cx: &mut App| {
        cx.update_window(this.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(("project-branch", ix)).is_some_and(|label| label.label() == Some(branch))
        }).unwrap()
    };
    fixture.until("the row names the branch", cx, |this, cx| shows(this, "main", cx));
    git(&fixture.app, &["switch", "-c", "row-test"]);
    fixture.until("the row names the new branch", cx, |this, cx| shows(this, "row-test", cx));
}

#[gpui_kit::test]
fn a_thread_an_agent_started_is_on_a_branch_under_the_one_that_did(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let parent = fixture.new_thread(cx);
    fixture.send(&parent, cx);
    let child = fixture.new_thread(cx);
    fixture.put_under(&child, &parent);
    fixture.send(&child, cx);
    let grandchild = fixture.new_thread(cx);
    fixture.put_under(&grandchild, &child);
    let ix = fixture.ide.read().active().unwrap();
    let row = |id: &ThreadId| format!("thread-row-{ix}-{id}");
    fixture.until_on_branch(&row(&parent), &row(&child), cx);
    fixture.until_on_branch(&row(&child), &row(&grandchild), cx);
    fixture.click(row(&child), cx);
    fixture.until_both_show(&child, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_thread_list_goes_through_a_tree_of_threads_from_the_top_down(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let parent = fixture.new_thread(cx);
    fixture.send(&parent, cx);
    let other = fixture.new_thread(cx);
    fixture.send(&other, cx);
    let child = fixture.new_thread(cx);
    fixture.put_under(&child, &parent);
    fixture.show_active_threads(cx);
    let row = |id: &ThreadId| format!("active-{id}");
    fixture.until_on_branch(&row(&parent), &row(&child), cx);
    // The thread used before the child comes after its whole family.
    for key in ["down", "down", "enter"] {
        cx.update_window(fixture.window, |_, window, cx| window.key_down(key, false, cx)).unwrap();
        cx.run_until_parked();
    }
    fixture.until_both_show(&other, &fixture.app, cx);
}
