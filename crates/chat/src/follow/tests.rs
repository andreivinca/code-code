//! Threads of a chat host inside the test, whose agent does at once what each message says,
//! followed by the engine as an agent's messages have them.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_chat_host::{Host, HostOptions};
use bytes::Bytes;
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::ide::{Attended, What};
use code_code_core::plugin::Plugins;
use code_code_core::runtime::{self, Model};
use code_code_core::state::FollowedThread;
#[cfg(unix)]
use code_code_core::workspace::Workspace;
use futures::{SinkExt as _, StreamExt as _};
use loft_config::Paths;
use loft_harness::{Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionHandle};
use loft_protocol::{DecisionKind, HarnessId, ItemBody, ItemStatus, Request, RequestKind, ThreadActivity, ThreadId, TurnStatus};
use serde_json::{Value, json};
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use super::{Attention, follow, heard};
use crate::control::Settings;
use crate::runtime::{handle, run};
use crate::standing::FROM_CODE_CODE;
use crate::threads::{self, Chat, DEFAULT_AGENT, Message, NewThread, Start, Thread, connect};

/// How long the host and the watch may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// Longer than a thread that changed takes to be looked at.
const A_WHILE: Duration = Duration::from_millis(1500);

/// The bytes a connection to the host holds on its way, each way.
const BUFFER: usize = 64 * 1024;

/// Titles and suggested messages are written by the agent's own program, which would run
/// on the account of whoever runs the tests.
const HOST_SETTINGS: &str = "[titles]\ngenerate = false\n\n[threads]\nsuggest_next = false\n";

/// The message the agent works on until it is stopped.
pub(crate) const HANG: &str = "hang";
/// The message the agent asks for an approval for, then ends its turn.
const ASK: &str = "ask";
/// The message whose turn fails.
const FAIL: &str = "fail";

/// An agent that does what each message says, and answers any other at once.
struct Agent;

impl Harness for Agent {
    fn id(&self) -> HarnessId {
        HarnessId(DEFAULT_AGENT.to_owned())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { client_session_id: true, ..Capabilities::default() }
    }

    fn open_session(&self, config: SessionConfig) -> anyhow::Result<SessionHandle> {
        let (handle, mut ends) = SessionHandle::pair();
        let session = config.resume.or(config.new_session_id).unwrap_or_else(|| "session".to_owned());
        tokio::spawn(async move {
            ends.emit(HarnessEvent::SessionReady { native_session_id: session, model: None, slash_commands: Vec::new(), models: Vec::new() });
            let ended = |status, error: Option<&str>| HarnessEvent::TurnCompleted { status, usage: None, error: error.map(str::to_owned) };
            let mut turn = 0;
            while let Some(command) = ends.commands.recv().await {
                match command {
                    SessionCommand::StartTurn(input) => {
                        turn += 1;
                        match input.text.as_str() {
                            HANG => {}
                            FAIL => ends.emit(ended(TurnStatus::Failed, Some("no credit"))),
                            ASK => ends.emit(HarnessEvent::RequestOpened {
                                native_id: format!("{turn}-ask"),
                                kind: RequestKind::ToolApproval,
                                title: "Run it?".to_owned(),
                                detail: json!({ "command": "make" }),
                                options: vec![DecisionKind::AllowOnce, DecisionKind::Deny],
                                related_item: None,
                            }),
                            text => {
                                let body = ItemBody::AssistantMessage { text: format!("Did {text}") };
                                ends.emit(HarnessEvent::ItemStarted { native_id: format!("{turn}-answer"), body, parent: None });
                                ends.emit(HarnessEvent::ItemCompleted { native_id: format!("{turn}-answer"), body: None, tool_result: None, status: ItemStatus::Completed });
                                ends.emit(ended(TurnStatus::Completed, None));
                            }
                        }
                    }
                    SessionCommand::Respond { .. } => ends.emit(ended(TurnStatus::Completed, None)),
                    SessionCommand::Interrupt => ends.emit(ended(TurnStatus::Interrupted, None)),
                    SessionCommand::Shutdown => break,
                    _ => {}
                }
            }
            ends.emit(HarnessEvent::Exited { code: Some(0), stderr_tail: String::new() });
        });
        Ok(handle)
    }
}

/// A connection to `host`, inside this process, as the engine takes one.
fn link_to(host: &Arc<Host>) -> anyhow::Result<ChatLink> {
    let runtime = handle();
    let _entered = runtime.enter();
    let (ours, theirs) = tokio::io::duplex(BUFFER);
    host.serve(theirs);
    let (link, ChatLink { send: to_client, receive: from_client }) = ChatLink::pair();
    let (read, write) = tokio::io::split(ours);
    runtime.spawn(async move {
        let mut frames = FramedRead::new(read, LengthDelimitedCodec::new());
        while let Some(Ok(frame)) = frames.next().await {
            if to_client.send(String::from_utf8_lossy(&frame).into_owned()).await.is_err() {
                break;
            }
        }
    });
    runtime.spawn(async move {
        let mut frames = FramedWrite::new(write, LengthDelimitedCodec::new());
        while let Ok(text) = from_client.recv().await {
            if frames.send(Bytes::from(text)).await.is_err() {
                break;
            }
        }
    });
    Ok(link)
}

/// An engine whose chat host runs inside the test.
pub(crate) struct Fixture {
    pub(crate) ide: Model<Ide>,
    chat: Chat,
    /// The folder holding the host's state and the threads' work, removed with the fixture.
    _home: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let host = {
            let _entered = handle().enter();
            let paths = Paths::new(home.path().join(".agent-chat"));
            paths.ensure_dirs().unwrap();
            std::fs::write(paths.config_file(), HOST_SETTINGS).unwrap();
            Arc::new(Host::open(HostOptions { paths, harnesses: vec![Arc::new(Agent)], capture_login_env: false, mcp_servers: Vec::new() }).unwrap())
        };
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        ide.update(|ide| ide.reach_chat_here(move || link_to(&host)));
        Self { ide, chat: Chat { dir: work.to_string_lossy().into_owned(), owner: None, elsewhere: Vec::new() }, _home: home }
    }

    /// The workspace of a project in the threads' folder.
    #[cfg(unix)]
    pub(crate) fn project(&self) -> Model<Workspace> {
        let opened = self.ide.update(|ide| ide.open_project(self.chat.dir.clone().into())).unwrap();
        self.ide.read().projects()[opened.index].workspace().unwrap().clone()
    }

    async fn link(&self) -> ChatLink {
        let opening = self.ide.read().open_chat(None);
        opening.await.unwrap()
    }

    pub(crate) async fn request(&self, request: Request) {
        let link = self.link().await;
        run(async move { Ok(connect(link).await?.request(request).await?) }).await.unwrap();
    }

    /// Send `text` to `thread`.
    async fn send(&self, thread: Thread, text: &str) -> Value {
        let message = Message { text: text.to_string(), attachments: Vec::new(), steer: false };
        threads::send(self.link().await, self.chat.clone(), thread, message, Settings::default()).await.unwrap()
    }

    /// A new thread working on `text`, started by the agent of `by`, if any, which follows it.
    pub(crate) async fn start(&self, text: &str, by: Option<&str>) -> String {
        let start = Start { agent: DEFAULT_AGENT.to_string(), new: NewThread::Lead, permission_mode: None, started_by: by.map(str::to_string) };
        let sent = self.send(Thread::New(start), text).await;
        self.followed(&sent, by);
        sent["thread_id"].as_str().unwrap().to_string()
    }

    /// Have `by` follow the thread `sent` says a message went to.
    fn followed(&self, sent: &Value, by: Option<&str>) {
        let Some(by) = by else {
            return;
        };
        let text = |key: &str| sent[key].as_str().map(str::to_string);
        let followed = FollowedThread {
            by: by.to_string(),
            machine: None,
            thread: text("thread_id").unwrap(),
            started: sent["started"] == true,
            after_turn: text("after_turn"),
            told: Vec::new(),
        };
        follow(&self.ide, followed);
    }

    pub(crate) async fn read(&self, thread: &str) -> Value {
        let transcript = Some(loft_protocol::ReadDetail::Summary);
        threads::read(self.link().await, self.chat.clone(), Some(thread.to_string()), transcript).await.unwrap()
    }

    /// Wait until `thread` reads as `wanted`, which `what` says.
    pub(crate) async fn until(&self, what: &str, thread: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let outcome = self.read(thread).await;
            if wanted(&outcome) {
                return outcome;
            }
            assert!(Instant::now() < deadline, "{what}: not in time: {outcome:#}");
            runtime::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until `thread` rests after its turn `turns`.
    pub(crate) async fn rests_after(&self, thread: &str, turns: u64) -> Value {
        self.until(&format!("turn {turns} ended"), thread, |outcome| outcome["turns"] == turns && outcome["last_turn"]["status"] != "running").await
    }

    fn follows(&self) -> usize {
        self.ide.read().followed_threads().len()
    }
}

pub(crate) fn play<F: Future<Output = ()>>(play: impl FnOnce(Fixture) -> F) {
    runtime::block_on(play(Fixture::new()));
}

pub(crate) fn said(outcome: &Value) -> &str {
    outcome["transcript"].as_str().unwrap()
}

#[test]
fn an_agent_is_woken_once_when_the_work_it_sent_is_done() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        let child = fixture.start("the work", Some(&lead)).await;
        let woken = fixture.rests_after(&lead, 2).await;
        assert!(said(&woken).contains(FROM_CODE_CODE) && said(&woken).contains(&child) && said(&woken).contains("Did the work"), "{woken:#}");
        assert_eq!(fixture.follows(), 0);
        assert_eq!(woken["spawned"][0]["thread_id"], child.as_str());

        let sent = fixture.send(Thread::Id(child.clone()), "more").await;
        assert!(sent["started"] == false && sent["after_turn"].is_string(), "{sent}");
        fixture.followed(&sent, Some(&lead));
        let woken = fixture.rests_after(&lead, 3).await;
        assert!(said(&woken).contains("Did more"), "{woken:#}");
        runtime::sleep(A_WHILE).await;
        assert_eq!(fixture.read(&lead).await["turns"], 3);
    });
}

#[test]
fn a_thread_says_what_it_waits_for_until_its_agent_is_woken() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        let child = fixture.start(HANG, Some(&lead)).await;
        let waits_for = |titles: Value| move |outcome: &Value| outcome["waits_for_threads"] == titles;
        fixture.until("the lead waits", &lead, waits_for(json!([HANG]))).await;
        let listed = threads::list(fixture.link().await, fixture.chat.clone()).await.unwrap();
        let of_lead = listed.as_array().unwrap().iter().find(|thread| thread["thread_id"] == lead.as_str()).unwrap();
        assert_eq!(of_lead["waits_for_threads"], json!([HANG]));

        fixture.request(Request::Interrupt { thread_id: ThreadId(child), send_held: false }).await;
        fixture.rests_after(&lead, 2).await;
        fixture.until("it waits no more", &lead, waits_for(json!([]))).await;
    });
}

#[test]
fn an_agent_is_told_of_a_failure_and_of_a_stop_by_the_user() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.start(FAIL, Some(&lead)).await;
        let woken = fixture.rests_after(&lead, 2).await;
        assert!(said(&woken).contains("failed: no credit"), "{woken:#}");
        let child = fixture.start(HANG, Some(&lead)).await;
        fixture.request(Request::Interrupt { thread_id: ThreadId(child), send_held: false }).await;
        let woken = fixture.rests_after(&lead, 3).await;
        assert!(said(&woken).contains("was stopped before it was done"), "{woken:#}");
        assert_eq!(fixture.follows(), 0);
    });
}

#[test]
fn an_agent_is_told_what_is_asked_and_then_how_it_ended() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        let child = fixture.start(ASK, Some(&lead)).await;
        let woken = fixture.rests_after(&lead, 2).await;
        assert!(said(&woken).contains("Run it?") && said(&woken).contains("make"), "{woken:#}");
        runtime::sleep(A_WHILE).await;
        assert_eq!(fixture.read(&lead).await["turns"], 2, "told once of the same question");
        assert_eq!(fixture.follows(), 1);

        let request_id = fixture.read(&child).await["open_requests"][0]["request_id"].as_str().unwrap().to_string();
        crate::control::respond(fixture.link().await, fixture.chat.clone(), Some(child), request_id, DecisionKind::AllowOnce, None).await.unwrap();
        let woken = fixture.rests_after(&lead, 3).await;
        assert!(said(&woken).contains("ended its turn"), "{woken:#}");
        assert_eq!(fixture.follows(), 0);
    });
}

#[test]
fn an_agent_waiting_or_done_reading_is_not_told_again() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        let child = fixture.start(HANG, Some(&lead)).await;
        let attention = Attention::new(&fixture.ide, Attended { by: lead.clone(), machine: None, thread: child.clone() });
        fixture.request(Request::Interrupt { thread_id: ThreadId(child.clone()), send_held: false }).await;
        let outcome = fixture.rests_after(&child, 1).await;
        runtime::sleep(A_WHILE).await;
        assert_eq!(fixture.read(&lead).await["turns"], 1, "its own wait answers it");
        heard(&fixture.ide, &lead, None, &outcome);
        drop(attention);
        assert_eq!(fixture.follows(), 0);
        runtime::sleep(A_WHILE).await;
        assert_eq!(fixture.read(&lead).await["turns"], 1);

        let child = fixture.start(HANG, Some(&lead)).await;
        let attention = Attention::new(&fixture.ide, Attended { by: lead.clone(), machine: None, thread: child.clone() });
        fixture.request(Request::Interrupt { thread_id: ThreadId(child.clone()), send_held: false }).await;
        fixture.rests_after(&child, 1).await;
        runtime::sleep(A_WHILE).await;
        drop(attention);
        fixture.rests_after(&lead, 2).await;
    });
}

#[test]
fn work_is_done_once_the_threads_started_for_it_are() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        let child = fixture.start("hello", None).await;
        fixture.rests_after(&child, 1).await;
        let grandchild = fixture.start(HANG, Some(&child)).await;
        let sent = fixture.send(Thread::Id(child.clone()), "the work").await;
        fixture.followed(&sent, Some(&lead));
        fixture.rests_after(&child, 2).await;
        runtime::sleep(A_WHILE).await;
        assert_eq!(fixture.read(&lead).await["turns"], 1, "the child waits for its own thread");

        fixture.request(Request::Interrupt { thread_id: ThreadId(grandchild), send_held: false }).await;
        let woken = fixture.rests_after(&child, 3).await;
        assert!(said(&woken).contains("was stopped"), "{woken:#}");
        fixture.rests_after(&lead, 2).await;
        assert_eq!(fixture.follows(), 0);
    });
}

#[test]
fn a_stopped_agent_is_left_alone_and_so_is_a_closed_one() {
    play(|fixture| async move {
        let lead = fixture.start(HANG, None).await;
        let child = fixture.start(HANG, Some(&lead)).await;
        fixture.request(Request::Interrupt { thread_id: ThreadId(lead.clone()), send_held: false }).await;
        fixture.rests_after(&child, 1).await;
        runtime::sleep(A_WHILE).await;
        assert_eq!((fixture.follows(), fixture.read(&lead).await["turns"].as_u64()), (0, Some(1)));

        let closed = fixture.start("hello", None).await;
        fixture.rests_after(&closed, 1).await;
        let child = fixture.start(HANG, Some(&closed)).await;
        fixture.request(Request::SetThreadActive { thread_id: ThreadId(closed.clone()), activity: ThreadActivity::Close, stop: true }).await;
        fixture.rests_after(&child, 1).await;
        runtime::sleep(A_WHILE).await;
        assert_eq!((fixture.follows(), fixture.read(&closed).await["turns"].as_u64()), (0, Some(1)));
    });
}

#[test]
fn an_agent_closed_with_the_threads_it_started_is_not_woken() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        let child = fixture.start(HANG, Some(&lead)).await;
        let close = async |stop: bool| {
            let (link, lead) = (fixture.link().await, ThreadId(lead.clone()));
            run(async move { crate::closing::close_over(crate::link::stream(link), lead, stop).await }).await.unwrap()
        };
        let running = close(false).await;
        assert!(running.len() == 1 && running[0].ends_with("Its agent, which is working"), "{running:?}");
        assert_eq!(fixture.read(&child).await["last_turn"]["status"], "running");
        assert!(close(true).await.is_empty());
        fixture.rests_after(&child, 1).await;
        runtime::sleep(A_WHILE).await;
        assert_eq!((fixture.follows(), fixture.read(&lead).await["turns"].as_u64()), (0, Some(1)));
        assert!(close(false).await.is_empty(), "the closed thread it started is still said to be open");
    });
}

#[test]
fn what_happens_in_watched_threads_is_logged() {
    play(|fixture| async move {
        let lead = fixture.start("hello", None).await;
        fixture.rests_after(&lead, 1).await;
        fixture.start(HANG, Some(&lead)).await;
        let logged = || -> Vec<What> { fixture.ide.read().activity().read().since(0).map(|happening| happening.what.clone()).collect() };
        runtime::sleep(A_WHILE).await;
        let failed = fixture.start(FAIL, Some(&lead)).await;
        let asked = fixture.start(ASK, Some(&lead)).await;
        let deadline = Instant::now() + PATIENCE;
        let of = |what: &What| match what {
            What::ThreadFailed { thread, error } => Some((thread.id.clone(), thread.spawned_by.clone(), error.clone())),
            What::ThreadNeedsAnswer { thread, requests } => Some((thread.id.clone(), thread.spawned_by.clone(), requests.join(","))),
            _ => None,
        };
        let expected = [(failed, Some(lead.clone()), "no credit".to_string()), (asked, Some(lead.clone()), "Run it?".to_string())];
        while !expected.iter().all(|wanted| logged().iter().filter_map(of).any(|happened| happened == *wanted)) {
            assert!(Instant::now() < deadline, "{:?}", logged());
            runtime::sleep(Duration::from_millis(50)).await;
        }
    });
}

#[test]
fn any_thread_of_the_chat_is_renamed_even_closed_and_not_the_last() {
    play(|fixture| async move {
        let closed = fixture.start("first", None).await;
        fixture.rests_after(&closed, 1).await;
        fixture.request(Request::SetThreadActive { thread_id: ThreadId(closed.clone()), activity: ThreadActivity::Close, stop: false }).await;
        let latest = fixture.start("second", None).await;
        fixture.rests_after(&latest, 1).await;

        let rename = async |title: &str| {
            let link = fixture.link().await;
            crate::control::configure(link, fixture.chat.clone(), Some(closed.clone()), Settings::default(), Some(title.to_owned()), None, None).await
        };
        rename("Release notes").await.unwrap();
        assert!(rename(" ").await.is_err(), "a thread has a title");
        let listed = threads::list(fixture.link().await, fixture.chat.clone()).await.unwrap();
        let told: Vec<_> = listed.as_array().unwrap().iter().map(|thread| (thread["thread_id"].as_str().unwrap(), thread["title"].as_str().unwrap(), thread["active"].as_bool().unwrap())).collect();
        assert!(told.contains(&(&closed, "Release notes", false)) && told.contains(&(&latest, "second", true)), "{told:?}");
    });
}
