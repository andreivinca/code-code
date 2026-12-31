//! The pages of a SQL server: its tree, and its queries over their results.

use code_code_core::plugin::view::FormValues;
use gpui_kit::{ClipboardItem, px, size};

use super::*;

/// The title of the first query opened on the server.
const QUERY: &str = "Query 1.sql";

/// The titles of the documents opened from the table.
const SELECTED: &str = "dbo.orders · Top 1000.sql";
const EDITED: &str = "dbo.orders · Edit Top 200";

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

/// Open the table's rows to edit from its menu in the tree, where the tree was left.
fn edit_table(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.tap(destination("data"), cx);
    if !fixture.shows(&"item-crm-orders".into(), cx) {
        open_table(fixture, cx);
        fixture.tap("back", cx);
    }
    fixture.long_press("item-crm-orders", cx);
    fixture.wait("sheet-content", false, cx);
    fixture.tap_label("Edit Top 200 Rows", cx);
    wait_for_rows(fixture, cx);
}

/// Wait until the rows of the document shown are all read.
fn wait_for_rows(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.wait(("grid-row", 0_usize), false, cx);
    fixture.wait("document-doing", true, cx);
}

/// Open the first query and type `text` in it.
fn write_query(fixture: &Fixture, text: &str, cx: &mut TestAppContext) {
    fixture.tap(destination("query"), cx);
    fixture.wait("no-documents", false, cx);
    fixture.tap("new-query", cx);
    fixture.tap("query-text", cx);
    fixture.type_text(text, cx);
}

/// The title of the document shown.
fn title(fixture: &Fixture, cx: &mut TestAppContext) -> String {
    fixture.wait("document-title", false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find("document-title").label().unwrap_or_default().to_owned()).unwrap()
}

/// Wait until the document shown is the one titled `expected`.
#[track_caller]
fn wait_for_title(fixture: &Fixture, expected: &str, cx: &mut TestAppContext) {
    let deadline = Instant::now() + PATIENCE;
    while title(fixture, cx) != expected {
        assert!(Instant::now() < deadline, "{expected} didn't show in time");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Where `id` is on the screen.
#[track_caller]
fn bounds(fixture: &Fixture, id: impl Into<ElementId>, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let id = id.into();
    fixture.wait(id.clone(), false, cx);
    cx.update_window(fixture.window, |_, window, _| window.find(id).bounds()).unwrap()
}

/// The titles on the sheet of the open documents.
fn open_documents(fixture: &Fixture, cx: &mut TestAppContext) -> Vec<String> {
    fixture.tap("open-documents", cx);
    fixture.wait("sheet-content", false, cx);
    let titles = cx.update_window(fixture.window, |_, window, _| {
        let entries = window.within("sheet-content").elements();
        entries.iter().filter_map(|entry| entry.label()).filter(|label| label.starts_with("dbo.")).map(str::to_owned).collect()
    });
    assert!(fixture.back(cx));
    titles.unwrap()
}

/// Where the cell of `row` in `column` is on the screen.
fn cell(fixture: &Fixture, row: usize, column: usize, cx: &mut TestAppContext) -> Point<Pixels> {
    fixture.wait(("grid-row", row), false, cx);
    cx.update_window(fixture.window, |_, window, _| window.within(("grid-row", row)).find(("grid-cell", column)).bounds().center()).unwrap()
}

/// Open the menu of the cell of `row` in `column`.
fn long_press_cell(fixture: &Fixture, row: usize, column: usize, cx: &mut TestAppContext) {
    let pressed = cell(fixture, row, column, cx);
    cx.update_window(fixture.window, |_, window, cx| {
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            window.dispatch_event(PlatformInput::LongPress(LongPressEvent { phase, start_position: pressed, position: pressed }), cx);
        }
    })
    .unwrap();
}

/// Wait until the machine has `text` in the first query, the phone's clock going on.
#[track_caller]
fn wait_for_text(fixture: &Fixture, text: &str, cx: &mut TestAppContext) {
    let deadline = Instant::now() + PATIENCE;
    while fixture.machine.query_text(QUERY).as_deref() != Some(text) {
        assert!(Instant::now() < deadline, "{text} didn't get to the machine in time");
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.settle(cx);
    }
}

/// Wait until `id` shows, the phone's clock going on.
#[track_caller]
fn wait_in_time(fixture: &Fixture, id: impl Into<ElementId>, cx: &mut TestAppContext) {
    let id = id.into();
    let deadline = Instant::now() + PATIENCE;
    while !fixture.shows(&id, cx) {
        assert!(Instant::now() < deadline, "{id:?} didn't show in time");
        cx.executor().advance_clock(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn a_server_has_pages_of_its_data_and_none_of_files(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    fixture.wait(destination("data"), false, cx);
    for page in ["query", "chat"] {
        assert!(fixture.shows(&destination(page), cx), "no {page}");
    }
    for page in ["explorer", "changes", "run", "results"] {
        assert!(!fixture.shows(&destination(page), cx), "{page} shows on a server");
    }
    fixture.settle(cx);
    let read = fixture.machine.calls("get_git_changes");
    cx.executor().advance_clock(Duration::from_secs(30));
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("get_git_changes"), read, "a server was asked for its changes in git");

    fixture.tap("chat-back", cx);
    fixture.wait("new-thread", false, cx);
    for page in ["data", "query", "chat"] {
        assert!(fixture.shows(&destination(page), cx), "no {page} on the list of threads");
    }
    fixture.tap(destination("data"), cx);
    fixture.wait("item-crm", false, cx);
}

/// A tap on the table runs a query of its rows: the query over them, as on the desktop.
#[gpui_kit::test]
fn a_table_s_query_opens_from_the_tree_over_its_rows(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    open_table(&fixture, cx);
    fixture.tap("main-action", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert_eq!(title(&fixture, cx), SELECTED);
    let (query, results) = (bounds(&fixture, "query-text", cx), bounds(&fixture, ("result-tab", 0_usize), cx));
    assert!(query.bottom() <= results.top(), "the results aren't under the query");

    fixture.tap(destination("data"), cx);
    fixture.wait("item-crm-orders-id", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("item-crm-orders", false, cx);
}

#[gpui_kit::test]
fn a_long_press_offers_what_can_be_done_with_an_item(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    assert_eq!(title(&fixture, cx), EDITED);
    for id in ["query-text", "query-context", "run-query", "close-results"] {
        assert!(!fixture.shows(&id.into(), cx), "{id} shows over rows to edit");
    }
}

/// What opened a document shows it again; the same table of another database has its own.
#[gpui_kit::test]
fn a_table_opened_again_shows_the_document_it_has(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    edit_table(&fixture, cx);
    assert_eq!(open_documents(&fixture, cx), [EDITED]);

    fixture.tap(destination("data"), cx);
    fixture.tap("back", cx);
    fixture.tap("back", cx);
    fixture.tap("item-archive", cx);
    fixture.long_press("item-archive-orders", cx);
    fixture.tap_label("Edit Top 200 Rows", cx);
    wait_for_rows(&fixture, cx);
    assert_eq!(open_documents(&fixture, cx), [EDITED, EDITED]);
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

/// The first rows show before all are read, which its exports wait for.
#[gpui_kit::test]
fn all_the_rows_are_read_and_saved_in_a_file(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    open_table(&fixture, cx);
    fixture.tap("main-action", cx);
    wait_for_rows(&fixture, cx);
    assert_eq!(fixture.machine.calls("get_view"), 2);
    fixture.tap("CSV", cx);
    let saved = fixture.home.path().join("orders.csv");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path(), "the file's name wasn't asked for");
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    fixture.wait_until("the file", || saved.exists(), cx);
    let text = std::fs::read_to_string(&saved).unwrap();
    assert!(text.starts_with("id,customer,note"), "{text}");
    assert!(text.contains("Customer 250"), "the rows after the first are missing");
}

/// The columns past the screen's side come in with a finger moving sideways, the rows
/// staying where they are.
#[gpui_kit::test]
fn a_wide_grid_scrolls_sideways(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    edit_table(&fixture, cx);
    fixture.finish_page_entrance(cx);
    let before = bounds(&fixture, ("grid-row", 1_usize), cx).origin;
    fixture.pan(250., -150., 0., TouchPhase::Ended, cx);
    let after = bounds(&fixture, ("grid-row", 1_usize), cx).origin;
    assert!(after.x < before.x, "the columns stayed at {:?}", after.x);
    assert_eq!(after.y, before.y, "the rows went down with the columns");
}

/// Back, the database, "+", Run and "…", in one row; the query's name under them.
#[gpui_kit::test]
fn a_query_s_header_names_its_database_over_the_query(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    write_query(&fixture, "select 1", cx);
    fixture.finish_page_entrance(cx);
    let row = ["back", "query-context", "new-query", "run-query", "open-documents"].map(|id| bounds(&fixture, id, cx));
    for (left, right) in row.iter().zip(&row[1..]) {
        assert!(left.right() <= right.left(), "{left:?} isn't before {right:?}");
        assert_eq!(left.center().y, right.center().y, "they aren't in one row");
    }
    let (database, new) = (row[1], row[2]);
    assert!(database.size.width < px(100.), "the database takes {:?}", database.size.width);
    assert!(new.left() - database.right() < px(16.), "the database isn't beside the buttons");
    let name = bounds(&fixture, "document-title", cx);
    assert!(name.top() >= row[0].bottom());
    assert!(bounds(&fixture, "query-text", cx).top() >= name.bottom());
}

#[gpui_kit::test]
fn a_query_typed_on_the_phone_runs_there_and_shows_its_results(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select 1", cx);
    wait_for_text(&fixture, "select 1", cx);
    fixture.type_text(" + 1", cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert_eq!(fixture.machine.query_text(QUERY).as_deref(), Some("select 1 + 1"), "it ran without what was typed last");
    fixture.tap(("result-tab", 1_usize), cx);
    fixture.wait(("grid-row", 0_usize), true, cx);

    fixture.machine.write_query(QUERY, "select 'from the agent'");
    let read = fixture.machine.calls("get_query");
    fixture.tap(destination("query"), cx);
    fixture.wait_until("the query read again", || fixture.machine.calls("get_query") > read, cx);
    fixture.settle(cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    assert_eq!(fixture.machine.query_text(QUERY).as_deref(), Some("select 'from the agent'"), "the phone put its text back");
}

/// The line between them goes with the finger, and closing the results leaves the page to
/// the query.
#[gpui_kit::test]
fn the_results_share_the_page_with_the_query_until_closed(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    write_query(&fixture, "select 1", cx);
    fixture.finish_page_entrance(cx);
    let whole = bounds(&fixture, "query-text", cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
    let shared = bounds(&fixture, "query-text", cx);
    assert!(shared.size.height < whole.size.height);

    let line = bounds(&fixture, "split-line", cx).center();
    for (phase, dy) in [(TouchPhase::Started, 0.), (TouchPhase::Moved, 60.), (TouchPhase::Moved, 120.), (TouchPhase::Ended, 120.)] {
        fixture.touch(phase, f32::from(line.x), f32::from(line.y) + dy, cx);
    }
    let dragged = bounds(&fixture, "query-text", cx);
    assert!(dragged.size.height > shared.size.height + px(80.), "the line stayed at {:?}", dragged.bottom());

    fixture.tap("close-results", cx);
    fixture.wait(("result-tab", 0_usize), true, cx);
    assert_eq!(bounds(&fixture, "query-text", cx), whole);
}

#[gpui_kit::test]
fn a_query_that_fails_shows_why_first(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select * from broken", cx);
    fixture.tap("run-query", cx);
    fixture.wait(("result-tab", 0_usize), false, cx);
    assert!(!fixture.shows(&("result-tab", 1_usize).into(), cx));
    fixture.wait("view-status", false, cx);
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
    wait_in_time(&fixture, ("result-tab", 0_usize), cx);
    assert_eq!(fixture.machine.calls("run_query"), 1);
}

#[gpui_kit::test]
fn a_query_s_database_is_chosen_and_the_query_closes(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    write_query(&fixture, "select 1", cx);
    fixture.tap("query-context", cx);
    fixture.wait("sheet-content", false, cx);
    let read = fixture.machine.calls("get_query");
    fixture.tap_label("archive", cx);
    fixture.wait_until("the database chosen", || fixture.machine.calls("set_query_context") == 1, cx);
    fixture.wait_until("the query read again", || fixture.machine.calls("get_query") > read, cx);
    fixture.tap("new-query", cx);
    fixture.wait_until("another query", || fixture.machine.query_text("Query 2.sql").is_some(), cx);
    fixture.wait_until("what was typed on the machine", || fixture.machine.query_text(QUERY).as_deref() == Some("select 1"), cx);
    wait_for_title(&fixture, "Query 2.sql", cx);
    fixture.tap("open-documents", cx);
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
    wait_for_text(&fixture, "select 1 + 1", cx);
    fixture.tap("run-query", cx);
    fixture.wait(("grid-row", 0_usize), false, cx);
}

/// A cell typed in from its menu shows changed, and reaches the server's table once applied.
#[gpui_kit::test]
fn a_cell_is_edited_from_its_menu_and_applied(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    long_press_cell(&fixture, 0, 1, cx);
    fixture.tap_label("Edit Cell", cx);
    fixture.settle(cx);
    fixture.type_text("New ", cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.wait_until("the edit", || fixture.machine.calls("edit_view") == 1, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.cell(EDITED, 0, 1).as_deref(), Some("New Customer 1"));

    fixture.tap("grid-apply", cx);
    fixture.wait_until("the changes applied", || fixture.machine.calls("apply_view_changes") == 1, cx);
    fixture.settle(cx);
    assert!(!fixture.shows(&"view-error".into(), cx));
    assert_eq!(fixture.machine.cell(EDITED, 0, 1).as_deref(), Some("New Customer 1"));
}

/// A row copied elsewhere fills the row added from its menu, in one call; Back leaves the
/// page, not the row.
#[gpui_kit::test]
fn a_row_is_pasted_in_the_added_one_and_back_keeps_it(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    let added = (0..).find(|row| fixture.machine.cell(EDITED, *row, 1).is_none()).unwrap();
    fixture.tap("grid-add-row", cx);
    fixture.wait_until("the row", || fixture.machine.calls("edit_view") == 1, cx);
    fixture.settle(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("251\tGrace\tNULL".into()));
    long_press_cell(&fixture, added, 1, cx);
    fixture.tap_label("Paste", cx);
    fixture.wait_until("the paste", || fixture.machine.calls("edit_view") == 2, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.cell(EDITED, added, 1).as_deref(), Some("Grace"));

    fixture.back(cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("edit_view"), 2);
}

/// The statements of the changes open as a query of their own, not run.
#[gpui_kit::test]
fn the_statements_of_the_changes_open_as_a_query(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    fixture.tap("grid-add-row", cx);
    fixture.tap("grid-preview", cx);
    fixture.wait("query-text", false, cx);
    assert_eq!(title(&fixture, cx), QUERY);
    assert_eq!(fixture.machine.query_text(QUERY).as_deref(), Some("INSERT INTO dbo.orders;"));
    assert_eq!(fixture.machine.calls("run_query"), 0);
}

/// A double tap types in the cell, the caret where the text starts.
#[gpui_kit::test]
fn a_double_tap_types_in_a_cell(cx: &mut TestAppContext) {
    let fixture = on_a_server(cx);
    edit_table(&fixture, cx);
    let tapped = cell(&fixture, 1, 1, cx);
    for click_count in [1, 2] {
        for event in tap_events(tapped) {
            let event = match event {
                PlatformInput::MouseDown(event) => PlatformInput::MouseDown(MouseDownEvent { click_count, ..event }),
                PlatformInput::MouseUp(event) => PlatformInput::MouseUp(MouseUpEvent { click_count, ..event }),
                other => other,
            };
            cx.update_window(fixture.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        }
        cx.update_window(fixture.window, |_, window, cx| window.render_frame(cx)).unwrap();
    }
    fixture.type_text("New ", cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("enter", cx)).unwrap();
    fixture.wait_until("the edit", || fixture.machine.calls("edit_view") == 1, cx);
    assert_eq!(fixture.machine.cell(EDITED, 1, 1).as_deref(), Some("New Customer 2"));
}
