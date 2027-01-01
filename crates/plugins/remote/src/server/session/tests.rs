use std::rc::Rc;

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::events::{Event, FrontendId};
use code_code_core::paths;
use code_code_core::ide::{BindingState, ProjectRef, ThreadBinding, WorkspaceKey};
use code_code_core::plugin::fixture::{self, NotebookPlugin};
use code_code_core::plugin::remote::{AgentTools, Caller, ReviewedClose, UnsavedDocument};
use code_code_core::plugin::{PreparedThread, Provisioning, ThreadChoices};
use code_code_core::runtime::{self, LocalFuture, Model};
use code_code_core::testing::Scratch;
use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use code_code_core::plugin::{FolderProject, Plugins, ProjectMaker, ProjectModel, ProjectPlugin, ToolInstall};
use code_code_remote_protocol::{self as protocol, ClientMessage, Hello, Peer, Request, Response, ServerMessage};
use serde_json::Value;

use super::Session;
use crate::hosts::Hosts;
use crate::server::session_in_process;

/// The file a note project keeps its text in.
const NOTE_FILE: &str = "note.form";

/// Projects made from a form of one field, `text`: a folder in `0` holding the text.
struct NotePlugin(PathBuf);

impl NotePlugin {
    fn form(text: &str) -> Form {
        Form { title: "Add Note".into(), fields: vec![FormField::new("text", "Text", FieldKind::Text).value(text)], submit: "Add".into(), test: None }
    }
}

impl ProjectPlugin for NotePlugin {
    fn kind(&self) -> &'static str {
        "note"
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.join(NOTE_FILE).is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(FolderProject::open(path)?))
    }

    fn icon(&self) -> &'static str {
        ""
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }

    fn maker(&self) -> Option<&dyn ProjectMaker> {
        Some(self)
    }
}

impl ProjectMaker for NotePlugin {
    fn creation_form(&self) -> Form {
        Self::form("")
    }

    fn create(&self, values: &FormValues) -> anyhow::Result<PathBuf> {
        let dir = self.0.join("note");
        std::fs::create_dir_all(&dir)?;
        self.edit(&dir, values)?;
        Ok(dir)
    }

    fn edit_form(&self, path: &Path) -> anyhow::Result<Form> {
        Ok(Self::form(&std::fs::read_to_string(path.join(NOTE_FILE))?))
    }

    fn edit(&self, path: &Path, values: &FormValues) -> anyhow::Result<()> {
        Ok(std::fs::write(path.join(NOTE_FILE), values.get("text").cloned().unwrap_or_default())?)
    }
}

fn note(text: &str) -> FormValues {
    FormValues::from([("text".to_string(), text.to_string())])
}

/// Agents' tools for a session whose client calls none.
struct NoTools;

impl AgentTools for NoTools {
    fn call(&self, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
        Box::pin(async move { Err(format!("No tool {name} here")) })
    }

    fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
        Box::pin(async move { Err(format!("No thread {thread} here")) })
    }

    fn call_in_thread(&self, _: ThreadBinding, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
        Box::pin(async move { Err(format!("No tool {name} here")) })
    }

    fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
        Box::pin(async move { Err(format!("No chat for {} here", project.display())) })
    }

    fn configure_thread(&self, project: PathBuf, _: String, _: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
        Box::pin(async move { Err(format!("No chat for {} here", project.display())) })
    }
}

/// Agents' tools of a machine whose chat's host keeps the threads `0`; a tool
/// answers which thread's workspace it ran on.
pub(crate) struct Threads(pub(crate) Vec<ThreadBinding>);

impl AgentTools for Threads {
    fn call(&self, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
        Box::pin(async move { Err(format!("{name} names no thread")) })
    }

    fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
        let kept = self.0.iter().find(|binding| binding.thread == thread).cloned();
        Box::pin(async move { Ok(kept) })
    }

    fn call_in_thread(&self, binding: ThreadBinding, name: String, _: Value) -> LocalFuture<Result<Value, String>> {
        Box::pin(async move { Ok(serde_json::json!({ "tool": name, "thread": binding.thread })) })
    }

    fn thread_choices(&self, _: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
        Box::pin(async move { Ok(ThreadChoices::original_only()) })
    }

    fn configure_thread(&self, project: PathBuf, choice: String, _: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
        let prepared = PreparedThread { project, kind: fixture::KIND.into(), files: false, choice, provisioning: Provisioning::NewInstance, configured: Default::default(), pinned: false };
        Box::pin(async move { Ok(prepared) })
    }
}

/// The tools of the machine of `ide`, any of which closes the workspace that the thread of
/// `binding` works in.
struct Closer {
    ide: Model<Ide>,
    binding: ThreadBinding,
}

impl AgentTools for Closer {
    fn call(&self, _: String, _: Value) -> LocalFuture<Result<Value, String>> {
        let (ide, binding) = (self.ide.clone(), self.binding.clone());
        Box::pin(async move {
            let owner = ProjectRef { path: binding.project, machine: None };
            ide.update(|ide| ide.close_thread_workspace(&owner, &binding.thread));
            Ok(Value::Null)
        })
    }

    fn thread_binding(&self, _: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
        let binding = self.binding.clone();
        Box::pin(async move { Ok(Some(binding)) })
    }

    fn call_in_thread(&self, binding: ThreadBinding, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        NoTools.call_in_thread(binding, name, args)
    }

    fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
        NoTools.thread_choices(project)
    }

    fn configure_thread(&self, project: PathBuf, choice: String, values: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
        NoTools.configure_thread(project, choice, values)
    }
}

/// Why `result` failed; empty when it did not.
fn refusal<T>(result: anyhow::Result<T>) -> String {
    result.err().map(|error| format!("{error:#}")).unwrap_or_default()
}

/// A notebook's thread `thread`, working in a notebook of its own.
pub(crate) fn own_notebook(thread: &str, project: &Path) -> ThreadBinding {
    ThreadBinding {
        thread: thread.into(),
        project: project.to_path_buf(),
        kind: fixture::KIND.into(),
        choice: fixture::SCRATCH.into(),
        provisioning: Provisioning::NewInstance,
        settings: None,
        label: None,
        cwd: project.to_path_buf(),
        checkout: None,
        state: BindingState::Ready,
        revision: 1,
    }
}

#[cfg(unix)]
#[test]
fn watches_an_inactive_pty_without_selecting_it_or_attaching_documents() {
    use code_code_core::terminal::{TerminalScreen, TerminalSize};
    use code_code_core::workspace::TerminalAction;
    use code_code_remote_protocol::{ClientMessage, Request, decode, encode};
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!("code-code-pty-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let workspace = ide.update(|ide| ide.loaded_workspace(0)).unwrap();
    let (shown, other) = workspace.update(|w| {
        w.open_terminal(None, None, true).unwrap();
        let shown = w.active_panel_tab();
        let ix = w.open_terminal(None, None, false).unwrap();
        (shown, w.panel_tabs()[ix].id.clone())
    });
    let (send, receive) = crate::server::session_in_process(&ide, Rc::new(Threads(Vec::new())));
    let ask = |id, request| send.try_send(encode(&ClientMessage::Request { id, request }).unwrap()).unwrap();
    ask(1, Request::WatchTerminal { watch: 7, path: dir.clone(), thread: None, tab: other });
    let fit = TerminalSize { columns: 64, lines: 12, ..Default::default() };
    let run = async {
        let mut screen = TerminalScreen::default();
        let mut sent = false;
        let mut closed = false;
        loop {
            match decode::<ServerMessage>(receive.recv().await.unwrap()).unwrap() {
                ServerMessage::Response { result, .. } => { result.unwrap(); }
                ServerMessage::TerminalFrame { watch: 7, frame: Some((size, delta)) } => {
                    delta.apply(&mut screen).unwrap();
                    if !sent {
                        ask(2, Request::TerminalInput { watch: 7, action: TerminalAction::Resize(fit) });
                        ask(3, Request::TerminalInput { watch: 7, action: TerminalAction::Type(b"printf 'cc%s\\n' terminal\r".to_vec()) });
                        sent = true;
                    }
                    if !closed && size == fit && screen.lines.iter().any(|line| line.text.contains("ccterminal")) {
                        assert_eq!(workspace.read().active_panel_tab(), shown);
                        ask(4, Request::TerminalInput { watch: 7, action: TerminalAction::Type(b"exit\r".to_vec()) });
                        closed = true;
                    }
                }
                ServerMessage::TerminalFrame { watch: 7, frame: None } => {
                    assert!(closed);
                    break;
                }
                _ => panic!("unexpected message while watching just a terminal"),
            }
        }
    };
    runtime::block_on(smol::future::or(run, async {
        runtime::sleep(Duration::from_secs(10)).await;
        panic!("Timed out waiting for the PTY");
    }));
    workspace.update(|w| w.close_panel_tab(shown.unwrap())).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn two_clients_attach_different_threads_without_changing_what_shows_here() {
    let dir = std::env::temp_dir().join(format!("code-code-host-threads-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let tools = Rc::new(Threads(vec![own_notebook("t1", &dir), own_notebook("t2", &dir), own_notebook("elsewhere", &dir.join("other"))]));
    let session = || Session::new(ide.downgrade(), smol::channel::unbounded().0, tools.clone(), Hosts::default());
    let attach = |session: &mut Session, thread: &str| {
        let workspace = runtime::block_on(session.thread_workspace(&dir, thread.into(), 1))?;
        anyhow::Ok(session.subscribe(&workspace))
    };
    let (mut one, mut two) = (session(), session());
    let shown = ide.read().active();

    let first = attach(&mut one, "t1").unwrap();
    let second = attach(&mut two, "t2").unwrap();
    assert_ne!(first, second);
    assert_eq!(attach(&mut one, "t1").unwrap(), first, "the thread's workspace opened twice");
    one.detach(first);
    assert!(one.attached.contains_key(&first), "detaching one attach stopped the other");
    one.detach(first);
    assert!(!one.attached.contains_key(&first));
    let moved = runtime::block_on(one.binding_of(&dir, "t1".into(), 2));
    assert!(refusal(moved).contains("works elsewhere since"));
    assert_eq!((ide.read().active(), ide.read().selected_thread()), (shown, None), "attaching a thread's workspace showed it here");
    assert_eq!(ide.read().projects().len(), 1, "a thread's workspace was listed as a project");
    assert_eq!(ide.read().owner_of(second), Some((0, WorkspaceKey::Instance("t2".into()))));

    assert!(refusal(attach(&mut one, "elsewhere")).contains("was made for"));
    assert!(refusal(attach(&mut one, "unknown")).contains("no project's workspace"));
    let closed = runtime::block_on(two.binding_of(&dir.join("closed"), "t2".into(), 1));
    assert!(refusal(closed).contains("No project"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_that_ends_while_its_workspace_is_looked_up_follows_nothing() {
    let dir = std::env::temp_dir().join(format!("code-code-host-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let tools = Rc::new(Threads(vec![own_notebook("t1", &dir)]));
    let mut session = Session::new(ide.downgrade(), smol::channel::unbounded().0, tools, Hosts::default());
    let thread = || Some(("t1".to_string(), 1));

    let finding = session.begin_terminal_watch(7, &dir, thread()).unwrap();
    session.terminals.remove(&7);
    let found = runtime::block_on(finding);
    assert!(found.is_ok(), "the thread's workspace was not found");
    assert!(refusal(session.watch_terminal(7, found, "none")).contains("cancelled"));
    assert!(session.terminals.is_empty());

    let finding = session.begin_navigation_watch(8, &dir, thread());
    session.unwatch_navigation(8);
    let found = runtime::block_on(finding);
    assert!(refusal(session.watch_navigation(8, found)).contains("cancelled"));
    assert!(session.navigation.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_thread_is_set_up_by_this_machine_for_a_project_open_here_only() {
    let dir = std::env::temp_dir().join(format!("code-code-host-new-thread-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let session = Session::new(ide.downgrade(), smol::channel::unbounded().0, Rc::new(Threads(Vec::new())), Hosts::default());

    let Ok(Response::ThreadChoices(choices)) = runtime::block_on(session.thread_choices(dir.clone())) else {
        panic!("no choices listed for a project open here");
    };
    assert_eq!(choices, ThreadChoices::original_only());
    let Ok(Response::PreparedThread(prepared)) = runtime::block_on(session.configure_thread(dir.clone(), fixture::SANDBOX.into(), FormValues::new())) else {
        panic!("no workspace set up for a project open here");
    };
    assert_eq!((prepared.project, prepared.choice.as_str()), (dir.clone(), fixture::SANDBOX));
    assert!(refusal(runtime::block_on(session.thread_choices(dir.join("closed")))).contains("No project"));
    assert!(refusal(runtime::block_on(session.configure_thread(dir.join("closed"), fixture::SANDBOX.into(), FormValues::new()))).contains("No project"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_with_unsaved_changes_no_client_shows_closes_only_as_reviewed() {
    close_hidden_workspace(ReviewedClose::Discard, "original");
    close_hidden_workspace(ReviewedClose::Save, "changed since reconnect");
}

/// Close a project with an unsaved file in a hidden workspace after a reconnect.
fn close_hidden_workspace(how: ReviewedClose, expected: &str) {
    let dir = std::env::temp_dir().join(format!("code-code-host-close-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let file = dir.join("note.txt");
    std::fs::write(&file, "original").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let child = runtime::block_on(Ide::thread_workspace(&ide, own_notebook("t1", &dir))).unwrap();
    let write = |text: &str| child.update(|w| w.write_file(&file, text.into(), false, FrontendId::next())).unwrap();
    write("unsaved");
    let (out, _client) = smol::channel::unbounded();
    let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());
    let listed = || ide.read().projects().iter().any(|project| project.path() == dir);

    let refused = refusal(session.close_project(&dir, false));
    assert!(refused.contains("note.txt"), "the refusal does not name the unsaved file: {refused}");
    assert!(refusal(session.close_project(&dir, true)).contains("only once reviewed"));
    assert!(listed());

    let review = |session: &mut Session| match session.review_close(&dir) {
        Ok(Response::CloseReview(review)) => review,
        _ => panic!("no review"),
    };
    let first = review(&mut session);
    assert_eq!(first.unsaved, vec![UnsavedDocument { path: file.clone(), place: "thread t1's own".into() }]);
    write("changed after the review");
    let stale = runtime::block_on(session.close_reviewed(first.review, ReviewedClose::Discard));
    assert!(refusal(stale).contains("changed since it was reviewed"));
    assert!(refusal(runtime::block_on(session.close_reviewed(first.review, ReviewedClose::Discard))).contains("review them again"));
    assert!(listed());

    let before_reconnect = review(&mut session);
    drop(session);
    write("changed since reconnect");
    let (out, _client) = smol::channel::unbounded();
    let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());
    let second = review(&mut session);
    assert!(runtime::block_on(session.close_reviewed(before_reconnect.review, ReviewedClose::Discard)).is_err());
    assert!(listed());
    runtime::block_on(session.close_reviewed(second.review, how)).unwrap();
    assert!(!listed());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_client_hears_that_a_tool_closed_a_workspace_before_the_answer_of_the_tool() {
    let scratch = Scratch::new("tool-closes");
    let dir = scratch.0.clone();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let binding = own_notebook("t1", &dir);
    let (client, heard) = session_in_process(&ide, Rc::new(Closer { ide: ide.clone(), binding: binding.clone() }));
    let ask = |id, request| client.try_send(protocol::encode(&ClientMessage::Request { id, request }).unwrap()).unwrap();
    let hear = async || protocol::decode::<ServerMessage>(heard.recv().await.unwrap()).unwrap();
    runtime::block_on(async {
        client.send(protocol::hello(&Caller::named("me@here"))).await.unwrap();
        ask(1, Request::AttachThread { project_path: dir.clone(), thread_id: binding.thread.clone(), expected_revision: binding.revision });
        let attached = loop {
            if let ServerMessage::Response { id: 1, result } = hear().await {
                break result.unwrap();
            }
        };
        let Response::Attached { workspace: own, .. } = attached else {
            panic!("the thread's workspace was not attached");
        };
        ask(2, Request::Tool { name: "close".into(), args: Value::Null });
        loop {
            match hear().await {
                ServerMessage::Closed { workspace, for_good: true } if workspace == own => break,
                ServerMessage::Response { id: 2, .. } => panic!("the answer came first"),
                _ => {}
            }
        }
    });
}

#[test]
fn what_a_terminal_copies_goes_only_to_the_windows_of_its_machine() {
    let scratch = Scratch::new("copies");
    let dir = scratch.0.clone();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let connect = async |requests: Vec<Request>| {
        let (client, heard) = session_in_process(&ide, Rc::new(Threads(Vec::new())));
        client.send(protocol::hello(&Caller::named("me@here"))).await.unwrap();
        for (id, request) in (1..).zip(requests) {
            client.send(protocol::encode(&ClientMessage::Request { id, request }).unwrap()).await.unwrap();
            loop {
                if let ServerMessage::Response { result, .. } = protocol::decode(heard.recv().await.unwrap()).unwrap() {
                    result.unwrap();
                    break;
                }
            }
        }
        (client, heard)
    };
    let copied_before_the_page = async |heard: &smol::channel::Receiver<Value>| {
        let mut copied = Vec::new();
        loop {
            match protocol::decode(heard.recv().await.unwrap()).unwrap() {
                ServerMessage::CopyToClipboard(text) => copied.push(text),
                ServerMessage::OpenUrl(_) => return copied,
                _ => {}
            }
        }
    };
    runtime::block_on(async {
        let attach = || Request::Attach { path: dir.clone() };
        let (_window, window_heard) = connect(vec![attach(), Request::AttachWindow { tools: Vec::new() }]).await;
        let (_machine, machine_heard) = connect(vec![attach()]).await;
        ide.read().events().emit(Event::CopyToClipboard("copied".into()));
        ide.read().events().emit(Event::OpenUrl("http://localhost:1".into()));
        assert_eq!(copied_before_the_page(&window_heard).await, ["copied"]);
        assert!(copied_before_the_page(&machine_heard).await.is_empty());
    });
}

#[test]
fn a_client_is_known_by_its_computer_while_it_is_connected() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let mut session = Session::new(ide.downgrade(), smol::channel::unbounded().0, Rc::new(NoTools), Hosts::default());
    let known = || ide.read().callers().unwrap().connected.into_iter().map(|connected| (connected.caller.computer, connected.through)).collect::<Vec<_>>();
    assert!(known().is_empty());
    session.welcome(Hello { peer: Peer::this(), caller: Caller::named("me@laptop"), through: None });
    assert_eq!(known(), [("me@laptop".to_string(), None)]);
    session.welcome(Hello { peer: Peer::this(), caller: Caller::named("me@laptop"), through: Some("me@workpc".into()) });
    assert_eq!(known(), [("me@laptop".to_string(), Some("me@workpc".to_string()))], "the last thing it said of itself counts");
    session.leave();
    assert!(known().is_empty());
}

#[test]
fn a_project_made_from_a_form_is_made_and_changed_there() {
    let dir = std::env::temp_dir().join(format!("code-code-host-form-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = paths::canonical(&dir).unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotePlugin(dir.clone()))], Vec::new()));
    let (out, client) = smol::channel::unbounded();
    let mut session = Session::new(ide.downgrade(), out, Rc::new(NoTools), Hosts::default());

    let Ok(Response::Project(made)) = session.create_project("note", &note("first")) else {
        panic!("the note was not made");
    };
    assert_eq!(made.kind, "note");
    assert_eq!(ide.read().active(), None, "making a project for a client showed it there");
    let Ok(Response::Form(form)) = session.edit_form(&made.path) else {
        panic!("the note's form was not given");
    };
    assert_eq!(form.fields[0].value, "first");

    let Ok(Response::Attached { workspace, .. }) = session.attach(made.path.clone()) else {
        panic!("the note was not attached");
    };
    session.edit_project(&made.path, &note("second")).unwrap();
    let heard: Vec<ServerMessage> = std::iter::from_fn(|| client.try_recv().ok()).filter_map(|message| code_code_remote_protocol::decode(message).ok()).collect();
    assert!(
        heard.iter().any(|message| matches!(message, ServerMessage::Closed { workspace: closed, for_good: false } if *closed == workspace)),
        "the client was not told its workspace of the note closed"
    );
    assert!(ide.read().projects().iter().any(|project| project.path() == made.path), "the changed note left the list");
    let Ok(Response::Form(form)) = session.edit_form(&made.path) else {
        panic!("the changed note's form was not given");
    };
    assert_eq!(form.fields[0].value, "second");
    let _ = std::fs::remove_dir_all(&dir);
}
