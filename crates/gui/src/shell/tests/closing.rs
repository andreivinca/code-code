//! Closing a thread ends everything it started, once the user agreed to stop what runs.

use agent_chat_ui::closing::ThreadCloser;
use code_code_core::runtime::block_on;
use code_code_core::workspace::WorkspaceState as _;
use gpui_kit::Task;
use loft_protocol::ThreadStatus;
use smol::channel::{Receiver, Sender, unbounded};

use super::*;

/// A message the agent works on until it is interrupted.
const LONG_WORK: &str = "Wait for interrupt";

/// What a machine far away answers a close with: that the thread closed with everything,
/// what still runs, or why it could not.
type Answer = anyhow::Result<Vec<String>>;

/// Closes the threads of `app` as a machine far away does: each once the test answers. An
/// answer that the thread closed closes it.
struct FarCloser {
    ide: Model<Ide>,
    app: PathBuf,
    answers: Receiver<Answer>,
}

impl ThreadCloser for FarCloser {
    fn close(&self, thread: ThreadId, stop: bool, cx: &mut App) -> Task<Answer> {
        let (ide, app, answers) = (self.ide.clone(), self.app.clone(), self.answers.clone());
        cx.foreground_executor().spawn(async move {
            let running = answers.recv().await??;
            match running.is_empty() {
                true => code_code_chat::closing::close(ide, None, Some(app), thread, stop).await,
                false => Ok(running),
            }
        })
    }
}

impl Fixture {
    /// Have the closes of the threads of `app` wait for the answers sent.
    fn close_far_away(&self, cx: &mut TestAppContext) -> Sender<Answer> {
        let (answer, answers) = unbounded();
        let closer = Rc::new(FarCloser { ide: self.ide.clone(), app: self.app.clone(), answers });
        cx.update(|cx| self.store(&self.app, cx).unwrap().update(cx, |store, _| store.set_thread_closer(closer)));
        answer
    }

    /// Whether the title bar's menu, open, lists `id` among the active threads.
    fn lists_active(&self, id: &ThreadId, cx: &mut TestAppContext) -> bool {
        self.shows(format!("active-{id}"), cx)
    }

    /// Have the agent of the thread `id` of `app` work until it is interrupted.
    fn keep_working(&self, id: &ThreadId, cx: &mut TestAppContext) {
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), LONG_WORK.into(), Vec::new(), cx)));
        self.until("the agent works", cx, |this, _| this.thread(id).status == ThreadStatus::Running);
    }

    /// A new thread of `app` and the one its side questions are asked in, which shows; both
    /// were answered.
    fn thread_with_aside(&self, cx: &mut TestAppContext) -> (ThreadId, ThreadId) {
        let about = self.new_thread(cx);
        self.until_both_show(&about, &self.app, cx);
        self.send(&about, cx);
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |store, cx| store.ask_aside(about.clone(), agent_chat_ui::store::Outgoing::new(String::new(), Vec::new()), cx)));
        self.until("the side thread shows", cx, |this, cx| {
            this.chat_thread(&this.app, cx).is_some_and(|shown| this.thread(&shown).aside_of() == Some(&about))
        });
        let aside = cx.update(|cx| self.chat_thread(&self.app, cx)).unwrap();
        self.send(&aside, cx);
        (about, aside)
    }

    /// Press the × of the thread `id` among the active ones.
    pub(super) fn press_close(&self, id: &ThreadId, cx: &mut TestAppContext) {
        if !self.shows(format!("active-{id}"), cx) {
            self.show_active_threads(cx);
        }
        cx.update_window(self.window, |_, window, cx| window.hover(format!("active-{id}"), cx)).unwrap();
        self.click(format!("close-active-{id}"), cx);
    }

    /// The folders of the workspaces loaded here.
    fn loaded(&self) -> Vec<PathBuf> {
        let loaded = self.ide.read().loaded_here();
        loaded.iter().filter_map(|workspace| workspace.read().project_info().map(|info| info.dir.clone())).collect()
    }

    /// Have a terminal of the workspace shown run `sleep` until it is closed.
    fn run_in_terminal(&self, id: &ThreadId, cx: &mut TestAppContext) {
        let command = match cfg!(windows) {
            true => "ping -n 120 127.0.0.1",
            false => "sleep 120",
        };
        let store = cx.update(|cx| self.store(&self.app, cx).unwrap());
        cx.update(|cx| store.update(cx, |_, cx| cx.emit(StoreEvent::RunCommand { thread_id: id.clone(), title: "Long".into(), command: command.into() })));
        self.until("the command's terminal opens", cx, |this, _| {
            this.ide.read().current().is_some_and(|current| current.read().terminal_tabs().iter().any(|tab| tab.title == "Long"))
        });
        let owner = Self::owner(&self.app);
        let deadline = Instant::now() + PATIENCE;
        while block_on(Ide::work_of_thread(&self.ide, &owner, &id.0)).is_empty() {
            assert!(Instant::now() < deadline, "the terminal never ran the command");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[gpui_kit::test]
fn a_working_thread_closes_only_once_the_user_agrees(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.keep_working(&id, cx);
    fixture.press_close(&id, cx);
    fixture.wait("still-running", false, cx);
    fixture.click("cancel", cx);
    fixture.wait("still-running", true, cx);
    let kept = fixture.thread(&id);
    assert!(kept.status == ThreadStatus::Running && kept.active_at_ms != Some(0));

    fixture.press_close(&id, cx);
    fixture.wait("still-running", false, cx);
    fixture.click("ok", cx);
    fixture.until("the thread closes and its agent stops", cx, |this, _| {
        let closed = this.thread(&id);
        closed.active_at_ms == Some(0) && closed.status == ThreadStatus::Idle
    });
    fixture.until("closing the last thread hides Chat", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn a_thread_closes_with_the_workspace_of_its_own(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.loaded().contains(&worktree));
    fixture.run_in_terminal(&first, cx);

    fixture.press_close(&first, cx);
    fixture.wait("still-running", false, cx);
    assert!(fixture.loaded().contains(&worktree), "what runs ended before the user agreed");
    fixture.click("ok", cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    fixture.until("the worktree's workspace ends", cx, |this, _| !this.loaded().contains(&worktree));
    assert_eq!(fixture.thread(&first).active_at_ms, Some(0));
    assert!(worktree.join("lib.rs").exists(), "closing a thread deleted its files");

    cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().update(cx, |store, cx| store.select_thread(first.clone(), cx)));
    fixture.reopen_shown(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.loaded().contains(&worktree));
}

#[gpui_kit::test]
fn a_thread_closes_over_one_at_work_under_it_only_once_the_user_agrees(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let parent = fixture.new_thread(cx);
    fixture.until_both_show(&parent, &fixture.app, cx);
    fixture.send(&parent, cx);
    let child = fixture.new_thread(cx);
    fixture.put_under(&child, &parent);
    let worktree = fixture.move_to_new_worktree(&child, cx);
    fixture.until_both_show(&child, &worktree, cx);
    fixture.send(&child, cx);
    let grandchild = fixture.new_thread(cx);
    fixture.put_under(&grandchild, &child);
    fixture.until_both_show(&grandchild, &fixture.app, cx);
    fixture.keep_working(&grandchild, cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{parent}"), cx);
    fixture.until_both_show(&parent, &fixture.app, cx);
    let family = [&parent, &child, &grandchild];

    fixture.press_close(&parent, cx);
    fixture.wait("still-running", false, cx);
    fixture.click("cancel", cx);
    fixture.wait("still-running", true, cx);
    assert!(family.iter().all(|id| fixture.thread(id).active_at_ms != Some(0)), "a thread closed before the user agreed");
    assert!(fixture.loaded().contains(&worktree));

    fixture.press_close(&parent, cx);
    fixture.wait("still-running", false, cx);
    fixture.click("ok", cx);
    fixture.until("the threads close", cx, |this, _| family.iter().all(|id| this.thread(id).active_at_ms == Some(0)));
    fixture.until("the worktree's workspace ends", cx, |this, _| !this.loaded().contains(&worktree));
    fixture.until("closing the last thread hides Chat", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn a_thread_closes_with_its_side_thread_without_asking_when_nothing_runs(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (about, aside) = fixture.thread_with_aside(cx);
    fixture.press_close(&about, cx);
    fixture.until("both close", cx, |this, _| [&about, &aside].iter().all(|id| this.thread(id).active_at_ms == Some(0)));
    assert!(!fixture.shows("still-running", cx), "closing idle threads asked something");
}

/// With another active thread, `is_aside_shown` or the thread it is about, closing the latter
/// shows the other one and opens neither again.
fn close_with_aside_beside_another(is_aside_shown: bool, cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let other = fixture.new_thread(cx);
    fixture.until_both_show(&other, &fixture.app, cx);
    fixture.send(&other, cx);
    let (about, aside) = fixture.thread_with_aside(cx);
    if !is_aside_shown {
        fixture.show_active_threads(cx);
        fixture.click(format!("active-{about}"), cx);
        fixture.until_both_show(&about, &fixture.app, cx);
    }
    fixture.press_close(&about, cx);
    fixture.until_both_show(&other, &fixture.app, cx);
    fixture.until("both close", cx, |this, _| [&about, &aside].iter().all(|id| this.thread(id).active_at_ms == Some(0)));
    // An opening of either would reach the host by then.
    std::thread::sleep(Duration::from_millis(500));
    cx.run_until_parked();
    assert!([&about, &aside].iter().all(|id| fixture.thread(id).active_at_ms == Some(0)), "a closed thread opened again");
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(other));
}

#[gpui_kit::test]
fn closing_a_thread_whose_side_thread_shows_opens_neither_again(cx: &mut TestAppContext) {
    close_with_aside_beside_another(true, cx);
}

#[gpui_kit::test]
fn closing_a_thread_that_shows_does_not_open_its_side_thread(cx: &mut TestAppContext) {
    close_with_aside_beside_another(false, cx);
}

#[gpui_kit::test]
fn closing_the_idle_threads_leaves_open_the_one_the_shown_side_thread_is_under(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let idle = fixture.new_thread(cx);
    fixture.send(&idle, cx);
    let (about, aside) = fixture.thread_with_aside(cx);
    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    fixture.until("the idle thread closes", cx, |this, _| this.thread(&idle).active_at_ms == Some(0));
    assert!([&about, &aside].iter().all(|id| fixture.thread(id).active_at_ms != Some(0)));
}

#[gpui_kit::test]
fn closing_the_idle_threads_closes_a_thread_with_the_one_its_agent_started(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let parent = fixture.new_thread(cx);
    fixture.until_both_show(&parent, &fixture.app, cx);
    fixture.send(&parent, cx);
    let child = fixture.new_thread(cx);
    fixture.put_under(&child, &parent);
    fixture.until_both_show(&child, &fixture.app, cx);
    fixture.send(&child, cx);
    let shown = fixture.new_thread(cx);
    fixture.until_both_show(&shown, &fixture.app, cx);
    fixture.send(&shown, cx);

    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    fixture.until("both close", cx, |this, _| [&parent, &child].iter().all(|id| this.thread(id).active_at_ms == Some(0)));
    assert!(fixture.thread(&shown).active_at_ms != Some(0));
}

#[gpui_kit::test]
fn a_thread_opened_again_while_it_closes_stays_open_with_its_workspace(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    let ended = fixture.ide.read().current().unwrap().id();
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    let before = fixture.thread(&first).active_at_ms;

    fixture.press_close(&first, cx);
    cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().update(cx, |store, cx| store.select_thread(first.clone(), cx)));
    fixture.until("the workspace ends and loads again", cx, |this, _| {
        this.ide.read().current().is_some_and(|current| current.id() != ended) && this.loaded().contains(&worktree)
    });
    fixture.until("the host opens the thread after it closed", cx, |this, _| this.thread(&first).active_at_ms > before);
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn closing_the_idle_threads_leaves_open_what_still_runs(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    fixture.send(&third, cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    fixture.run_in_terminal(&first, cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{third}"), cx);
    fixture.until_both_show(&third, &fixture.app, cx);

    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    fixture.until("the thread nothing runs of closes", cx, |this, _| this.thread(&second).active_at_ms == Some(0));
    assert!(!fixture.shows("still-running", cx), "closing the idle threads asked something");
    assert!(fixture.thread(&first).active_at_ms != Some(0), "a thread closed over what runs in its workspace");
    assert!(fixture.loaded().contains(&worktree));
    assert!(fixture.thread(&third).active_at_ms != Some(0));
}

#[gpui_kit::test]
fn a_thread_closed_from_elsewhere_closes_in_the_window(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.until("the host heard the opening", cx, |this, _| this.thread(&id).active_at_ms.is_some_and(|at| at > 0));
    let ix = fixture.ide.read().active();
    let running = block_on(code_code_chat::closing::close_here(&fixture.ide, ix, id.clone(), false)).unwrap();
    assert!(running.is_empty());
    assert_eq!(fixture.thread(&id).active_at_ms, Some(0));
    fixture.until("closing the last thread hides Chat", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn a_thread_leaves_the_lists_and_the_chat_before_its_machine_answers(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let other = fixture.new_thread(cx);
    fixture.until_both_show(&other, &fixture.app, cx);
    fixture.send(&other, cx);
    let (about, aside) = fixture.thread_with_aside(cx);
    let answer = fixture.close_far_away(cx);
    fixture.press_close(&about, cx);
    fixture.until_both_show(&other, &fixture.app, cx);
    assert!(fixture.lists_active(&other, cx));
    assert!(!fixture.lists_active(&about, cx) && !fixture.lists_active(&aside, cx));
    assert!([&about, &aside].iter().all(|id| fixture.thread(id).active_at_ms != Some(0)), "the threads closed before the answer");

    answer.try_send(Ok(Vec::new())).unwrap();
    fixture.until("both close", cx, |this, _| [&about, &aside].iter().all(|id| this.thread(id).active_at_ms == Some(0)));
    assert!(!fixture.lists_active(&about, cx) && !fixture.lists_active(&aside, cx));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(other));
}

#[gpui_kit::test]
fn a_thread_something_runs_of_shows_again_with_the_question(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    let answer = fixture.close_far_away(cx);
    fixture.press_close(&second, cx);
    fixture.until("the other thread shows", cx, |this, cx| this.chat_thread(&this.app, cx).as_ref() == Some(&first));
    assert!(!fixture.lists_active(&second, cx));

    answer.try_send(Ok(vec!["The app web".to_owned()])).unwrap();
    fixture.wait("still-running", false, cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    fixture.click("cancel", cx);
    fixture.wait("still-running", true, cx);
    fixture.show_active_threads(cx);
    fixture.wait(format!("active-{second}"), false, cx);
    assert!(fixture.lists_active(&first, cx));

    fixture.press_close(&second, cx);
    answer.try_send(Ok(vec!["The app web".to_owned()])).unwrap();
    fixture.wait("still-running", false, cx);
    fixture.click("ok", cx);
    fixture.until("the thread leaves once the user agreed", cx, |this, cx| this.chat_thread(&this.app, cx).as_ref() == Some(&first));
    assert!(fixture.thread(&second).active_at_ms != Some(0));
    answer.try_send(Ok(Vec::new())).unwrap();
    fixture.until("the thread closes", cx, |this, _| this.thread(&second).active_at_ms == Some(0));
}

#[gpui_kit::test]
fn the_last_thread_shows_again_when_it_could_not_close(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.send(&id, cx);
    let answer = fixture.close_far_away(cx);
    fixture.press_close(&id, cx);
    fixture.until("closing the last thread hides Chat at once", cx, |this, cx| this.shows_files_only(&this.app, cx));
    assert!(fixture.thread(&id).active_at_ms != Some(0));

    answer.try_send(Err(anyhow::anyhow!("The connection was lost"))).unwrap();
    fixture.until_both_show(&id, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_some());
    fixture.until_composer_shows(cx);
}

#[gpui_kit::test]
fn a_thread_that_stays_open_does_not_take_the_user_from_the_one_they_chose(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    fixture.send(&third, cx);
    let answer = fixture.close_far_away(cx);
    fixture.press_close(&third, cx);
    fixture.until_both_show(&second, &fixture.app, cx);
    cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().update(cx, |store, cx| store.select_thread(first.clone(), cx)));
    fixture.until("the thread chosen shows", cx, |this, cx| this.chat_thread(&this.app, cx).as_ref() == Some(&first));

    answer.try_send(Err(anyhow::anyhow!("The connection was lost"))).unwrap();
    fixture.show_active_threads(cx);
    fixture.wait(format!("active-{third}"), false, cx);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(first));
}

#[gpui_kit::test]
fn a_thread_opened_before_its_machine_answers_is_open_after_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let before = fixture.thread(&first).active_at_ms;
    let answer = fixture.close_far_away(cx);
    fixture.press_close(&first, cx);
    fixture.until("the thread leaves the list", cx, |this, cx| {
        cx.update_window(this.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(format!("active-{first}")).is_none() && window.try_find(format!("active-{second}")).is_some()
        }).unwrap()
    });
    cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().update(cx, |store, cx| store.select_thread(first.clone(), cx)));
    fixture.until_both_show(&first, &worktree, cx);
    fixture.wait("composer-card", false, cx);

    answer.try_send(Ok(Vec::new())).unwrap();
    fixture.until("the host opens the thread after it closed", cx, |this, _| this.thread(&first).active_at_ms > before);
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn the_idle_threads_leave_the_list_together(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    fixture.send(&third, cx);
    let answer = fixture.close_far_away(cx);
    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    assert!(!fixture.lists_active(&first, cx) && !fixture.lists_active(&second, cx));
    assert!(fixture.lists_active(&third, cx));

    // What of the first of them still runs keeps that one alone.
    answer.try_send(Ok(vec!["The app web".to_owned()])).unwrap();
    answer.try_send(Ok(Vec::new())).unwrap();
    fixture.until("one closes", cx, |this, _| [&first, &second].iter().filter(|id| this.thread(id).active_at_ms == Some(0)).count() == 1);
    let kept = [&first, &second].into_iter().find(|id| fixture.thread(id).active_at_ms != Some(0)).unwrap();
    fixture.wait(format!("active-{kept}"), false, cx);
    assert!(!fixture.shows("still-running", cx), "closing the idle threads asked something");
}
