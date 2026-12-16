//! A connection to another machine's code-code (`code-code --remote-stdio`), over
//! any byte stream: the handshake, requests and their answers, the project list
//! as it changes, and chats with the agent-chat host there ([`crate::chat`]).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{self as protocol, ClientMessage, Listing, PROTOCOL, Request, Response, ServerMessage};
use futures::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio_util::codec::{FramedRead, FramedWrite};
use tokio_util::sync::CancellationToken;

/// How long the other code-code has to answer the handshake.
const HANDSHAKE: Duration = Duration::from_secs(30);

/// How long a request waits for its answer: a listing or the project list
/// comes at once; a tool, a project opened or a chat (which may start the
/// agents' host) may take longer.
const QUICK_ANSWER: Duration = Duration::from_secs(30);
const SLOW_ANSWER: Duration = Duration::from_secs(120);

/// How many requests wait for their answers at once; more wait their turn.
const IN_FLIGHT: usize = 32;

/// How many messages wait to go to the other side; more wait their turn.
const OUTGOING: usize = 256;

/// How many bytes of a chat's frames may wait for its client: a chat whose
/// client falls further behind is closed, rather than holding up the others.
const CHAT_BACKLOG: usize = 64 * 1024 * 1024;

/// What the other code-code said of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    /// Its version, for people.
    pub version: String,
    /// The computer it runs on (`me@workpc`).
    pub computer: String,
    /// The home folder there, where the Lead's agents work; `None` when it has none.
    pub home: Option<PathBuf>,
}

/// The other code-code speaks other messages than this one: one of the two
/// needs updating.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incompatible {
    /// Its version, for people.
    pub version: String,
    /// The protocol it speaks; `None` for a code-code older than the number.
    pub theirs: Option<u32>,
}

impl fmt::Display for Incompatible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let theirs = self.theirs.map_or_else(|| "an older one".to_owned(), |theirs| theirs.to_string());
        write!(
            f,
            "code-code {} there speaks protocol {theirs}, this app speaks {PROTOCOL}: update {}",
            self.version,
            if self.theirs.is_some_and(|theirs| theirs > PROTOCOL) { "this app" } else { "code-code there" }
        )
    }
}

impl std::error::Error for Incompatible {}

/// What the other code-code says unasked.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Its list of projects, whole, each time it changes (after [`Session::watch_projects`]).
    Projects(Vec<RemoteProjectInfo>),
    /// The connection ended, for this reason. Nothing follows.
    Ended(String),
}

/// A connection to another machine's code-code. Clones share it, and are
/// equal; it ends when the last one is dropped, when one of them closes it,
/// or when the other side does.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for Session {}

struct Inner {
    welcome: Welcome,
    /// What goes to the other side, as it goes on the wire.
    outgoing: mpsc::Sender<Value>,
    next_id: AtomicU64,
    /// Keeps the requests waiting for their answers to [`IN_FLIGHT`].
    in_flight: Semaphore,
    shared: Arc<Shared>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.end("the connection was closed".to_owned());
    }
}

/// What reading, writing and the requests share: where what the other side
/// says goes, and the one way the connection ends, whichever side ends it.
struct Shared {
    routes: Mutex<Routes>,
    events: mpsc::UnboundedSender<Event>,
    /// Stops the reading and the writing once the connection has ended.
    stop: CancellationToken,
}

/// Where what the other side says goes.
#[derive(Default)]
struct Routes {
    /// The requests waiting for their answer.
    answers: HashMap<u64, Waiter>,
    /// The open chats, each taking the host's frames.
    chats: HashMap<u64, ChatRoute>,
    /// Why the connection ended, once it has.
    ended: Option<String>,
}

/// A request waiting for its answer.
struct Waiter {
    answer: oneshot::Sender<Result<Response, String>>,
    /// For a chat being opened: where its frames go, routed as its answer
    /// comes, before the frames that follow the answer.
    chat: Option<ChatRoute>,
}

/// Where a chat's frames go, and how many of their bytes wait there.
struct ChatRoute {
    frames: mpsc::UnboundedSender<String>,
    backlog: Arc<AtomicUsize>,
}

/// A chat's frames, as they come for its client.
pub(crate) struct ChatFrames {
    frames: mpsc::UnboundedReceiver<String>,
    backlog: Arc<AtomicUsize>,
}

impl ChatFrames {
    /// The next frame; `None` once the chat has ended.
    pub(crate) async fn next(&mut self) -> Option<String> {
        let frame = self.frames.recv().await?;
        self.backlog.fetch_sub(frame.len(), Ordering::AcqRel);
        Some(frame)
    }
}

/// A new chat's route, and its frames as they come through it.
fn chat_route() -> (ChatRoute, ChatFrames) {
    let (frames, heard) = mpsc::unbounded_channel();
    let backlog = Arc::new(AtomicUsize::new(0));
    (ChatRoute { frames, backlog: backlog.clone() }, ChatFrames { frames: heard, backlog })
}

/// A request's place among those waiting for their answers, given up when
/// it stops waiting: answered, out of time, or dropped by its caller.
struct Waiting<'a> {
    shared: &'a Shared,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        lock(&self.shared.routes).answers.remove(&self.id);
    }
}

impl Session {
    /// Say hello over `stream` and wait for the other code-code's welcome. Must run
    /// within a tokio runtime, where the connection's reading and writing go on.
    /// Fails with [`Incompatible`] when the two speak different protocols.
    pub async fn connect<S>(stream: S) -> Result<(Session, mpsc::UnboundedReceiver<Event>)>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (input, output) = tokio::io::split(stream);
        let mut frames_in = FramedRead::new(input, Codec::default());
        let mut frames_out = FramedWrite::new(output, Codec::default());
        frames_out.send(protocol::hello()).await.context("couldn't say hello")?;
        let welcome = tokio::time::timeout(HANDSHAKE, welcome(&mut frames_in)).await.map_err(|_| anyhow!("code-code there didn't answer in time"))??;

        let (outgoing, to_send) = mpsc::channel::<Value>(OUTGOING);
        let (events, heard) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared { routes: Mutex::default(), events, stop: CancellationToken::new() });
        tokio::spawn(write(frames_out, to_send, shared.clone()));
        tokio::spawn(read(frames_in, shared.clone(), outgoing.downgrade()));
        let inner = Inner { welcome, outgoing, next_id: AtomicU64::new(1), in_flight: Semaphore::new(IN_FLIGHT), shared };
        Ok((Session { inner: Arc::new(inner) }, heard))
    }

    /// What the other code-code said of itself.
    pub fn welcome(&self) -> &Welcome {
        &self.inner.welcome
    }

    /// End the connection now, for every clone: what waits fails, the chats
    /// end and [`Event::Ended`] follows.
    pub fn close(&self) {
        self.inner.shared.end("the connection was closed".to_owned());
    }

    /// Ask `request`, and wait for its answer, as long as such a request may take.
    pub async fn request(&self, request: Request) -> Result<Response> {
        self.ask(request, None).await
    }

    /// Ask `request`, a chat's to open when `chat` routes its frames, and wait
    /// for its answer as long as such a request may take.
    async fn ask(&self, request: Request, chat: Option<ChatRoute>) -> Result<Response> {
        let deadline = deadline(&request);
        tokio::time::timeout(deadline, self.ask_now(request, chat)).await.map_err(|_| anyhow!("code-code there didn't answer in time"))?
    }

    async fn ask_now(&self, request: Request, chat: Option<ChatRoute>) -> Result<Response> {
        let _turn = self.inner.in_flight.acquire().await.context("the connection ended")?;
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message = protocol::encode(&ClientMessage::Request { id, request }).context("couldn't say the request")?;
        let (answer, answered) = oneshot::channel();
        let _waiting = self.inner.shared.wait(id, Waiter { answer, chat })?;
        self.send(message).await?;
        answered.await.map_err(|_| anyhow!("the connection ended"))?.map_err(|why| anyhow!(why))
    }

    /// The projects of the other machine's list; an [`Event::Projects`] follows each change.
    pub async fn watch_projects(&self) -> Result<Vec<RemoteProjectInfo>> {
        match self.request(Request::WatchProjects).await? {
            Response::Projects(projects) => Ok(projects),
            other => Err(unexpected(&other)),
        }
    }

    /// What is in the folder at `path` there, else in its home folder.
    pub async fn list_directory(&self, path: Option<PathBuf>) -> Result<Listing> {
        match self.request(Request::ListDirectory { path }).await? {
            Response::Directory(listing) => Ok(listing),
            other => Err(unexpected(&other)),
        }
    }

    /// The project at `path` there, added to its list if need be.
    pub async fn open_project(&self, path: PathBuf) -> Result<RemoteProjectInfo> {
        match self.request(Request::OpenProject { path }).await? {
            Response::Project(project) => Ok(project),
            other => Err(unexpected(&other)),
        }
    }

    /// Run the MCP tool `name` there with `args`: what it answered.
    pub async fn tool(&self, name: &str, args: Value) -> Result<Value> {
        match self.request(Request::Tool { name: name.to_owned(), args }).await? {
            Response::Tool(value) => Ok(value),
            other => Err(unexpected(&other)),
        }
    }

    /// Connect to the agent-chat host there, starting it when none runs: chat
    /// `id`, whose frames come through what is returned from now on.
    pub(crate) async fn open_chat_route(&self) -> Result<(u64, ChatFrames)> {
        let (route, frames) = chat_route();
        match self.ask(Request::OpenChat, Some(route)).await? {
            Response::Chat { chat } => Ok((chat, frames)),
            other => Err(unexpected(&other)),
        }
    }

    /// Say `message`, as it goes on the wire, to the other side, once there is
    /// room for it; fails once the connection has ended.
    pub(crate) async fn send(&self, message: Value) -> Result<()> {
        self.inner.outgoing.send(message).await.map_err(|_| anyhow!("the connection ended"))
    }

    /// Done with chat `chat`: the host's connection ends.
    pub(crate) async fn close_chat(&self, chat: u64) {
        lock(&self.inner.shared.routes).chats.remove(&chat);
        let _ = self.send(protocol::close_chat(chat)).await;
    }
}

impl Shared {
    /// Wait for the answer to request `id` with `waiter`, unless the
    /// connection has ended; the place is given up when what is returned goes.
    fn wait(&self, id: u64, waiter: Waiter) -> Result<Waiting<'_>> {
        let mut routes = lock(&self.routes);
        if let Some(why) = &routes.ended {
            bail!("{why}");
        }
        routes.answers.insert(id, waiter);
        Ok(Waiting { shared: self, id })
    }

    /// Answer request `id` with `result`. A chat it opened is routed first,
    /// so that the frames that follow the answer reach the chat.
    fn answer(&self, id: u64, result: Result<Response, String>) {
        let mut routes = lock(&self.routes);
        let Some(waiter) = routes.answers.remove(&id) else {
            return;
        };
        if let (Ok(Response::Chat { chat }), Some(route)) = (&result, waiter.chat) {
            routes.chats.insert(*chat, route);
        }
        drop(routes);
        let _ = waiter.answer.send(result);
    }

    /// Hand `frame` to chat `chat`: false when no chat takes it, or when the
    /// chat's client fell [`CHAT_BACKLOG`] behind, which ends the chat.
    fn deliver(&self, chat: u64, frame: String) -> bool {
        let mut routes = lock(&self.routes);
        let Some(route) = routes.chats.get(&chat) else {
            return false;
        };
        let size = frame.len();
        let behind = route.backlog.fetch_add(size, Ordering::AcqRel) + size > CHAT_BACKLOG;
        if behind {
            tracing::warn!(chat, "a chat's client fell too far behind its frames, so the chat ends");
        }
        if behind || route.frames.send(frame).is_err() {
            routes.chats.remove(&chat);
            return false;
        }
        true
    }

    /// The connection ended, for `why`: what waits fails, the chats end, the
    /// reading and writing stop and [`Event::Ended`] says why, once.
    fn end(&self, why: String) {
        let mut routes = lock(&self.routes);
        if routes.ended.is_some() {
            return;
        }
        routes.ended = Some(why.clone());
        for (_, waiter) in routes.answers.drain() {
            let _ = waiter.answer.send(Err(why.clone()));
        }
        routes.chats.clear();
        drop(routes);
        self.stop.cancel();
        let _ = self.events.send(Event::Ended(why));
    }
}

/// How long `request` waits for its answer.
fn deadline(request: &Request) -> Duration {
    match request {
        Request::Tool { .. } | Request::OpenChat | Request::OpenProject { .. } | Request::Attach { .. } | Request::Command { .. } | Request::OpenTunnel { .. } => SLOW_ANSWER,
        Request::ListProjects
        | Request::WatchProjects
        | Request::CloseProject { .. }
        | Request::ListDirectory { .. }
        | Request::Detach { .. }
        | Request::EditDocument { .. }
        | Request::WatchMachines => QUICK_ANSWER,
    }
}

/// The other code-code's welcome, the first thing it says.
async fn welcome<R>(frames: &mut FramedRead<R, Codec>) -> Result<Welcome>
where
    R: AsyncRead + Unpin,
{
    let first = frames.next().await.ok_or_else(|| anyhow!("the connection ended before code-code there answered"))??;
    let ServerMessage::Welcome { version, computer, home, protocol, .. } = protocol::decode(first)? else {
        bail!("code-code there said something else than its welcome");
    };
    if protocol != Some(PROTOCOL) {
        return Err(Incompatible { version, theirs: protocol }.into());
    }
    Ok(Welcome { version, computer, home })
}

/// Say what `to_send` brings to the other side until the connection ends,
/// ending it when the other side can't be written to.
async fn write<W>(mut frames: FramedWrite<W, Codec>, mut to_send: mpsc::Receiver<Value>, shared: Arc<Shared>)
where
    W: AsyncWrite + Unpin,
{
    loop {
        let message = tokio::select! {
            () = shared.stop.cancelled() => break,
            message = to_send.recv() => message,
        };
        let Some(message) = message else {
            break;
        };
        let sent = tokio::select! {
            () = shared.stop.cancelled() => break,
            sent = frames.send(message) => sent,
        };
        if let Err(err) = sent {
            shared.end(format!("the connection failed: {err}"));
            break;
        }
    }
    let _ = frames.close().await;
}

/// Route what comes from the other side until the connection ends, then end
/// it for why it did. An answer that doesn't read fails its request; anything
/// else that doesn't read ends the connection, which no longer says what it means.
async fn read<R>(mut frames: FramedRead<R, Codec>, shared: Arc<Shared>, outgoing: mpsc::WeakSender<Value>)
where
    R: AsyncRead + Unpin,
{
    let why = loop {
        let next = tokio::select! {
            () = shared.stop.cancelled() => return,
            next = frames.next() => next,
        };
        let message = match next {
            Some(Ok(message)) => message,
            Some(Err(err)) => break format!("the connection failed: {err}"),
            None => break "the connection ended".to_owned(),
        };
        let answering = protocol::response_id(&message);
        let message = match (protocol::decode::<ServerMessage>(message), answering) {
            (Ok(message), _) => message,
            (Err(err), Some(id)) => {
                shared.answer(id, Err(format!("code-code there answered something unreadable: {err}")));
                continue;
            }
            (Err(err), None) => break format!("code-code there said something unreadable: {err}"),
        };
        match message {
            ServerMessage::Response { id, result } => shared.answer(id, result),
            ServerMessage::Projects(projects) => {
                let _ = shared.events.send(Event::Projects(projects));
            }
            ServerMessage::ChatFrame { chat, frame } => {
                // The reader never waits for the writer: a closing lost to a full queue
                // comes again with the chat's next frame.
                if !shared.deliver(chat, frame) && let Some(outgoing) = outgoing.upgrade() {
                    let _ = outgoing.try_send(protocol::close_chat(chat));
                }
            }
            ServerMessage::ChatEnded { chat } => {
                lock(&shared.routes).chats.remove(&chat);
            }
            ServerMessage::Welcome { .. }
            | ServerMessage::Update { .. }
            | ServerMessage::DiskChanged { .. }
            | ServerMessage::Closed { .. }
            | ServerMessage::OpenUrl(_)
            | ServerMessage::CopyToClipboard(_)
            | ServerMessage::Error { .. }
            | ServerMessage::Machines(_)
            | ServerMessage::Tunnelled { .. }
            | ServerMessage::TunnelEnded { .. } => {}
        }
    };
    shared.end(why);
}

/// An answer of another kind than the request asks for.
fn unexpected(response: &Response) -> anyhow::Error {
    anyhow!("code-code there answered something else than asked: {response:?}")
}

fn lock(routes: &Mutex<Routes>) -> std::sync::MutexGuard<'_, Routes> {
    routes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};

    /// The other side of a session, saying what a test tells it to.
    struct Server {
        heard: FramedRead<tokio::io::ReadHalf<DuplexStream>, Codec>,
        says: FramedWrite<tokio::io::WriteHalf<DuplexStream>, Codec>,
    }

    impl Server {
        async fn next(&mut self) -> Value {
            self.heard.next().await.unwrap().unwrap()
        }

        async fn say(&mut self, message: Value) {
            self.says.send(message).await.unwrap();
        }

        /// The id of the request it hears next, which must be `request`.
        async fn asked(&mut self, request: Value) -> u64 {
            let message = self.next().await;
            assert_eq!(message["Request"]["request"], request);
            message["Request"]["id"].as_u64().unwrap()
        }
    }

    fn welcome(protocol: Option<u32>) -> Value {
        json!({ "Welcome": { "version": "0.0.25", "frontend": 1, "computer": "me@workpc", "home": "/home/me", "protocol": protocol, "openings": [] } })
    }

    /// A session with a server that welcomes it.
    async fn connected() -> (Session, mpsc::UnboundedReceiver<Event>, Server) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (input, output) = tokio::io::split(theirs);
        let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
        let connecting = tokio::spawn(Session::connect(ours));
        let hello = server.next().await;
        assert_eq!(hello["Hello"]["protocol"], json!(PROTOCOL));
        server.say(welcome(Some(PROTOCOL))).await;
        let (session, events) = connecting.await.unwrap().unwrap();
        (session, events, server)
    }

    fn project(name: &str) -> Value {
        json!({ "name": name, "path": format!("C:\\work\\{name}.sln"), "dir": "C:\\work", "kind": "dotnet", "detail": "main" })
    }

    #[tokio::test]
    async fn the_welcome_says_who_is_there() {
        let (session, _, _server) = connected().await;
        assert_eq!(session.welcome(), &Welcome { version: "0.0.25".into(), computer: "me@workpc".into(), home: Some("/home/me".into()) });
    }

    #[tokio::test]
    async fn another_protocol_is_refused_with_both_versions() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (input, output) = tokio::io::split(theirs);
        let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
        let connecting = tokio::spawn(Session::connect(ours));
        server.next().await;
        server.say(welcome(Some(PROTOCOL + 1))).await;
        let err = connecting.await.unwrap().err().unwrap();
        let incompatible = err.downcast_ref::<Incompatible>().unwrap();
        assert_eq!(incompatible.theirs, Some(PROTOCOL + 1));
        assert!(err.to_string().contains("update this app"));
    }

    #[tokio::test]
    async fn the_project_list_comes_then_each_change() {
        let (session, mut events, mut server) = connected().await;
        let watching = tokio::spawn({
            let session = session.clone();
            async move { session.watch_projects().await }
        });
        let id = server.asked(json!("WatchProjects")).await;
        server.say(json!({ "Update": { "workspace": 1, "update": {} } })).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Projects": [project("api")] } } } })).await;
        let projects = watching.await.unwrap().unwrap();
        assert_eq!(projects.iter().map(|project| project.path.as_path()).collect::<Vec<_>>(), [Path::new("C:\\work\\api.sln")]);
        server.say(json!({ "Projects": [project("api"), project("web")] })).await;
        let Some(Event::Projects(changed)) = events.recv().await else {
            panic!("the change didn't come");
        };
        assert_eq!(changed.len(), 2);
    }

    #[tokio::test]
    async fn a_failed_request_says_why() {
        let (session, _, mut server) = connected().await;
        let listing = tokio::spawn({
            let session = session.clone();
            async move { session.list_directory(Some("/nowhere".into())).await }
        });
        let id = server.asked(json!({ "ListDirectory": { "path": "/nowhere" } })).await;
        server.say(json!({ "Response": { "id": id, "result": { "Err": "Could not read /nowhere" } } })).await;
        assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "Could not read /nowhere");
    }

    #[tokio::test]
    async fn the_end_of_the_connection_fails_what_waits_and_says_so() {
        let (session, mut events, mut server) = connected().await;
        let waiting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("get_status", json!({})).await }
        });
        server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
        drop(server);
        assert!(waiting.await.unwrap().is_err());
        assert!(matches!(events.recv().await, Some(Event::Ended(_))));
        assert!(session.tool("get_status", json!({})).await.is_err());
    }

    #[tokio::test]
    async fn a_chats_frames_travel_both_ways_until_the_host_hangs_up() {
        let (session, _, mut server) = connected().await;
        let opening = tokio::spawn({
            let session = session.clone();
            async move { session.open_chat().await }
        });
        let id = server.asked(json!("OpenChat")).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
        let mut chat = opening.await.unwrap().unwrap();

        let hello = br#"{"Hello":{}}"#;
        chat.write_all(&(hello.len() as u32).to_be_bytes()).await.unwrap();
        chat.write_all(hello).await.unwrap();
        assert_eq!(server.next().await, json!({ "Chat": { "chat": 4, "frame": r#"{"Hello":{}}"# } }));

        server.say(json!({ "ChatFrame": { "chat": 4, "frame": "{\"Welcome\":{}}" } })).await;
        let mut length = [0u8; 4];
        chat.read_exact(&mut length).await.unwrap();
        let mut frame = vec![0u8; u32::from_be_bytes(length) as usize];
        chat.read_exact(&mut frame).await.unwrap();
        assert_eq!(frame, br#"{"Welcome":{}}"#);

        server.say(json!({ "ChatEnded": { "chat": 4 } })).await;
        let mut rest = Vec::new();
        chat.read_to_end(&mut rest).await.unwrap();
        assert!(rest.is_empty());
        drop(chat);
        assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 4 } }));
    }

    /// How long a test waits for what should already have happened.
    const SOON: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn a_chat_the_host_ends_at_once_still_ends_for_its_client() {
        let (session, _, mut server) = connected().await;
        let opening = tokio::spawn(async move { session.open_chat().await });
        let id = server.asked(json!("OpenChat")).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
        server.say(json!({ "ChatEnded": { "chat": 4 } })).await;
        let mut chat = opening.await.unwrap().unwrap();
        let mut rest = Vec::new();
        tokio::time::timeout(SOON, chat.read_to_end(&mut rest)).await.expect("the chat didn't end").unwrap();
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn an_answer_that_does_not_read_fails_its_request_and_the_session_goes_on() {
        let (session, _, mut server) = connected().await;
        let watching = tokio::spawn({
            let session = session.clone();
            async move { session.watch_projects().await }
        });
        let id = server.asked(json!("WatchProjects")).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Projects": [{ "path": "test" }] } } } })).await;
        let watched = tokio::time::timeout(SOON, watching).await.expect("the request still waits").unwrap();
        assert!(watched.unwrap_err().to_string().contains("unreadable"));

        let listing = tokio::spawn(async move { session.list_directory(None).await });
        let id = server.asked(json!({ "ListDirectory": { "path": null } })).await;
        server.say(json!({ "Response": { "id": id, "result": { "Err": "no home" } } })).await;
        assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "no home");
    }

    #[tokio::test]
    async fn a_message_that_does_not_read_ends_the_session() {
        let (session, mut events, mut server) = connected().await;
        let waiting = tokio::spawn(async move { session.tool("get_status", json!({})).await });
        server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
        server.say(json!({ "NoSuchMessage": {} })).await;
        assert!(tokio::time::timeout(SOON, waiting).await.expect("the request still waits").unwrap().is_err());
        assert!(matches!(events.recv().await, Some(Event::Ended(why)) if why.contains("unreadable")));
    }

    #[tokio::test]
    async fn a_connection_that_takes_nothing_more_ends_the_session() {
        let (our_input, their_output) = tokio::io::duplex(64 * 1024);
        let (our_output, their_input) = tokio::io::duplex(64 * 1024);
        let mut says = FramedWrite::new(their_output, Codec::default());
        let mut heard = FramedRead::new(their_input, Codec::default());
        let connecting = tokio::spawn(Session::connect(tokio::io::join(our_input, our_output)));
        heard.next().await.unwrap().unwrap();
        says.send(welcome(Some(PROTOCOL))).await.unwrap();
        let (session, mut events) = connecting.await.unwrap().unwrap();
        drop(heard);
        let watched = tokio::time::timeout(SOON, session.watch_projects()).await.expect("the request still waits");
        assert!(watched.is_err());
        assert!(matches!(events.recv().await, Some(Event::Ended(_))));
    }

    #[tokio::test]
    async fn a_request_given_up_leaves_no_answer_waiting() {
        let (session, _, mut server) = connected().await;
        let waiting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("get_status", json!({})).await }
        });
        server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
        waiting.abort();
        assert!(waiting.await.unwrap_err().is_cancelled());
        assert!(lock(&session.inner.shared.routes).answers.is_empty());
    }

    #[tokio::test]
    async fn closing_fails_what_waits_and_says_so() {
        let (session, mut events, mut server) = connected().await;
        let waiting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("get_status", json!({})).await }
        });
        server.asked(json!({ "Tool": { "name": "get_status", "args": {} } })).await;
        session.close();
        assert!(waiting.await.unwrap().is_err());
        assert!(matches!(events.recv().await, Some(Event::Ended(_))));
        assert!(session.tool("get_status", json!({})).await.is_err());
        assert!(server.heard.next().await.is_none(), "the connection stayed open");
    }
}
