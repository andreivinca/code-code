//! A connection to another machine's code-code (`code-code --remote-stdio`), over
//! any byte stream: the handshake, requests and their answers, the project list
//! as it changes, and chats with the agent-chat host there ([`crate::chat`]).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{self as protocol, ClientMessage, Listing, PROTOCOL, Request, Response, ServerMessage};
use futures::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio_util::codec::{FramedRead, FramedWrite};

/// How long the other code-code has to answer the handshake.
const HANDSHAKE: Duration = Duration::from_secs(30);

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

/// A connection to another machine's code-code. Clones share it; it ends when
/// the last one is dropped, or when the other side does.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

struct Inner {
    welcome: Welcome,
    /// What goes to the other side, as it goes on the wire.
    outgoing: mpsc::UnboundedSender<Value>,
    next_id: AtomicU64,
    routes: Arc<Mutex<Routes>>,
}

/// Where what the other side says goes.
#[derive(Default)]
pub(crate) struct Routes {
    /// The requests waiting for their answer.
    answers: HashMap<u64, oneshot::Sender<Result<Response, String>>>,
    /// The open chats, each taking the host's frames.
    chats: HashMap<u64, mpsc::UnboundedSender<String>>,
    /// Why the connection ended, once it has.
    ended: Option<String>,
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

        let (outgoing, mut to_send) = mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            while let Some(message) = to_send.recv().await {
                if frames_out.send(message).await.is_err() {
                    break;
                }
            }
            let _ = frames_out.close().await;
        });
        let routes = Arc::new(Mutex::new(Routes::default()));
        let (events, heard) = mpsc::unbounded_channel();
        tokio::spawn(read(frames_in, routes.clone(), outgoing.downgrade(), events));
        let inner = Inner { welcome, outgoing, next_id: AtomicU64::new(1), routes };
        Ok((Session { inner: Arc::new(inner) }, heard))
    }

    /// What the other code-code said of itself.
    pub fn welcome(&self) -> &Welcome {
        &self.inner.welcome
    }

    /// Ask `request`, and wait for its answer.
    pub async fn request(&self, request: Request) -> Result<Response> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message = protocol::encode(&ClientMessage::Request { id, request }).context("couldn't say the request")?;
        let (answer, answered) = oneshot::channel();
        {
            let mut routes = lock(&self.inner.routes);
            if let Some(why) = &routes.ended {
                bail!("{why}");
            }
            routes.answers.insert(id, answer);
        }
        self.send(message);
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
    /// `id`, whose frames go to `frames` from now on.
    pub(crate) async fn open_chat_route(&self) -> Result<(u64, mpsc::UnboundedReceiver<String>)> {
        let chat = match self.request(Request::OpenChat).await? {
            Response::Chat { chat } => chat,
            other => return Err(unexpected(&other)),
        };
        // The host speaks only once the client has said hello, which is after this.
        let (frames, heard) = mpsc::unbounded_channel();
        lock(&self.inner.routes).chats.insert(chat, frames);
        Ok((chat, heard))
    }

    /// Say `message`, as it goes on the wire, to the other side; lost once the
    /// connection has ended.
    pub(crate) fn send(&self, message: Value) {
        let _ = self.inner.outgoing.send(message);
    }

    /// Done with chat `chat`: the host's connection ends.
    pub(crate) fn close_chat(&self, chat: u64) {
        lock(&self.inner.routes).chats.remove(&chat);
        self.send(protocol::close_chat(chat));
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

/// Route what comes from the other side until the connection ends, then fail
/// what waits and say why on `events`.
async fn read<R>(mut frames: FramedRead<R, Codec>, routes: Arc<Mutex<Routes>>, outgoing: mpsc::WeakUnboundedSender<Value>, events: mpsc::UnboundedSender<Event>)
where
    R: AsyncRead + Unpin,
{
    let why = loop {
        let message = match frames.next().await {
            Some(Ok(message)) => message,
            Some(Err(err)) => break format!("the connection failed: {err}"),
            None => break "the connection ended".to_owned(),
        };
        let message = match protocol::decode::<ServerMessage>(message) {
            Ok(message) => message,
            Err(err) => {
                tracing::warn!(%err, "a message from code-code there doesn't read");
                continue;
            }
        };
        match message {
            ServerMessage::Response { id, result } => {
                if let Some(answer) = lock(&routes).answers.remove(&id) {
                    let _ = answer.send(result);
                }
            }
            ServerMessage::Projects(projects) => {
                let _ = events.send(Event::Projects(projects));
            }
            ServerMessage::ChatFrame { chat, frame } => {
                let delivered = lock(&routes).chats.get(&chat).is_some_and(|frames| frames.send(frame).is_ok());
                if !delivered && let Some(outgoing) = outgoing.upgrade() {
                    let _ = outgoing.send(protocol::close_chat(chat));
                }
            }
            ServerMessage::ChatEnded { chat } => {
                lock(&routes).chats.remove(&chat);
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
    {
        let mut routes = lock(&routes);
        routes.ended = Some(why.clone());
        for (_, answer) in routes.answers.drain() {
            let _ = answer.send(Err(why.clone()));
        }
        routes.chats.clear();
    }
    let _ = events.send(Event::Ended(why));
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
}
