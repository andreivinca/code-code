use code_code_remote_client::calls;

use super::*;
use super::tools::text;

/// The machine's steps, short for a test.
const PACE: Duration = Duration::from_millis(20);

#[tokio::test(flavor = "multi_thread")]
async fn the_machine_lists_opens_and_tells_its_watchers() {
    let home = tempfile::tempdir().unwrap();
    let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
    let (session, mut events) = machine.connect().await.unwrap();
    assert_eq!(session.welcome().home.as_deref(), Some(machine.home()));
    let projects = session.call(calls::watch_projects()).await.unwrap();
    assert_eq!(projects.iter().map(|project| project.name.as_str()).collect::<Vec<_>>(), [PROJECT]);

    let home_listing = session.call(calls::list_directory(None)).await.unwrap();
    let names: Vec<&str> = home_listing.entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, [PROJECT, "notes", "web"]);
    let web = home_listing.entries.iter().find(|entry| entry.name == "web").unwrap();
    session.call(calls::open_project(web.path.clone())).await.unwrap();
    let Some(Event::Projects(now)) = events.recv().await else {
        panic!("the watcher wasn't told");
    };
    assert_eq!(now.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_viewer_reads_past_a_blank_line_at_the_page_boundary() {
    let home = tempfile::tempdir().unwrap();
    let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
    let (session, _events) = machine.connect().await.unwrap();
    let api = session.call(calls::watch_projects()).await.unwrap().remove(0);
    let path = api.dir.join(CHANGED);
    let page = code_code_remote_protocol::files::FILE_LINES;
    std::fs::write(&path, "x\n".repeat(page - 1) + "\nlast line\n\n").unwrap();
    let file = crate::tools::read_file(session, Some(crate::tools::Target::project(api)), text(&path)).await.unwrap();
    assert_eq!(file.text, "x\n".repeat(page - 1) + "\nlast line\n\n");
    assert_eq!(machine.calls("read_file"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binary_read_never_attaches_or_opens_a_tab() {
    let home = tempfile::tempdir().unwrap();
    let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
    let (session, _events) = machine.connect().await.unwrap();
    let api = session.call(calls::list_projects()).await.unwrap().remove(0);
    for name in ["logo.ico", "raw.bin"] {
        let path = api.dir.join(name);
        std::fs::write(&path, [0, 255, 13, 10]).unwrap();
        let bytes = session.read_bytes(api.path.clone(), None, path).await.unwrap();
        assert_eq!(bytes, [0, 255, 13, 10]);
    }
    assert_eq!(machine.calls("OpenFile"), 0);
    assert_eq!(machine.calls("Attach"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_s_tool_runs_only_while_the_thread_works_where_it_was_seen() {
    let home = tempfile::tempdir().unwrap();
    let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
    let (session, _events) = machine.connect().await.unwrap();
    let api = session.call(calls::watch_projects()).await.unwrap().remove(0);
    let dir = text(&api.dir);
    let thread = machine.host().draft_thread(dir.clone(), None, "Look around").await.unwrap();
    let revision = machine.host().workspace_revision(thread.0.clone()).await.unwrap();
    let args = json!({ "project": dir });
    session.call(calls::thread_tool(api.path.clone(), thread.0.clone(), revision, "list_files", args.clone())).await.unwrap();
    let path = api.dir.join("logo.ico");
    let stale_image = session.read_bytes(api.path.clone(), Some((thread.0.clone(), revision + 1)), path).await;
    assert!(stale_image.is_err_and(|error| error.to_string().contains("works elsewhere since")));
    assert_eq!(machine.calls("OpenFile"), 0);
    let stale = session.call(calls::thread_tool(api.path, thread.0, revision + 1, "list_files", args)).await.unwrap_err();
    assert!(format!("{stale:#}").contains("works elsewhere since"), "{stale:#}");
    assert_eq!(machine.calls("list_files in a thread"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hang_up_ends_the_session() {
    let home = tempfile::tempdir().unwrap();
    let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
    let (_session, mut events) = machine.connect().await.unwrap();
    machine.hang_up();
    assert!(matches!(events.recv().await, Some(Event::Ended(_))));
}
