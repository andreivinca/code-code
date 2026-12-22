//! The pages of a SQL server: its tree, its queries and their results.

use code_code_core::plugin::view::FormValues;

use super::*;

/// The title of the first query opened on the server.
const QUERY: &str = "Query 1.sql";

/// What the scripted server does until it is told to stop.
const ENDLESS: &str = "waitfor delay";

/// The phone on a thread of a SQL server the scripted machine has.
fn on_a_server(cx: &mut TestAppContext) -> Fixture {
    let fixture = Fixture::for_navigation(cx);
    let server = fixture.runtime.block_on(async {
        let (session, _) = fixture.machine.connect().await.unwrap();
        session.call(calls::create_project("sql".into(), FormValues::from([("name".into(), "shop".into())]))).await.unwrap()
    });
    fixture.open_scripted_draft(server, "Count the orders", cx);
    fixture
}

/// Go down the tree to the server's table.
fn open_table(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.tap(destination("data"), cx);
    for item in ["item-crm", "item-crm-tables", "item-crm-orders"] {
        fixture.tap(item, cx);
    }
    fixture.wait("item-crm-orders-id", false, cx);
}

/// Open the first query and type `text` in it.
fn write_query(fixture: &Fixture, text: &str, cx: &mut TestAppContext) {
    fixture.tap(destination("query"), cx);
    fixture.tap("first-query", cx);
    fixture.tap("query-text", cx);
    fixture.type_text(text, cx);
}

/// Wait until `id` shows, the phone's clock going on.
#[track_caller]
fn wait_in_time(fixture: &Fixture, id: &'static str, cx: &mut TestAppContext) {
    let deadline = Instant::now() + PATIENCE;
    while !fixture.shows(&id.into(), cx) {
        assert!(Instant::now() < deadline, "{id} didn't show in time");
        cx.executor().advance_clock(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn a_server_has_pages_of_its_data_and_none_of_files(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    fixture.wait(destination("data"), false, cx);
    for page in ["query", "results", "chat"] {
        assert!(fixture.shows(&destination(page), cx), "no {page}");
    }
    for page in ["explorer", "changes", "run"] {
        assert!(!fixture.shows(&destination(page), cx), "{page} shows on a server");
    }
    fixture.settle(cx);
    let read = fixture.machine.calls("get_git_changes");
    cx.executor().advance_clock(Duration::from_secs(30));
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("get_git_changes"), read, "a server was asked for its changes in git");
}

#[gpui_kit::test]
fn a_table_s_rows_open_from_the_tree_and_one_shows_whole(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    open_table(&fixture, cx);
    fixture.tap("main-action", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    fixture.tap(("grid-row", 1_usize), cx);
    fixture.wait("row-fields", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("row-fields", true, cx);
    assert!(fixture.shows(&("grid-row", 0_usize).into(), cx), "Back left the results");

    fixture.tap(destination("data"), cx);
    fixture.wait("item-crm-orders-id", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("item-crm-orders", false, cx);
}

#[gpui_kit::test]
fn a_long_press_offers_what_can_be_done_with_an_item(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    open_table(&fixture, cx);
    fixture.tap("back", cx);
    fixture.long_press("item-crm-orders", cx);
    fixture.wait("sheet-content", false, cx);
    fixture.tap_label("Edit Top 200 Rows", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert!(!fixture.shows(&"result-0".into(), cx), "one grid shows tabs");
}

#[gpui_kit::test]
fn the_filter_leaves_the_items_holding_it_and_back_clears_it(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    fixture.tap(destination("data"), cx);
    fixture.wait("item-archive", false, cx);
    fixture.tap("tree-filter", cx);
    fixture.type_text("CR", cx);
    fixture.wait("item-archive", true, cx);
    assert!(fixture.shows(&"item-crm".into(), cx));
    assert!(fixture.back(cx));
    fixture.wait("item-archive", false, cx);
}

#[gpui_kit::test]
fn the_rows_after_the_first_are_read_as_the_user_scrolls_to_them(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    open_table(&fixture, cx);
    fixture.tap("main-action", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("get_view"), 1, "rows were read before they were looked at");
    let last = ("grid-row", 249_usize).into();
    let deadline = Instant::now() + PATIENCE;
    while !fixture.shows(&last, cx) {
        assert!(Instant::now() < deadline, "the last row was never read");
        fixture.pan(180., 0., -240., TouchPhase::Ended, cx);
    }
    assert_eq!(fixture.machine.calls("get_view"), 3);
}

/// The columns past the screen's side come in with a finger moving sideways, the rows
/// staying where they are.
#[gpui_kit::test]
fn a_wide_grid_scrolls_sideways(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = on_a_server(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    open_table(&fixture, cx);
    fixture.tap("main-action", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    fixture.settle(cx);
    let place = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("grid-row", 1_usize)).bounds().origin - window.find("grid").bounds().origin
        }).unwrap()
    };
    let before = place(cx);
    fixture.pan(250., -150., 0., TouchPhase::Ended, cx);
    let after = place(cx);
    assert!(after.x < before.x, "the columns stayed at {:?}", after.x);
    assert_eq!(after.y, before.y, "the rows went down with the columns");
}

#[gpui_kit::test]
fn a_query_typed_on_the_phone_runs_there_and_shows_its_results(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select 1", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait_until("the text on the machine", || fixture.machine.query_text(QUERY).as_deref() == Some("select 1"), cx);
    fixture.type_text(" + 1", cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert_eq!(fixture.machine.query_text(QUERY).as_deref(), Some("select 1 + 1"), "it ran without what was typed last");
    fixture.tap("result-1", cx);
    fixture.wait("result-text", false, cx);

    fixture.machine.write_query(QUERY, "select 'from the agent'");
    let read = fixture.machine.calls("get_query");
    fixture.tap(destination("query"), cx);
    fixture.wait_until("the query read again", || fixture.machine.calls("get_query") > read, cx);
    fixture.settle(cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert_eq!(fixture.machine.query_text(QUERY).as_deref(), Some("select 'from the agent'"), "the phone put its text back");
}

#[gpui_kit::test]
fn a_query_that_fails_shows_why_first(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select * from broken", cx);
    fixture.tap("run-query", cx);
    fixture.wait("result-failed", false, cx);
}

#[gpui_kit::test]
fn a_query_that_takes_long_can_be_stopped(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, ENDLESS, cx);
    fixture.tap("run-query", cx);
    fixture.wait("stop-query", false, cx);
    fixture.settle(cx);
    cx.executor().advance_clock(Duration::from_secs(5));
    fixture.settle(cx);
    assert!(fixture.shows(&"stop-query".into(), cx), "the query is still running");
    fixture.tap("stop-query", cx);
    wait_in_time(&fixture, "result-failed", cx);
    assert_eq!(fixture.machine.calls("run_query"), 1);
}

#[gpui_kit::test]
fn a_query_s_database_is_chosen_and_the_query_closes(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select 1", cx);
    fixture.tap("query-context", cx);
    fixture.tap_label("archive", cx);
    fixture.wait_until("the database chosen", || fixture.machine.calls("set_query_context") == 1, cx);
    fixture.tap("new-query", cx);
    fixture.wait_until("another query", || fixture.machine.query_text("Query 2.sql").is_some(), cx);
    fixture.wait_until("what was typed on the machine", || fixture.machine.query_text(QUERY).as_deref() == Some("select 1"), cx);
    fixture.settle(cx);
    fixture.tap("open-queries", cx);
    fixture.tap_label("Close Query 2.sql", cx);
    fixture.wait_until("the query closed", || fixture.machine.query_text("Query 2.sql").is_none(), cx);
    fixture.wait("query-text", false, cx);
}

/// What was typed as the connection was lost is there once it is back, and runs.
#[gpui_kit::test]
fn what_was_typed_outlives_a_lost_connection(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select 1", cx);
    fixture.machine.hang_up();
    fixture.wait_connection("lost", |connection| !connection.is_online(), cx);
    fixture.type_text(" + 1", cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    fixture.wait_connection("back", Connection::is_online, cx);
    fixture.settle(cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait_until("the text on the machine", || fixture.machine.query_text(QUERY).as_deref() == Some("select 1 + 1"), cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
}
