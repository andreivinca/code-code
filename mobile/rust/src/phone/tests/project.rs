//! The pages of a project: its bar, explorer, search, run and shells.

use super::*;

/// A project opens on its chat's list of threads, over the bar of its
/// other pages, and its pages and files open no chat of their own.
#[gpui_kit::test]
fn a_project_opens_on_its_chat_s_threads_over_the_bar(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.wait(fixture.of_machine("{id}-project-0"), false, cx);
    fixture.wait_until("the home agent watch", || fixture.machine.calls("OpenChat") > 0, cx);
    let at_home = fixture.machine.calls("OpenChat");
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.wait("chat-back", false, cx);
    assert!(fixture.shows(&destination("explorer"), cx), "the chat's list of threads has no bar");
    fixture.wait_until("the project chat", || fixture.machine.calls("OpenChat") > at_home, cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.tap("explorer-session.rs", cx);
    fixture.wait("file-lines", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenChat"), at_home + 1);
}

#[gpui_kit::test]
fn the_project_page_rises_without_moving_the_toolbar(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("back", false, cx);
    let positions = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, _| {
        (window.find("back").bounds().top(), window.find(destination("explorer")).bounds())
    }).unwrap();
    let (start, toolbar) = positions(cx);
    fixture.finish_page_entrance(cx);
    let (end, settled_toolbar) = positions(cx);
    assert!(end < start);
    assert_eq!(toolbar, settled_toolbar);
}

/// Back, the system's or the header's, goes up to the folder above in the Explorer.
#[gpui_kit::test]
fn the_system_s_back_goes_up_the_explorer_as_its_header_s_does(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("explorer-session.rs", true, cx);
    assert!(
        fixture.shows(&"explorer-src".into(), cx),
        "system Back skipped the parent folder, project chat visible = {}",
        fixture.shows(&"chat-back".into(), cx),
    );
}

/// A project's chat is made once, as the project's screen is: another page
/// and the chat's button show the same thread again, its draft kept; Back from
/// a thread shows the list of threads, and from there leaves the project,
/// which closes the chat there.
#[gpui_kit::test]
fn a_project_s_chat_lives_as_long_as_its_screen(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.wait_until("the home agent watch", || fixture.machine.calls("OpenChat") > 0, cx);
    let at_home = fixture.machine.calls("OpenChat");
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.wait_until("the project chat", || fixture.machine.calls("OpenChat") == at_home + 1, cx);
    let thread = SharedString::from(format!("thread-{}", watcher.thread_id()));
    fixture.tap(thread.clone(), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    fixture.wait("stop", true, cx);
    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("chat"), cx);
    fixture.wait("send", false, cx);
    assert!(!fixture.shows(&"stop".into(), cx), "the draft was lost");
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenChat"), at_home + 1, "the chat was opened again");
    let closed = fixture.machine.calls("CloseChat");
    fixture.tap("chat-back", cx);
    fixture.wait(thread, false, cx);
    // Leaving the thread reveals its pending approval over the app bar.
    fixture.tap("request-dismiss", cx);
    fixture.tap("chat-back", cx);
    fixture.wait("chat-back", true, cx);
    fixture.wait_until("the chat closed there", || fixture.machine.calls("CloseChat") > closed, cx);
}

#[gpui_kit::test]
fn selecting_a_make_task_does_not_start_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.offer_make_tasks();
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("run", cx);
    fixture.tap("run-target", cx);
    fixture.tap("run-Make task-test", cx);
    fixture.wait_until("selecting a Make task", || fixture.machine.calls("set_run_options") == 1, cx);
    fixture.wait("run-Make task-test", true, cx);
    assert_eq!(fixture.machine.calls("start"), 0);
}

/// The run menu has all the plugin's sections, and a search once one is long.
#[gpui_kit::test]
fn the_run_menu_finds_a_choice_in_any_section(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.machine.offer_make_tasks();
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("run", cx);
    fixture.tap("run-target", cx);
    fixture.wait("run-Configuration-c0", false, cx);
    fixture.tap("run-search", cx);
    fixture.type_text("profile 11", cx);
    fixture.wait("run-Make task-dev", true, cx);
    fixture.wait("run-Configuration-c0", true, cx);
    fixture.wait("run-Configuration-c11", false, cx);
}

/// Debug starts the project under the debugger, and Restart keeps it there.
#[gpui_kit::test]
fn debug_starts_under_the_debugger_and_restart_stays_in_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("run", cx);
    fixture.tap("debug", cx);
    fixture.wait("restart", false, cx);
    assert!(fixture.machine.debugging());
    assert!(!fixture.shows(&"start".into(), cx) && !fixture.shows(&"debug".into(), cx));
    let reads = fixture.machine.calls("get_status");
    fixture.tap("restart", cx);
    // The buttons take no tap until the answer is here, after which the page reads the run again.
    fixture.wait_until("the restart answered", || fixture.machine.calls("get_status") > reads, cx);
    assert_eq!(fixture.machine.calls("restart"), 1);
    assert!(fixture.machine.debugging(), "Restart left the debugger");
    fixture.tap("stop", cx);
    fixture.wait("debug", false, cx);
}

/// Run lists the project's shells: one opens on the whole screen, takes a
/// line typed in it, and is listed when back; one closed with its × or with
/// `exit` takes its screen back, gone from the list.
#[gpui_kit::test]
fn shells_open_on_their_own_screen_and_leave_the_list_once_closed(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("run", cx);
    fixture.tap("open-terminal", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("terminal-grid", cx);
    fixture.type_text("test", cx);
    fixture.wait_until("input before Enter", || fixture.machine.terminal_line("terminal-1").as_deref() == Some("test"), cx);
    fixture.tap("terminal-ctrl", cx);
    fixture.type_text("c", cx);
    fixture.tap("terminal-up", cx);
    fixture.wait_until("Ctrl+C then Up", || fixture.machine.terminal_line("terminal-1").as_deref() == Some("\x1b[A"), cx);
    fixture.tap("terminal-ctrl", cx);
    fixture.type_text("c", cx);
    fixture.type_text("ls -la", cx);
    fixture.tap("terminal-enter", cx);
    fixture.wait_until("the line in the shell", || fixture.machine.typed("terminal-1") == Some(vec!["ls -la".to_owned()]), cx);
    fixture.tap("back", cx);
    fixture.wait("terminal-terminal-1", false, cx);

    fixture.tap("open-terminal", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("close-terminal", cx);
    fixture.wait("open-terminal", false, cx);
    fixture.wait("terminal-terminal-2", true, cx);
    assert_eq!(fixture.machine.typed("terminal-2"), None);

    fixture.tap("terminal-terminal-1", cx);
    fixture.wait("terminal-grid", false, cx);
    fixture.tap("terminal-grid", cx);
    fixture.type_text("exit", cx);
    fixture.tap("terminal-enter", cx);
    fixture.wait("open-terminal", false, cx);
    fixture.wait("terminal-terminal-1", true, cx);
    assert!(fixture.shows(&"start".into(), cx), "Run doesn't offer to start the project");
    assert!(!fixture.shows(&"run-error".into(), cx), "Run says the closed shell is an error");
}

/// Check the button bounds, the selected pill and the badge anchored to the Changes icon.
#[gpui_kit::test]
fn project_icons_keep_their_shape_and_position_across_pages(cx: &mut TestAppContext) {
    const PAGES: [&str; 4] = ["explorer", "changes", "run", "chat"];
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("thread-work", false, cx);
    fixture.wait_for_badge(cx);
    let geometry = |selected: &'static str, cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let bounds = |page| window.find(destination(page)).bounds().scale(window.scale_factor());
        let changes = bounds("changes");
        let active = bounds(selected);
        let quads = window.painted_quads();
        let pill_height = gpui_kit::px(36.).scale(window.scale_factor());
        let pill = quads.iter().find(|q| {
            active.contains(&q.bounds.center()) && q.bounds.size.height == pill_height && q.corner_radii.top_left.0 > 0.
        }).expect("selected tab");
        let badge = quads.iter().find(|q| {
            changes.contains(&q.bounds.center()) && q.bounds.size.height < pill_height && q.corner_radii.top_left.0 > 0.
        }).expect("Changes badge");
        if let Some(bar) = window.try_find("project-toolbar") {
            let bar = bar.bounds().scale(window.scale_factor());
            let first = bounds(PAGES[0]);
            assert_eq!(first.left() - bar.left(), pill.bounds.top() - bar.top(), "the pill's margins differ");
        }
        (PAGES.map(bounds), pill.corner_radii, badge.bounds)
    }).unwrap();
    for width in [320., 360., 412.] {
        cx.simulate_window_resize(fixture.window, gpui_kit::size(gpui_kit::px(width), gpui_kit::px(780.)));
        let expected = geometry("chat", cx);
        for page in PAGES {
            fixture.tap(destination(page), cx);
            assert_eq!(geometry(page, cx), expected, "tab geometry changed on {page} at width {width}");
        }
    }
}

/// Navigate from a conversation to Explorer and back. The toolbar sits below the
/// composer of the open thread and floats when Back returns to the list.
#[gpui_kit::test]
fn the_project_toolbar_follows_the_open_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    let thread = fixture.conversation();
    fixture.open_page("explorer", cx);
    // The project's folder holds src, which holds session.rs.
    fixture.tap("explorer-src", cx);
    fixture.tap("explorer-session.rs", cx);
    fixture.wait("file-lines", false, cx);
    fixture.tap("back", cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-session.rs", true, cx);
    fixture.wait("explorer-src", false, cx);
    assert!(fixture.shows(&destination("run"), cx), "back from a folder left the explorer");

    fixture.tap(destination("chat"), cx);
    fixture.wait("thread-work", false, cx);
    assert!(!fixture.shows(&"project-toolbar".into(), cx));
    for name in ["explorer", "changes", "run", "chat"] {
        assert!(fixture.shows(&destination(name), cx), "missing chat icon for {name}");
    }
    assert!(!fixture.shows(&"show-threads".into(), cx), "a phone's thread shows a Threads button");
    assert!(fixture.back(cx));
    fixture.wait(thread.clone(), false, cx);
    assert!(fixture.shows(&"project-toolbar".into(), cx), "the chat's list of threads has no bar");
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-src", true, cx);
    fixture.wait("thread-work", false, cx);
}

/// A search in a project lists the lines that hold the text, and a line opens its file.
#[gpui_kit::test]
fn a_search_finds_the_lines_and_opens_their_file(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap("explorer-src", cx);
    fixture.wait("explorer-session.rs", false, cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST_USED", cx);
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx)).unwrap();
    fixture.tap("found-0-0", cx);
    fixture.wait("file-lines", false, cx);
    fixture.tap("back", cx);
    fixture.wait("found-0-0", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-session.rs", false, cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
}

#[gpui_kit::test]
fn explorer_waits_for_a_pause_and_cancels_pending_search_on_back(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST", cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.type_text("_USED", cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(fixture.machine.calls("search_files"), 0);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.wait("found-0-0", false, cx);
    fixture.type_text("X", cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
    assert!(fixture.back(cx));
    fixture.wait("explorer-src", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(fixture.machine.calls("search_files"), 1);
}

/// A double tap on a project file opens it once, as a double tap on a folder does.
#[gpui_kit::test]
fn a_double_tap_opens_a_project_file_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["entry-0", "entry-0"], cx);
    fixture.wait("opening", false, cx);
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 2, "the project showed more than once");
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert!(project.path.ends_with("web/Web.sln"), "{} opened instead", project.path.display());
}

/// Back from the Run page stops reading the run.
#[gpui_kit::test]
fn back_from_run_stops_reading_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("run", cx);
    fixture.wait("start", false, cx);
    fixture.tap("back", cx);
    fixture.wait("chat-back", false, cx);
    let read = fixture.machine.calls("get_status");
    for _ in 0..3 {
        cx.executor().advance_clock(POLL_WAIT);
        cx.run_until_parked();
    }
    assert_eq!(fixture.machine.calls("get_status"), read);
}

/// How long the Run page waits between its reads, and a little more.
const POLL_WAIT: Duration = Duration::from_millis(2100);

/// A plain folder has nothing to run: the Run page of a thread of it says so
/// and offers neither Start nor Stop.
#[gpui_kit::test]
fn a_folder_offers_nothing_to_run(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.home.path().join("machine/web").to_string_lossy().into_owned();
    let thread = fixture.runtime.block_on(fixture.machine.host().draft_thread(web, None, "Add a page")).unwrap();
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    fixture.tap("entry-2", cx);
    fixture.wait("entry-2", true, cx);
    fixture.tap("open-folder", cx);
    fixture.tap(SharedString::from(format!("thread-{thread}")), cx);
    fixture.tap(destination("run"), cx);
    fixture.wait("nothing-to-run", false, cx);
    assert!(!fixture.shows(&"start".into(), cx) && !fixture.shows(&"stop".into(), cx));
}

/// The pages of a thread made in a workspace of its project act on that
/// workspace, through the thread; those of one made before act on the project.
#[gpui_kit::test]
fn the_pages_of_a_thread_act_on_the_workspace_it_works_in(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let conversation = fixture.conversation();
    let api = fixture.the_project_named(PROJECT);
    let dir = api.dir.to_string_lossy().into_owned();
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
    let bound = fixture.runtime.block_on(fixture.machine.host().draft_thread(dir, Some(binding), "Look around")).unwrap();
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{bound}")), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    let in_thread = fixture.machine.calls("list_files in a thread");
    assert!(in_thread >= 1, "the Explorer didn't list the thread's workspace");

    let listed = fixture.machine.calls("list_files");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.tap(conversation, cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait_until("the project listed", || fixture.machine.calls("list_files") > listed, cx);
    assert_eq!(fixture.machine.calls("list_files in a thread"), in_thread, "the project was listed through a thread");
}

/// The pages opened from the list of threads act on the project's own folder, whichever
/// thread the chat showed before; Back returns to the list.
#[gpui_kit::test]
fn the_pages_of_the_list_of_threads_act_on_the_project(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let thread = SharedString::from(format!("thread-{}", fixture.draft_in(&api, "Look around")));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: api }, cx);
    fixture.tap(thread.clone(), cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    let in_thread = fixture.machine.calls("list_files in a thread");
    assert!(in_thread >= 1, "the Explorer didn't list the thread's workspace");
    fixture.tap(destination("chat"), cx);
    fixture.tap("chat-back", cx);
    fixture.wait(thread.clone(), false, cx);

    let listed = fixture.machine.calls("list_files");
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    fixture.wait_until("the project listed", || fixture.machine.calls("list_files") > listed, cx);
    assert_eq!(fixture.machine.calls("list_files in a thread"), in_thread, "the project was listed through the thread left");
    fixture.tap("back", cx);
    fixture.wait(thread, false, cx);
}

/// While the chat lists its threads, the bar's Chat starts a new one, from the list as
/// from a page opened there; in a thread it returns to it.
#[gpui_kit::test]
fn chat_starts_a_thread_from_the_list_and_returns_to_the_one_shown(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let dir = api.dir.to_string_lossy().into_owned();
    fixture.open_with_the_scripted_agent(api, cx);
    let before = fixture.threads_in(&dir).len();
    let label = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(destination("chat")).label().map(str::to_owned)
    }).unwrap();
    assert_eq!(label(cx).as_deref(), Some("New thread"));
    fixture.tap(destination("chat"), cx);
    fixture.wait("input-state", false, cx);
    fixture.wait_until("a new thread", || fixture.threads_in(&dir).len() == before + 1, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Keep this one", cx);
    assert_eq!(label(cx).as_deref(), Some("Chat"));

    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("chat"), cx);
    fixture.wait("input-state", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.threads_in(&dir).len(), before + 1, "Chat left the thread for a new one");

    fixture.tap("chat-back", cx);
    fixture.tap(destination("explorer"), cx);
    fixture.tap(destination("chat"), cx);
    fixture.wait("input-state", false, cx);
    fixture.wait_until("another thread", || fixture.threads_in(&dir).len() == before + 2, cx);
}

/// The Search button seeks as the keyboard's Search key does.
#[gpui_kit::test]
fn the_search_button_finds_the_lines(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap_label("Search in project files", cx);
    fixture.type_text("LAST_USED", cx);
    fixture.tap("search-go", cx);
    fixture.wait("found-0-0", false, cx);
    assert_eq!(fixture.machine.calls("search_files"), 1);
    fixture.tap("refresh-explorer", cx);
    fixture.wait("found-0-0", false, cx);
    assert_eq!(fixture.machine.calls("search_files"), 2);
    fixture.tap("clean", cx);
    fixture.wait("explorer-src", false, cx);
    assert!(!fixture.shows(&"found-0-0".into(), cx));
}

/// The platform's keyboard hears what the focused field is for: a search, a
/// line, and the chat's lines.
#[gpui_kit::test]
fn the_keyboard_follows_what_the_focused_field_is_for(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("explorer", cx);
    fixture.tap_label("Search in project files", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Search);
    fixture.tap(destination("changes"), cx);
    fixture.tap_label("Filter changes", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Done);
    fixture.tap(destination("chat"), cx);
    fixture.tap("input-state", cx);
    assert_eq!(fixture.keyboard(cx).input_action, TextInputAction::Enter);
}
