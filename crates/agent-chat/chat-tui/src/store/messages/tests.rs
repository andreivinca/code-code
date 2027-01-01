//! What is written in a terminal's chat reaches the agent of a host inside the test once,
//! whatever becomes of the connection.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_chat_connect::{Link, Linked, Stream, Where};
use agent_chat_host::{Host, HostOptions};
use agent_chat_model::outbox::Checks;
use loft_client::Client;
use loft_config::Paths;
use loft_harness::{Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionHandle};
use loft_protocol::{ClientKind, TurnStatus};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::*;
use crate::store::connection::News;
use crate::store::selection::Selection;

const PATIENCE: Duration = Duration::from_secs(30);

/// The bytes a connection to the host holds on its way, each way.
const BUFFER: usize = 64 * 1024;

const AGENT: &str = "listener";

/// Titles and suggested messages are written by the agent's own program, which would run
/// on the account of whoever runs the tests.
const HOST_SETTINGS: &str = "[titles]\ngenerate = false\n\n[threads]\nsuggest_next = false\n";

/// An agent that keeps what it is told, and has nothing to say.
struct Listener(Arc<Mutex<Vec<String>>>);

impl Harness for Listener {
    fn id(&self) -> HarnessId {
        HarnessId(AGENT.into())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { client_session_id: true, ..Capabilities::default() }
    }

    fn open_session(&self, _config: SessionConfig) -> anyhow::Result<SessionHandle> {
        let (handle, mut ends) = SessionHandle::pair();
        let heard = self.0.clone();
        tokio::spawn(async move {
            ends.emit(HarnessEvent::SessionReady { native_session_id: "session".into(), model: None, slash_commands: Vec::new(), models: Vec::new() });
            while let Some(command) = ends.commands.recv().await {
                if let SessionCommand::StartTurn(input) = command {
                    heard.lock().unwrap().push(input.text);
                    ends.emit(HarnessEvent::TurnCompleted { status: TurnStatus::Completed, usage: None, error: None });
                }
            }
        });
        Ok(handle)
    }
}

/// What the connections to the host do with what it says.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Open,
    /// It stays on its way.
    Holds,
    /// There are no connections, and what was on its way is lost.
    Cut,
}

/// The way to a host inside this process.
struct Way {
    host: Host,
    line: watch::Sender<Line>,
}

impl Link for Way {
    fn open(&self) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>> {
        let (near, ours) = tokio::io::duplex(BUFFER);
        let mut line = self.line.subscribe();
        if *line.borrow() == Line::Cut {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("the line is cut"))));
        }
        let (far, theirs) = tokio::io::duplex(BUFFER);
        self.host.serve(theirs);
        tokio::spawn(async move {
            let ((mut from_client, mut to_client), (mut from_host, mut to_host)) = (tokio::io::split(ours), tokio::io::split(far));
            let mut cut = line.clone();
            let hears = async {
                let mut said = vec![0; BUFFER];
                while let Ok(count @ 1..) = from_host.read(&mut said).await {
                    let passes = line.wait_for(|line| *line != Line::Holds).await.is_ok_and(|line| *line == Line::Open);
                    if !passes || to_client.write_all(&said[..count]).await.is_err() {
                        break;
                    }
                }
            };
            tokio::select! {
                biased;
                _ = cut.wait_for(|line| *line == Line::Cut) => {}
                _ = tokio::io::copy(&mut from_client, &mut to_host) => {}
                () = hears => {}
            }
        });
        Box::pin(std::future::ready(Ok(Box::new(near) as Stream)))
    }
}

/// A store of a host in this process, with a thread of the agent there.
struct Fixture {
    way: Arc<Way>,
    /// What the agent was told.
    heard: Arc<Mutex<Vec<String>>>,
    store: Store,
    news: UnboundedReceiver<News>,
    thread: ThreadId,
    _home: tempfile::TempDir,
}

impl Fixture {
    async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(home.path().join("host"));
        paths.ensure_dirs().unwrap();
        std::fs::write(paths.config_file(), HOST_SETTINGS).unwrap();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let host = Host::open(HostOptions { paths, harnesses: vec![Arc::new(Listener(heard.clone()))], capture_login_env: false, mcp_servers: Vec::new() }).unwrap();
        let way = Arc::new(Way { host, line: watch::Sender::new(Line::Open) });
        let (client, _events) = Client::connect_over(way.open().await.unwrap(), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let thread = agent_chat_connect::start_thread(&client, home.path().to_string_lossy().into_owned(), HarnessId(AGENT.into())).await.unwrap();
        let place = Where::Linked { machine: None, id: None, link: Linked(way.clone()) };
        let (store, news) = Store::watching(tokio::runtime::Handle::current(), place, Default::default(), Outbox::default());
        let mut fixture = Self { way, heard, store, news, thread, _home: home };
        fixture.until(Store::knows_threads).await;
        fixture
    }

    /// Have the store take the news until `done`.
    async fn until(&mut self, done: impl Fn(&Store) -> bool) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while !done(&self.store) {
            let next = tokio::time::timeout_at(deadline, self.news.recv()).await.expect("not in time").unwrap();
            self.store.take(next);
        }
    }

    /// Have the store take the news until the agent was told `messages`, and nothing else: each
    /// in a turn of its own, where the host may say more around it.
    async fn until_heard(&mut self, messages: &[&str]) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while self.heard.lock().unwrap().len() < messages.len() {
            assert!(tokio::time::Instant::now() < deadline, "the agent did not hear {messages:?}");
            if let Ok(next) = tokio::time::timeout(Duration::from_millis(10), self.news.recv()).await {
                self.store.take(next.unwrap());
            }
        }
        let heard = self.heard.lock().unwrap();
        let said = |(told, message): (&String, &&str)| told.lines().filter(|line| line == message).count() == 1;
        assert!(heard.len() == messages.len() && heard.iter().zip(messages).all(said), "{heard:?}");
    }

    fn write(&mut self, text: &str) {
        self.store.send(self.thread.clone(), Outgoing { text: text.into(), files: Vec::new() }, Delivery::Queued);
    }

    fn checks(&self) -> Vec<Checks> {
        checks(&self.store, &self.thread)
    }
}

fn checks(store: &Store, id: &ThreadId) -> Vec<Checks> {
    store.written(id).0.iter().map(|message| message.standing().checks()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_whose_answer_was_lost_and_those_after_it_reach_the_agent_once() {
    let mut fixture = Fixture::start().await;
    let id = fixture.thread.clone();
    fixture.way.line.send_replace(Line::Holds);
    fixture.write("First");
    assert_eq!(fixture.checks(), [Checks::One]);
    fixture.until_heard(&["First"]).await;
    fixture.way.line.send_replace(Line::Cut);
    fixture.until(|store| store.client.is_none() && checks(store, &id) == [Checks::None]).await;
    fixture.write("Second");
    assert_eq!(fixture.checks(), [Checks::None; 2]);

    fixture.way.line.send_replace(Line::Open);
    fixture.until(|store| checks(store, &id).iter().all(|checks| *checks == Checks::Two)).await;
    fixture.until_heard(&["First", "Second"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_as_the_connection_ends_goes_over_the_next_one() {
    let mut fixture = Fixture::start().await;
    let id = fixture.thread.clone();
    fixture.way.line.send_replace(Line::Holds);
    let asked = fixture.store.client.as_ref().unwrap().request(Request::ListProjects);
    // Once it is on its way, the client goes on taking requests after the connection ended.
    tokio::time::sleep(Duration::from_millis(50)).await;
    fixture.way.line.send_replace(Line::Cut);
    assert!(asked.await.is_err());
    fixture.write("First");
    assert_eq!(fixture.checks(), [Checks::One], "the store knows already that the connection ended");
    fixture.until(|store| store.client.is_none() && checks(store, &id) == [Checks::None]).await;

    fixture.way.line.send_replace(Line::Open);
    fixture.until_heard(&["First"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_side_question_goes_while_the_workspace_of_its_thread_still_opens() {
    let mut fixture = Fixture::start().await;
    fixture.write("Go");
    fixture.until_heard(&["Go"]).await;
    fixture.store.selection = Selection::Thread(fixture.thread.clone());

    fixture.store.ask_aside(fixture.thread.clone(), Outgoing { text: "Why a mutex?".into(), files: Vec::new() });
    fixture.until_heard(&["Go", "Why a mutex?"]).await;
    assert_eq!(fixture.store.selected(), None, "its workspace is not open yet");
}
