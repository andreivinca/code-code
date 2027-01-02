//! Opening a folder of a machine as a project, however its answer comes.

use code_code_core::plugin::remote::TestsOf;

use super::*;

/// Back while a dialog is open closes the dialog, and only it.
#[gpui_kit::test]
fn back_closes_a_dialog_and_stays_on_its_page(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.open_page("changes", cx);
    fixture.long_press("change-0", cx);
    fixture.tap_label("Revert", cx);
    assert!(fixture.dialog_open(cx));
    assert!(fixture.back(cx));
    assert!(!fixture.dialog_open(cx), "Back left the dialog open");
    assert!(fixture.shows(&"change-0".into(), cx), "Back left the page too");
    assert!(fixture.back(cx));
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("revert_git_changes"), 0);
}

/// Back while a folder of the Explorer is on its way leaves the page and
/// drops the listing: the Explorer shows where it was when it shows again.
#[gpui_kit::test]
fn back_while_a_folder_lists_leaves_it_unlisted(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.open_page("explorer", cx);
    fixture.wait("explorer-src", false, cx);
    let gate = fixture.machine.hold_next("list_files");
    fixture.tap("explorer-src", cx);
    assert!(fixture.back(cx));
    fixture.wait("chat-back", false, cx);
    gate.notify_one();
    fixture.settle(cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-src", false, cx);
    assert!(!fixture.shows(&"explorer-session.rs".into(), cx), "the dropped listing showed");
}

#[gpui_kit::test]
fn opening_a_folder_adds_a_project_and_shows_its_pages(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    // The home folder holds api, notes and web, folders in that order.
    fixture.tap("entry-2", cx);
    fixture.wait("entry-2", true, cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!(project.name, "web");
    fixture.tap("chat-back", cx);
    fixture.wait(fixture.of_machine("{id}-project-1"), false, cx);
}

/// A copy the machine runs another one's tests on is no chat's: it opens on its files.
#[gpui_kit::test]
fn a_copy_tests_run_on_opens_on_its_files_without_a_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let of = TestsOf { computer: "me@laptop".into(), root: "/src/web".into(), branch: "main".into() };
    fixture.machine.run_tests_of(&fixture.machine.home().join("web"), of);
    fixture.tap(fixture.of_machine("{id}-project-1"), cx);
    fixture.wait(destination("explorer"), false, cx);
    assert!(fixture.shows(&destination("run"), cx));
    for page in ["chat", "changes"] {
        assert!(!fixture.shows(&destination(page), cx), "{page} shows on a copy");
    }
    fixture.tap(destination("run"), cx);
    assert!(fixture.back(cx));
    fixture.wait("explorer-package.json", false, cx);
    assert!(fixture.back(cx));
    fixture.wait(fixture.of_machine("{id}-project-1"), false, cx);
}

/// A new folder shows once made, to open; one that can't be made says why over its folder.
#[gpui_kit::test]
fn a_new_folder_is_made_in_the_one_shown_and_opens(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    browse_web(&fixture, cx);
    let name_it = |name: &str, cx: &mut TestAppContext| {
        fixture.tap("new-folder", cx);
        fixture.wait("new-folder-name", false, cx);
        fixture.type_text(name, cx);
        cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
        fixture.wait("new-folder-name", true, cx);
    };
    name_it("a/b", cx);
    fixture.wait("open-error", false, cx);
    fixture.wait("new-folder", false, cx);
    name_it("fresh", cx);
    fixture.wait_until("the folder is made", || fixture.machine.home().join("web/fresh").is_dir(), cx);
    fixture.wait("open-error", true, cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!(project.name, "fresh");
}

#[gpui_kit::test]
fn a_sql_server_is_added_from_the_machines_form_and_shows_its_pages(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.tap(fixture.of_machine("open-on-{id}"), cx);
    fixture.tap("form-sql", cx);
    fixture.wait("form-submit", false, cx);
    fixture.tap("form-choice-engine-sql_server", cx);
    fixture.tap("form-test", cx);
    fixture.wait("form-tested", false, cx);
    fixture.tap("form-submit", cx);
    fixture.wait("chat-back", false, cx);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!((project.name.as_str(), project.kind.as_str()), ("orders", "sql"));
    fixture.tap("chat-back", cx);
    fixture.wait("form-submit", true, cx);
}

/// A double tap on "Open this folder" asks the machine once and shows the
/// project once, though both taps land before the screen changes.
#[gpui_kit::test]
fn a_double_tap_opens_a_folder_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["open-folder", "open-folder"], cx);
    fixture.wait("opening", false, cx);
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 2, "the project showed more than once");
}

/// Up and the other rows, tapped while a folder opens, do nothing: the
/// folder that opens is the one asked first.
#[gpui_kit::test]
fn what_is_tapped_while_a_folder_opens_does_nothing(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap_at_once(&["open-folder", "up", "entry-0"], cx);
    fixture.wait("opening", false, cx);
    assert!(!fixture.shows(&"up".into(), cx), "Up shows while the folder opens");
    gate.notify_one();
    fixture.wait("chat-back", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in the project");
    };
    assert_eq!(project.path, project.dir, "the project file opened instead of the folder");
    assert_eq!(project.name, "web");
}

/// Back while a folder opens stays back: the opening, done later, doesn't
/// bring the user to the project.
#[gpui_kit::test]
fn back_while_a_folder_opens_stays_back(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    browse_web(&fixture, cx);
    let gate = fixture.machine.hold_next("OpenProject");
    fixture.tap("open-folder", cx);
    fixture.wait("opening", false, cx);
    fixture.tap("back", cx);
    fixture.wait("opening", true, cx);
    gate.notify_one();
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert_eq!(fixture.screens(cx), 1, "the late opening changed the screen");
    assert!(!fixture.shows(&"chat-back".into(), cx));
}

/// A project file that fails to open says why over its folder listed again,
/// from where the folder opens when asked again.
#[gpui_kit::test]
fn after_a_failed_opening_the_folder_opens_when_asked_again(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    browse_web(&fixture, cx);
    std::fs::remove_file(web.join("Web.sln")).unwrap();
    fixture.tap("entry-0", cx);
    fixture.wait("open-error", false, cx);
    fixture.wait("entry-0", true, cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 2);
    assert_eq!(fixture.screens(cx), 2);
}

/// A folder listed before the machine was connected again is listed again
/// through the new connection, which then opens it.
#[gpui_kit::test]
fn a_folder_listed_before_a_reconnection_opens_through_the_new_one(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    browse_web(&fixture, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait_connection("connected", |connection| matches!(connection, Connection::Connected { .. }), cx);
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.machine.calls("OpenProject"), 1);
    assert!(!fixture.shows(&"open-error".into(), cx));
}

/// Have the machine open the projects at `opened` first, then open its folder
/// `web` from the phone, the answer lost with the connection, which comes back.
fn open_web_unanswered(fixture: &Fixture, opened: &[PathBuf], cx: &mut TestAppContext) {
    fixture.runtime.block_on(async {
        let session = fixture.machine.connect().await.unwrap().0;
        for path in opened {
            session.call(calls::open_project(path.clone())).await.unwrap();
        }
    });
    browse_web(fixture, cx);
    let asked = fixture.machine.calls("OpenProject") + 1;
    let _held = fixture.machine.hold_next("OpenProject");
    fixture.tap("open-folder", cx);
    fixture.wait_until("the machine was asked", || fixture.machine.calls("OpenProject") == asked, cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    cx.executor().advance_clock(Duration::from_secs(2));
}

/// The project the user is in, as the phone keeps it.
fn project_in(fixture: &Fixture, cx: &mut TestAppContext) -> RemoteProjectInfo {
    let Some(Place::Project { project, .. }) = fixture.last(cx) else {
        panic!("the phone doesn't keep that the user is in a project");
    };
    project
}

/// An opening whose answer was lost with the connection shows the project
/// when the machine, connected again, lists it.
#[gpui_kit::test]
fn an_opening_that_went_unanswered_shows_the_project_the_machine_lists(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, std::slice::from_ref(&web), cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(fixture.screens(cx), 2);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// A folder and the solution in it are two projects: an unanswered opening of
/// the folder shows the folder's, whichever the machine lists first.
#[gpui_kit::test]
fn an_unanswered_folder_opening_shows_the_folder_listed_after_its_solution(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.join("Web.sln"), web.clone()], cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// As [`an_unanswered_folder_opening_shows_the_folder_listed_after_its_solution`],
/// the machine listing the folder first.
#[gpui_kit::test]
fn an_unanswered_folder_opening_shows_the_folder_listed_before_its_solution(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.clone(), web.join("Web.sln")], cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}

/// An unanswered opening of a folder the machine doesn't list, only the
/// solution in it, shows nothing for it: it says why over the folder, which
/// opens when asked again.
#[gpui_kit::test]
fn an_unanswered_folder_opening_never_shows_its_solution_for_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let web = fixture.machine.home().join("web");
    open_web_unanswered(&fixture, &[web.join("Web.sln")], cx);
    fixture.wait("open-error", false, cx);
    assert_eq!(fixture.screens(cx), 2, "the phone left the folders");
    fixture.tap("open-folder", cx);
    fixture.wait("chat-back", false, cx);
    assert_eq!(project_in(&fixture, cx).path, web);
}
