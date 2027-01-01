use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use code_code_core::Ide;
use code_code_core::events::{Event, Events, FrontendId};
use code_code_core::ide::{ThreadBinding, ThreadCheckout};
use code_code_core::paths;
use code_code_core::plugin::fixture::{self, NotebookPlugin};
use code_code_core::plugin::remote::{AgentTools, Caller, Connection, ThreadTarget};
use code_code_core::plugin::{Plugins, Provisioning};
use code_code_core::runtime::{self, Model};
use code_code_core::workspace::{Command, Reply, WorkspaceState as _};
use code_code_remote_protocol::{self as protocol, Peer, ServerMessage, Welcome, calls};
use serde_json::{Value, json};
use smol::channel::{Receiver, unbounded};

use super::Host;
use crate::RemoteCodeCodePlugin;
use crate::connect::Ending;
use crate::replica::{CopyOf, Replica};
use crate::server::{Threads, own_notebook, session_in_process};
use crate::transport::{Incoming, Transport};

/// The code-code that connects to the machine there.
fn here() -> Caller {
    Caller::named("me@here")
}

/// A notebook project open on the machine there, whose threads `t1` and `t2` share
/// its own workspace.
pub(super) struct There {
    pub(super) dir: PathBuf,
    pub(super) ide: Model<Ide>,
}

impl There {
    pub(super) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("code-code-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = paths::canonical(&dir).unwrap();
        std::fs::write(dir.join(fixture::MARKER), "").unwrap();
        let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], vec![Box::new(RemoteCodeCodePlugin::default())]));
        ide.update(|ide| ide.open_project(dir.clone())).unwrap();
        Self { dir, ide }
    }

    /// The threads of the project's chat, as the chat's host there keeps them.
    pub(super) fn tools(&self) -> Rc<dyn AgentTools> {
        let shared = |thread: &str| ThreadBinding { provisioning: Provisioning::ReuseOriginal, ..own_notebook(thread, &self.dir) };
        Rc::new(Threads(vec![shared("t1"), shared("t2")]))
    }

    /// A connection to a session of the machine there, in this process.
    fn connected(&self) -> Rc<Host> {
        self.connected_with(self.tools())
    }

    fn connected_with(&self, tools: Rc<dyn AgentTools>) -> Rc<Host> {
        self.connected_as("box", tools, Events::default())
    }

    /// The connection, to what is called `machine` here, of an engine whose events are `events`.
    pub(super) fn connected_as(&self, machine: &str, tools: Rc<dyn AgentTools>, events: Events) -> Rc<Host> {
        self.connected_by(&here(), machine, tools, events)
    }

    /// [`Self::connected_as`], of the code-code `own`.
    pub(super) fn connected_by(&self, own: &Caller, machine: &str, tools: Rc<dyn AgentTools>, events: Events) -> Rc<Host> {
        let (to_session, from_session) = session_in_process(&self.ide, tools);
        let _ = to_session.try_send(protocol::hello(own));
        let (out, outgoing) = unbounded::<Value>();
        let (to_host, incoming) = unbounded::<Incoming>();
        runtime::spawn(async move {
            while let Ok(message) = outgoing.recv().await {
                if to_session.send(message).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        runtime::spawn(async move {
            while let Ok(message) = from_session.recv().await {
                if to_host.send(Incoming::Message(message)).await.is_err() {
                    break;
                }
            }
        })
        .detach();
        Host::start_with(own, machine, out, incoming, Transport::InProcess, events)
    }

    /// A copy here of the workspace thread `thread` works in there, at `revision`.
    fn copy_of(&self, thread: &str, revision: u64) -> Model<Replica> {
        Model::new(Replica::new("box", self.dir.clone(), CopyOf::Thread(Some(ThreadTarget { thread: thread.into(), revision }))))
    }

    /// Change a file of the project there, unsaved.
    fn edit(&self, name: &str) -> PathBuf {
        let file = self.dir.join(name);
        std::fs::write(&file, "saved").unwrap();
        let workspace = self.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
        workspace.update(|w| w.write_file(&file, "unsaved".into(), false, FrontendId::next())).unwrap();
        file
    }
}

impl Drop for There {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Whether `copy` shows the document at `path`, once the machine sent it, waiting
/// a while for it.
fn shows(copy: &Model<Replica>, path: &Path) -> bool {
    runtime::block_on(async {
        for _ in 0..100 {
            if copy.read().docs().iter().any(|doc| doc.path == path) {
                return true;
            }
            runtime::sleep(Duration::from_millis(10)).await;
        }
        false
    })
}

#[test]
fn slow_file_and_terminal_opens_show_the_wait_until_the_last_answer() {
    use code_code_core::events::WorkspaceId;
    use code_code_remote_protocol::{Response, WorkspaceData};

    let (out, outgoing) = unbounded();
    let (_to_host, incoming) = unbounded();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    let copy = Model::new(Replica::new("box", "app".into(), CopyOf::Project));
    copy.update(|copy| {
        copy.reconnect(host.clone());
        copy.attached(WorkspaceId::next(), Some(FrontendId::next()));
        copy.show_arrived();
    });
    let status = |message: &str| {
        let data = WorkspaceData { status: message.into(), ..WorkspaceData::default() };
        copy.update(|copy| copy.apply(data.update_from(&WorkspaceData::default(), &Default::default()))).unwrap();
    };
    status("Stopped");
    let events = host.events.subscribe();
    let quick_id = host.next_request.get();
    let quick = host.send(&copy, Command::NewTerminalTab);
    host.on_response(quick_id, Ok(Response::Reply(Reply::Done)));
    runtime::block_on(quick).unwrap();
    outgoing.try_recv().unwrap();

    let file_id = host.next_request.get();
    let file = host.send(&copy, Command::OpenFile { path: "lib.rs".into(), focus: false });
    let terminal_id = host.next_request.get();
    let terminal = host.send(&copy, Command::NewTerminalTab);
    assert_eq!(copy.read().status(), "Stopped");
    runtime::block_on(async {
        let both_delayed = async {
            events.recv().await.unwrap();
            events.recv().await.unwrap();
        };
        let timeout = async {
            runtime::sleep(super::attachments::WAITING_DELAY * 3).await;
            panic!("no waiting message");
        };
        smol::future::or(both_delayed, timeout).await;
    });
    assert_eq!(copy.read().status(), "Waiting for the remote workspace...");
    assert_eq!(outgoing.len(), 2, "a delayed command was sent again");
    host.on_response(terminal_id, Ok(Response::Reply(Reply::Done)));
    runtime::block_on(terminal).unwrap();
    status("Ready");
    assert_eq!(copy.read().status(), "Waiting for the remote workspace...");
    host.on_response(file_id, Ok(Response::Reply(Reply::Done)));
    runtime::block_on(file).unwrap();
    assert_eq!(copy.read().status(), "Ready");
}

#[test]
fn copies_attached_to_one_workspace_there_follow_it_until_the_last_lets_go() {
    let there = There::new("shared");
    let host = there.connected();
    let (one, two) = (there.copy_of("t1", 1), there.copy_of("t2", 1));
    runtime::block_on(host.attach(&one)).unwrap();
    runtime::block_on(host.attach(&two)).unwrap();
    assert_eq!(one.read().remote_id(), two.read().remote_id(), "the threads share the project's workspace there");

    let first = there.edit("first.txt");
    let open = |copy: &Model<Replica>, path: &Path| {
        runtime::block_on(host.send(copy, Command::OpenFile { path: path.into(), focus: false })).unwrap();
    };
    open(&one, &first);
    assert!(shows(&one, &first) && shows(&two, &first), "a copy missed a change");
    assert_eq!(two.read().docs()[0].text(), Some("unsaved"));
    host.detach(&one);
    assert!(runtime::block_on(host.send(&one, Command::SaveAll)).is_err());
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "saved");
    let second = there.edit("second.txt");
    open(&two, &second);
    assert!(shows(&two, &second), "letting go of one copy stopped the other");
    assert!(!shows(&one, &second), "a copy let go of still followed");
}

#[test]
fn tabs_are_private_and_closing_requires_no_server_turn() {
    use code_code_core::workspace::Unsaved;

    let there = There::new("private");
    let (a, b) = (there.connected(), there.connected());
    let (one, two) = (there.copy_of("t1", 1), there.copy_of("t2", 1));
    runtime::block_on(a.attach(&one)).unwrap();
    runtime::block_on(b.attach(&two)).unwrap();
    let host = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
    let path = there.dir.join("buffer.txt");
    std::fs::write(&path, "original").unwrap();
    let open = Command::OpenFile { path: path.clone(), focus: true };
    runtime::block_on(a.send(&one, open.clone())).unwrap();
    runtime::block_on(b.send(&two, Command::SetStatus { status: "barrier".into() })).unwrap();
    assert!(host.read().docs().is_empty() && two.read().docs().is_empty());
    runtime::block_on(b.send(&two, open)).unwrap();
    let id = one.read().docs()[0].id();
    assert_eq!(two.read().docs()[0].id(), id);
    let closing = a.send(&one, Command::CloseDocument { id, unsaved: Unsaved::Keep });
    assert!(one.read().docs().is_empty(), "close waited for the server");
    assert!(two.read().document(id).is_some());
    runtime::block_on(closing).unwrap();
    runtime::block_on(b.send(&two, Command::SetDocumentText { id, text: "shared".into() })).unwrap();
    assert_eq!(host.read().file_text(&path).unwrap(), ("shared".into(), true));
    assert!(one.read().docs().is_empty());
    assert!(host.read().docs().is_empty());
}

#[test]
fn a_concurrent_edit_restores_a_locally_closed_tab_without_losing_text() {
    use code_code_core::events::FrontendId;
    use code_code_core::workspace::Unsaved;

    let there = There::new("tab-conflict");
    let host = there.connected();
    let copy = there.copy_of("t1", 1);
    runtime::block_on(host.attach(&copy)).unwrap();
    let path = there.dir.join("file.txt");
    std::fs::write(&path, "original").unwrap();
    runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
    let id = copy.read().docs()[0].id();
    let server = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
    server.update(|w| w.set_document_text(id, "changed elsewhere".into(), FrontendId::next()));
    let close = host.send(&copy, Command::CloseDocument { id, unsaved: Unsaved::Keep });
    assert!(copy.read().docs().is_empty());
    assert!(runtime::block_on(close).is_err());
    assert_eq!(copy.read().document(id).unwrap().text(), Some("changed elsewhere"));
    let version = copy.read().document(id).unwrap().changes().version();
    let close = host.send(&copy, Command::CloseDocument { id, unsaved: Unsaved::Discard { version } });
    assert!(copy.read().docs().is_empty());
    runtime::block_on(close).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
}

#[test]
fn rapid_tab_changes_keep_their_targets_and_restore_only_surviving_files() {
    use code_code_core::workspace::Unsaved;

    let there = There::new("rapid-tabs");
    let host = there.connected();
    let copy = there.copy_of("t1", 1);
    runtime::block_on(host.attach(&copy)).unwrap();
    let paths = ["a.txt", "b.txt", "c.txt"].map(|file| there.dir.join(file));
    for path in &paths {
        std::fs::write(path, "original").unwrap();
        runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
    }
    let [a, b, c] = std::array::from_fn(|ix| copy.read().docs()[ix].id());
    let moving = host.send(&copy, Command::MoveDocument { from: 2, to: 0 });
    let switching = host.send(&copy, Command::ActivateDocument { ix: 1, focus: true });
    assert_eq!(copy.read().docs().active().unwrap().id(), a);
    let first = host.send(&copy, Command::CloseDocument { id: a, unsaved: Unsaved::Keep });
    assert_eq!(copy.read().docs().active().unwrap().id(), b);
    let second = host.send(&copy, Command::CloseDocument { id: b, unsaved: Unsaved::Keep });
    assert_eq!(copy.read().docs().len(), 1);
    assert_eq!(copy.read().docs().active().unwrap().id(), c);
    for pending in [moving, switching, first, second] {
        runtime::block_on(pending).unwrap();
    }
    assert_eq!(copy.read().saved_tabs().paths, [paths[2].clone()]);
    host.detach(&copy);
    runtime::block_on(host.attach(&copy)).unwrap();
    runtime::block_on(host.send(&copy, Command::SetStatus { status: "barrier".into() })).unwrap();
    assert_eq!(copy.read().docs().len(), 1);
    assert_eq!(copy.read().docs().active().unwrap().path, paths[2]);
}

#[test]
fn two_clients_edit_different_checkouts_of_one_project() {
    let there = There::new("checkouts");
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git").current_dir(&there.dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(there.dir.join("note.txt"), "original").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    let checkout = |name: &str| {
        git(&["worktree", "add", "-q", "-b", name, name]);
        let worktree = there.dir.join(name);
        ThreadBinding {
            provisioning: Provisioning::MappedCheckout,
            choice: "worktree".into(),
            cwd: worktree.clone(),
            checkout: Some(ThreadCheckout { name: name.into(), worktree, branch: name.into(), base_branch: "main".into(), base_oid: String::new() }),
            ..own_notebook(name, &there.dir)
        }
    };
    let tools = Rc::new(Threads(vec![checkout("one"), checkout("two")]));
    let open = |name: &str| {
        let host = there.connected_with(tools.clone());
        let copy = there.copy_of(name, 1);
        runtime::block_on(host.attach(&copy)).unwrap();
        let path = there.dir.join(name).join("note.txt");
        runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
        assert!(shows(&copy, &path));
        (host, copy)
    };
    let clients = [open("one"), open("two")];
    assert_ne!(clients[0].1.read().remote_id(), clients[1].1.read().remote_id());
    for ((host, copy), name) in clients.iter().zip(["one", "two"]) {
        let id = copy.read().docs()[0].id();
        runtime::block_on(host.send(copy, Command::SetDocumentText { id, text: name.into() })).unwrap();
        runtime::block_on(host.send(copy, Command::SaveAll)).unwrap();
    }
    for name in ["one", "two"] {
        assert_eq!(std::fs::read_to_string(there.dir.join(name).join("note.txt")).unwrap(), name);
    }
    assert_eq!(std::fs::read_to_string(there.dir.join("note.txt")).unwrap(), "original");
    assert_eq!(there.ide.read().selected_thread(), None);
}

#[test]
fn a_thread_is_attached_only_where_it_works_as_the_copy_still_asks() {
    let there = There::new("moved");
    let host = there.connected();
    let moved = runtime::block_on(host.attach(&there.copy_of("t1", 2))).unwrap_err();
    assert!(format!("{moved:#}").contains("works elsewhere since"), "{moved:#}");

    let late = there.copy_of("t1", 1);
    let answer = host.request_attach(&late).unwrap();
    late.update(|copy| copy.retarget(None));
    runtime::block_on(Host::ask(answer)).unwrap();
    assert!(matches!(late.read().connection(), Connection::Offline(reason) if reason.contains("No thread")), "{:?}", late.read().connection());
    assert!(host.workspaces.borrow().is_empty(), "an answer for what the copy no longer asks was kept");
}

#[test]
fn a_late_attachment_cannot_replace_the_new_connection() {
    let there = There::new("reconnect");
    let (old, new) = (there.connected(), there.connected());
    let copy = there.copy_of("t1", 1);
    let late = old.request_attach(&copy).unwrap();
    old.detach(&copy);
    let connecting = new.attach(&copy);
    assert!(runtime::block_on(new.send(&copy, Command::SaveAll)).is_err());
    runtime::block_on(connecting).unwrap();
    runtime::block_on(Host::ask(late)).unwrap();
    assert!(old.workspaces.borrow().is_empty());
    assert!(Rc::ptr_eq(copy.read().host().unwrap(), &new));
    let path = there.edit("current.txt");
    runtime::block_on(new.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
    assert!(shows(&copy, &path));
    assert_eq!(copy.read().docs()[0].text(), Some("unsaved"));
}

/// A file of `there` open in a copy of its workspace over `host`, which holds it as "saved".
fn open_file(there: &There, host: &Rc<Host>) -> (Model<Replica>, PathBuf) {
    let copy = there.copy_of("t1", 1);
    let path = there.dir.join("notes.txt");
    std::fs::write(&path, "saved").unwrap();
    runtime::block_on(host.attach(&copy)).unwrap();
    runtime::block_on(host.send(&copy, Command::OpenFile { path: path.clone(), focus: true })).unwrap();
    (copy, path)
}

#[test]
fn a_lost_connection_is_made_again_with_the_files_and_the_text_typed_meanwhile() {
    let there = There::new("lost");
    let first = there.connected();
    let (copy, path) = open_file(&there, &first);
    let second = there.connected();
    let next = second.clone();
    runtime::spawn(super::keep_attached(copy.downgrade(), first.clone(), move || next.clone())).detach();
    runtime::block_on(async {
        while copy.read().remote_id().is_none() {
            runtime::sleep(Duration::from_millis(5)).await;
        }
    });
    let id = copy.read().docs()[0].id();
    first.end(Ending::because("the network went away"));
    assert!(copy.read().status().contains("Reconnecting to box: the network went away"), "{}", copy.read().status());
    copy.update(|copy| copy.offline_gesture(&mut Command::SetDocumentText { id, text: "typed offline".into() }));

    let server = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
    runtime::block_on(async {
        let arrives = async {
            while server.read().file_text(&path).unwrap() != ("typed offline".to_string(), true) {
                runtime::sleep(Duration::from_millis(5)).await;
            }
        };
        let late = async {
            runtime::sleep(Duration::from_secs(5)).await;
            panic!("the text typed offline never arrived: {:?}", server.read().file_text(&path));
        };
        smol::future::or(arrives, late).await;
    });
    assert_eq!(*copy.read().connection(), Connection::Online);
    assert!(Rc::ptr_eq(copy.read().host().unwrap(), &second));
    assert_eq!(copy.read().docs()[0].text(), Some("typed offline"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "saved", "it was saved without being asked to");
}

#[test]
fn text_typed_offline_gives_way_to_what_another_client_typed_and_the_user_is_told() {
    use code_code_core::events::Event;

    let there = There::new("conflict");
    let (first, second) = (there.connected(), there.connected());
    let (copy, path) = open_file(&there, &first);
    let id = copy.read().docs()[0].id();
    first.end(Ending::because("the network went away"));
    copy.update(|copy| copy.offline_gesture(&mut Command::SetDocumentText { id, text: "typed offline".into() }));
    let server = there.ide.update(|ide| ide.loaded_workspace(0)).unwrap();
    server.update(|w| w.set_document_text(id, "of another client".into(), FrontendId::next()));

    let events = second.events.subscribe();
    runtime::block_on(second.attach(&copy)).unwrap();
    assert_eq!(copy.read().docs()[0].text(), Some("of another client"));
    assert_eq!(server.read().file_text(&path).unwrap(), ("of another client".into(), true));
    let told = std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event, Event::Error { message, .. } if message.contains("was not kept")));
    assert!(told, "the text was dropped without a word");
}

#[test]
fn a_diff_and_a_file_shown_as_its_source_show_so_again_after_the_connection_was_lost() {
    use code_code_core::git::{Change, ChangeKind};
    use code_code_core::workspace::FileView;

    let there = There::new("views");
    let (first, second) = (there.connected(), there.connected());
    let (copy, path) = open_file(&there, &first);
    let readme = there.dir.join("README.md");
    std::fs::write(&readme, "# Title").unwrap();
    let send = |command| runtime::block_on(first.send(&copy, command)).unwrap();
    send(Command::OpenFile { path: readme.clone(), focus: true });
    let id = copy.read().docs().active().unwrap().id();
    send(Command::SetFileView { id, view: FileView::Source });
    let change = Change { path: path.clone(), rel: "notes.txt".into(), kind: ChangeKind::Modified, original: None, range: None };
    send(Command::OpenDiff { change, root: there.dir.clone() });
    first.end(Ending::because("the network went away"));

    runtime::block_on(second.attach(&copy)).unwrap();
    let copy = copy.read();
    assert!(copy.docs().active().is_some_and(|doc| doc.is_diff() && doc.path == path));
    assert_eq!(copy.docs().len(), 3);
    let shown = copy.docs().iter().find(|doc| doc.path == readme).and_then(|doc| doc.file_view());
    assert_eq!(shown, Some(FileView::Source));
}

#[test]
fn a_project_closed_there_is_not_opened_again_when_the_connection_ends() {
    let there = There::new("closed");
    let host = there.connected();
    let (copy, _) = open_file(&there, &host);
    let workspace = copy.read().remote_id().unwrap();
    host.on_message(ServerMessage::Closed { workspace, for_good: true });
    host.end(Ending::because("the network went away"));
    assert_eq!(copy.read().lost_in(), None);
}

#[test]
fn a_machine_says_how_busy_it_is_once_asked_and_until_the_connection_ends() {
    let there = There::new("load");
    let events = Events::default();
    let heard = events.subscribe();
    let host = there.connected_as("box", there.tools(), events);
    assert_eq!(host.load(), None);
    host.watch_load();
    let says = || {
        runtime::block_on(smol::future::or(
            async { while !matches!(heard.recv().await.unwrap(), Event::MachineLoadChanged) {} },
            async {
                runtime::sleep(Duration::from_secs(10)).await;
                panic!("the machine did not say how busy it is");
            },
        ));
    };
    says();
    assert!(!host.is_refreshing_load());
    host.refresh_load();
    says();
    assert!(host.is_refreshing_load());
    says();
    says();
    assert!(!host.is_refreshing_load(), "the refresh never ended");
    let load = host.load().unwrap();
    assert!(load.cpu_percent <= 100);
    assert!(load.memory.used_bytes > 0 && load.memory.used_bytes <= load.memory.total_bytes, "{load:?}");
    host.end(Ending::because("the network went away"));
    assert_eq!(host.load(), None);
}

#[test]
fn a_machine_too_old_to_say_how_busy_it_is_is_not_asked() {
    let (out, outgoing) = unbounded();
    let (_to_host, incoming) = unbounded();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    let peer = Peer { protocol: Some(protocol::MACHINE_LOAD - 1), ..Peer::this() };
    let welcome: Welcome = serde_json::from_value(json!({ "version": peer.version, "protocol": peer.protocol, "frontend": FrontendId::next() })).unwrap();
    host.on_message(ServerMessage::Welcome(welcome));
    host.watch_load();
    runtime::block_on(runtime::sleep(Duration::from_millis(50)));
    assert!(outgoing.is_empty());
    assert!(!host.has_ended());
}

#[test]
fn losing_the_writer_fails_pending_calls_even_if_the_reader_stays_open() {
    let (out, outgoing) = unbounded();
    let (_to_host, incoming) = unbounded();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    let first = host.request(protocol::Request::WatchProjects);
    drop(outgoing);
    let second = host.request(protocol::Request::WatchMachines);
    assert!(first.try_recv().unwrap().is_err());
    assert!(second.try_recv().unwrap().is_err());
    assert!(host.pending.borrow().is_empty());
    assert!(host.has_ended());
}

#[test]
fn cancelled_openers_release_late_chat_and_tunnel_routes() {
    let (out, outgoing) = unbounded();
    let (_to_host, incoming) = unbounded();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    runtime::block_on(async {
        let close = async {
            let mut opening = Box::pin(host.open_chat());
            assert!(smol::future::poll_once(&mut opening).await.is_none());
            let request = outgoing.recv().await.unwrap();
            drop(opening);
            host.on_response(protocol::request_id(&request).unwrap(), Ok(protocol::Response::Chat { chat: 7 }));
            assert_eq!(outgoing.recv().await.unwrap(), protocol::close_chat(7));
            assert!(host.chats.borrow().is_empty());

            let nested = Host::connect_through(&host, "box/child", "child", Events::default());
            let request = outgoing.recv().await.unwrap();
            drop(nested);
            host.on_response(protocol::request_id(&request).unwrap(), Ok(protocol::Response::Tunnel { tunnel: 8 }));
            assert_eq!(outgoing.recv().await.unwrap(), protocol::close_tunnel(8));
            assert!(host.tunnels.borrow().is_empty());
        };
        let timeout = async {
            runtime::sleep(Duration::from_secs(2)).await;
            panic!("the remote route was never released");
        };
        smol::future::or(close, timeout).await;
    });
}

/// What `ssh` asks there to reach a machine added there is asked here, as for a machine
/// added here, and a password not given is not asked for again by itself.
#[test]
fn what_ssh_asks_on_the_machine_in_between_is_asked_here() {
    let (out, outgoing) = unbounded();
    let (_to_host, incoming) = unbounded();
    let events = Events::default();
    let asked = events.subscribe();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, events.clone());
    let nested = Host::connect_through(&host, "box/child", "child", events);
    let ask = || async {
        host.on_message(ServerMessage::TunnelAsks { tunnel: 8, prompt: "me@child's password: ".into(), secret: true });
        let Ok(Event::Ask(question)) = asked.recv().await else {
            panic!("nothing was asked");
        };
        question
    };
    runtime::block_on(async {
        let request = outgoing.recv().await.unwrap();
        host.on_response(protocol::request_id(&request).unwrap(), Ok(protocol::Response::Tunnel { tunnel: 8 }));

        let question = ask().await;
        assert_eq!((question.title.as_str(), question.secret), ("ssh box/child", true));
        question.answer(Some("hunter2".into()));
        assert_eq!(next_answer(&outgoing).await, protocol::answer_tunnel(8, Some("hunter2".into())));

        ask().await.answer(None);
        assert_eq!(next_answer(&outgoing).await, protocol::answer_tunnel(8, None));
        assert!(!nested.was_declined());
        host.on_message(ServerMessage::TunnelEnded { tunnel: 8, reason: "Permission denied".into(), program_missing: false });
        while !nested.has_ended() {
            runtime::sleep(Duration::from_millis(1)).await;
        }
        assert!(nested.was_declined());
    });
}

/// An older code-code there still says what its terminals copy.
#[test]
fn another_machine_puts_nothing_on_the_clipboard_here() {
    let copied_by = |transport| {
        let (out, _outgoing) = unbounded();
        let (_to_host, incoming) = unbounded();
        let events = Events::default();
        let heard = events.subscribe();
        let host = Host::start_with(&here(), "box", out, incoming, transport, events);
        host.on_message(ServerMessage::CopyToClipboard("copied".into()));
        std::iter::from_fn(|| heard.try_recv().ok()).any(|event| matches!(event, Event::CopyToClipboard(_)))
    };
    assert!(copied_by(Transport::Local));
    assert!(!copied_by(Transport::InProcess));
}

/// What goes to the machine next, besides what goes through its tunnels.
async fn next_answer(outgoing: &Receiver<Value>) -> Value {
    loop {
        let message = outgoing.recv().await.unwrap();
        if message.get("Tunnel").is_none() {
            return message;
        }
    }
}

#[test]
fn a_silent_online_transport_is_retired_when_opening_a_chat_times_out() {
    let (out, _outgoing) = unbounded::<Value>();
    let (_to_host, incoming) = unbounded::<Incoming>();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    host.on_message(ServerMessage::Welcome(welcome(Peer::this())));
    let answer = host.request(protocol::Request::OpenChat);
    let error = runtime::block_on(host.ask_within(answer, Duration::from_millis(5))).unwrap_err();
    assert!(error.to_string().contains("stopped answering"), "{error:#}");
    assert!(matches!(host.connection(), Connection::Offline(_)));
    assert!(host.pending.borrow().is_empty());
}

#[test]
fn the_time_to_answer_starts_once_the_machine_is_connected() {
    let (out, outgoing) = unbounded::<Value>();
    let (_to_host, incoming) = unbounded::<Incoming>();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    let answer = host.request(protocol::Request::OpenChat);
    let request = protocol::request_id(&outgoing.try_recv().unwrap()).unwrap();
    let slow_machine = async {
        runtime::sleep(Duration::from_millis(1200)).await;
        host.on_message(ServerMessage::Welcome(welcome(Peer::this())));
        runtime::sleep(Duration::from_millis(600)).await;
        host.on_response(request, Ok(protocol::Response::Chat { chat: 7 }));
    };
    let (answered, ()) = runtime::block_on(smol::future::zip(host.ask_within(answer, Duration::from_millis(1500)), slow_machine));
    assert!(matches!(answered.unwrap(), protocol::Response::Chat { chat: 7 }));
    assert_eq!(host.connection(), Connection::Online);
}

#[test]
fn a_lost_transport_detaches_the_chat_even_without_an_end_message() {
    let (out, outgoing) = unbounded::<Value>();
    let (to_host, incoming) = unbounded::<Incoming>();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    runtime::block_on(async {
        let accept = async {
            let message = outgoing.recv().await.unwrap();
            let id = protocol::request_id(&message).unwrap();
            let reply = ServerMessage::Response { id, result: Ok(protocol::Response::Chat { chat: 7 }) };
            to_host.try_send(Incoming::Message(protocol::encode(&reply).unwrap())).unwrap();
        };
        let (link, ()) = smol::future::zip(host.open_chat(), accept).await;
        let link = link.unwrap();
        drop(to_host);
        let closed = async { link.receive.recv().await.is_err() };
        let late = async {
            runtime::sleep(Duration::from_secs(1)).await;
            false
        };
        assert!(smol::future::or(closed, late).await);
        assert!(matches!(host.connection(), Connection::Offline(_)));
        assert!(host.chats.borrow().is_empty());
    });
}

#[test]
fn an_older_code_code_is_asked_nothing_of_a_threads_workspace() {
    let there = There::new("older");
    let (out, outgoing) = unbounded::<Value>();
    let (to_host, incoming) = unbounded::<Incoming>();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    let welcome = ServerMessage::Welcome(welcome(Peer { version: "0.0.25".into(), protocol: Some(1) }));
    to_host.try_send(Incoming::Message(serde_json::to_value(welcome).unwrap())).unwrap();

    let refused = runtime::block_on(host.attach(&there.copy_of("t1", 1))).unwrap_err();
    assert!(format!("{refused:#}").contains("too old"), "{refused:#}");
    assert!(nothing_sent(&outgoing), "the older code-code was asked");
}

#[test]
fn an_answer_that_cannot_be_read_fails_its_request_only() {
    let (out, outgoing) = unbounded::<Value>();
    let (to_host, incoming) = unbounded::<Incoming>();
    let host = Host::start_with(&here(), "box", out, incoming, Transport::InProcess, Events::default());
    runtime::block_on(async {
        let answers = async {
            let asked = protocol::request_id(&outgoing.recv().await.unwrap()).unwrap();
            let unknown = json!({ "Response": { "id": asked, "result": { "Ok": "SaidByALaterVersion" } } });
            to_host.try_send(Incoming::Message(unknown)).unwrap();
            let asked = protocol::request_id(&outgoing.recv().await.unwrap()).unwrap();
            let done = ServerMessage::Response { id: asked, result: Ok(protocol::Response::Reply(Reply::Done)) };
            to_host.try_send(Incoming::Message(protocol::encode(&done).unwrap())).unwrap();
        };
        let asks = async {
            assert!(host.call(calls::close_project("a".into(), false)).await.is_err());
            assert!(!host.has_ended(), "one unreadable answer ended the connection");
            host.call(calls::close_project("b".into(), false)).await.unwrap();
        };
        smol::future::zip(answers, asks).await;
    });
}

/// What a code-code of `peer` says of itself first.
fn welcome(peer: Peer) -> Welcome {
    Welcome { peer, frontend: FrontendId::next(), computer: String::new(), home: None, openings: Vec::new(), forms: Vec::new(), looks: Vec::new(), mcp_port: None, ends_with_uis: false }
}

/// Whether nothing was sent through `outgoing`.
fn nothing_sent(outgoing: &Receiver<Value>) -> bool {
    outgoing.try_recv().is_err()
}
