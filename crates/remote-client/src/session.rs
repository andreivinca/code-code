//! A connection to another machine's code-code (`code-code --remote-stdio`), over
//! any byte stream: the handshake, requests and their answers, the lists of
//! projects and of machines as they change, chats with the agent-chat host there
//! ([`crate::chat`]), and tunnels to the machines it added ([`crate::tunnel`]).

#[cfg(test)]
mod tests;
mod watches;

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use bytes::BytesMut;
use code_code_core::plugin::remote::{Caller, Callers, Dismissal, MachineLoad, RemoteProjectInfo};
use code_code_remote_protocol::calls::{self, Call, Wait, unexpected};
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{self as protocol, ClientMessage, Request, Response, ServerMessage, Welcome};
use futures::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::codec::{Encoder as _, FramedRead, FramedWrite};
use tokio_util::sync::CancellationToken;

use watches::Watches;
pub use watches::{NavigationWatch, TerminalWatch};

/// How long the other code-code has to answer the handshake: more than its relay waits
/// for a code-code it starts there.
pub(crate) const HANDSHAKE: Duration = Duration::from_secs(60);

/// How many requests wait for their answers at once; more wait their turn.
const IN_FLIGHT: usize = 32;

/// How many messages wait to go to the other side; more wait their turn.
const OUTGOING: usize = 256;

/// How many closings of chats no one took wait to go; the connection ends
/// rather than let more wait.
const CONTROL: usize = 64;

/// How long writing a message other than a request may take, from its first
/// byte to its last, before the connection is taken for lost; a request has
/// until its deadline.
const STALL: Duration = Duration::from_secs(180);

/// How many bytes of a chat's frames may wait for its client: a chat whose
/// client falls further behind is closed, rather than holding up the others.
const CHAT_BACKLOG: usize = 64 * 1024 * 1024;

/// What the other code-code says unasked.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Its list of projects, whole, each time it changes (after [`calls::watch_projects`]).
    Projects(Vec<RemoteProjectInfo>),
    /// The names of the machines it added, whole, each time they change (after [`calls::watch_machines`]).
    Machines(Vec<String>),
    /// How busy its machine is, each time it measures itself (after [`calls::watch_load`]).
    Load(MachineLoad),
    /// Who connects to it, each time that changes (after [`calls::watch_callers`]).
    Callers(Callers),
    /// Whether it is a test machine, each time that changes (after [`calls::watch_test_machine`]).
    TestMachine(bool),
    /// It ended the connection for what this says; [`Event::Ended`] follows.
    Dismissed(Dismissal),
    /// The connection ended, for this reason. Nothing follows.
    Ended(String),
}

/// The other code-code ended the connection in place of its welcome: it doesn't let this side in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnedAway(pub Dismissal);

impl fmt::Display for TurnedAway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.reason("The machine"))
    }
}

impl std::error::Error for TurnedAway {}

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
    /// This side, as it said it is.
    own: Caller,
    /// What goes to the other side.
    outgoing: mpsc::Sender<Outgoing>,
    next_id: AtomicU64,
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
    /// Keeps the requests waiting for their answers to [`IN_FLIGHT`].
    in_flight: Semaphore,
    /// The closings of chats and tunnels no one took, which go ahead of what waits in
    /// the outgoing queue.
    control: mpsc::Sender<Value>,
    /// Stops the reading and the writing once the connection has ended.
    stop: CancellationToken,
}

/// Where what the other side says goes.
#[derive(Default)]
struct Routes {
    /// The requests waiting for their answer.
    answers: HashMap<u64, Waiter>,
    /// What the open watches take.
    watches: Watches,
    /// The open chats, each taking the host's frames.
    chats: HashMap<u64, ChatRoute>,
    /// The open tunnels, each taking what the machine at its other end says.
    tunnels: HashMap<u64, TunnelRoute>,
    /// Why the connection ended, once it has.
    ended: Option<String>,
}

/// A request waiting for its answer.
struct Waiter {
    answer: oneshot::Sender<Answer>,
    /// For a chat or a tunnel being opened: where what comes through it goes,
    /// routed as its answer comes, before what follows the answer.
    opening: Option<Opening>,
}

/// A chat or a tunnel being opened, by where what comes through it goes.
enum Opening {
    Chat(ChatRoute),
    Tunnel(TunnelRoute),
}

/// Where a tunnel's messages go. The session at its other end takes them as
/// they come, whatever its own chats hold, so none wait here for long.
type TunnelRoute = mpsc::UnboundedSender<Tunnelled>;

/// What comes through a tunnel.
pub(crate) enum Tunnelled {
    /// What the machine at the other end said.
    Message(Value),
    /// `ssh` asks `prompt` there to reach that machine; `secret` when the answer is typed hidden.
    Asks { prompt: String, secret: bool },
    /// The tunnel closed, for this reason. Nothing follows.
    Ended(String),
}

/// What comes back for a request.
type Answer = Result<Answered, Failure>;

/// An answer of the other side.
enum Answered {
    Response(Response),
    /// The chat a request opened there, routed already.
    Chat(ChatClaim),
    /// The tunnel a request opened there, routed already.
    Tunnel(TunnelClaim),
}

/// Why a request failed, for an answer that came.
enum Failure {
    /// Code-code there said why it failed there.
    Refused(String),
    /// The answer doesn't read: whether the request was done is unknown.
    Unreadable(String),
}

/// A request went to code-code there, and no answer that reads came back:
/// it may have been done there or not. Look at how things are there before
/// asking again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutcomeUnknown {
    /// Why no answer came.
    pub why: String,
}

impl fmt::Display for OutcomeUnknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: code-code there may have done it or not", self.why)
    }
}

impl std::error::Error for OutcomeUnknown {}

/// What waits to go to the other side.
enum Outgoing {
    /// Request `id`, as it goes on the wire: written only once claimed from
    /// `dispatch`, so never after its caller gave it up or its deadline passed.
    Request { id: u64, message: Value, dispatch: Arc<Dispatch> },
    /// A chat's frame, or a chat's end, as it goes on the wire.
    Message(Value),
}

/// Where a request is on its way to the other side.
struct Dispatch {
    /// [`QUEUED`], [`GIVEN_UP`] or [`WRITING`].
    phase: AtomicU8,
    /// When the request's caller stops waiting for its answer.
    deadline: Instant,
}

/// A request not written yet, which may still be given up.
const QUEUED: u8 = 0;
/// A request given up before it was written: it never will be.
const GIVEN_UP: u8 = 1;
/// A request the writer took: it may have reached the other side.
const WRITING: u8 = 2;

impl Dispatch {
    fn new(deadline: Instant) -> Self {
        Self { phase: AtomicU8::new(QUEUED), deadline }
    }

    /// Give the request up unless the writer took it: whether it is never written.
    fn give_up(&self) -> bool {
        match self.phase.compare_exchange(QUEUED, GIVEN_UP, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => true,
            Err(phase) => phase == GIVEN_UP,
        }
    }

    /// Take the request to write it now, unless it was given up or its deadline passed.
    fn claim(&self) -> bool {
        if Instant::now() >= self.deadline {
            self.give_up();
            return false;
        }
        self.phase.compare_exchange(QUEUED, WRITING, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    /// Whether the request is no longer to be written.
    fn given_up(&self) -> bool {
        self.phase.load(Ordering::Acquire) == GIVEN_UP || Instant::now() >= self.deadline
    }

    /// The error of a request that got no answer, for `why`: not sent when it
    /// could still be given up, else of an unknown outcome.
    fn failure(&self, why: &str) -> anyhow::Error {
        if self.give_up() {
            return anyhow!("{why}, so the request wasn't sent");
        }
        OutcomeUnknown { why: why.to_owned() }.into()
    }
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

/// A chat opened there, held by whoever opened it. Dropped without being
/// closed ([`Session::close_chat`]), as when its opener stopped waiting for
/// it, its route goes and code-code there is told to close it.
pub(crate) struct ChatClaim {
    chat: u64,
    shared: Weak<Shared>,
    /// Whether dropping it closes the chat.
    owned: bool,
}

impl ChatClaim {
    pub(crate) fn chat(&self) -> u64 {
        self.chat
    }
}

impl Drop for ChatClaim {
    fn drop(&mut self) {
        if self.owned
            && let Some(shared) = self.shared.upgrade()
        {
            shared.abandon_chat(self.chat);
        }
    }
}

/// A tunnel opened there, held by whoever opened it. Dropped, its route goes
/// and code-code there is told to close it.
pub(crate) struct TunnelClaim {
    tunnel: u64,
    shared: Weak<Shared>,
}

impl TunnelClaim {
    pub(crate) fn tunnel(&self) -> u64 {
        self.tunnel
    }
}

impl Drop for TunnelClaim {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.abandon_tunnel(self.tunnel);
        }
    }
}

/// A request's place among those waiting for their answers, given up when
/// it stops waiting: answered, out of time, or dropped by its caller.
struct Waiting<'a> {
    shared: &'a Shared,
    id: u64,
    dispatch: Arc<Dispatch>,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.dispatch.give_up();
        let waiter = lock(&self.shared.routes).answers.remove(&self.id);
        drop(waiter);
    }
}

impl Session {
    /// Say hello over `stream`, as the client `own`, and wait for the other
    /// code-code's welcome. Must run within a tokio runtime, where the connection's
    /// reading and writing go on.
    /// With another protocol it connects all the same, [`Peer::mismatch`](protocol::Peer::mismatch) saying so.
    pub async fn connect<S>(stream: S, own: &Caller) -> Result<(Session, mpsc::UnboundedReceiver<Event>)>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (input, output) = tokio::io::split(stream);
        let mut frames_out = FramedWrite::new(output, Codec::default());
        frames_out.send(protocol::hello(own)).await.context("couldn't say hello")?;
        Self::greeted(input, frames_out.into_inner(), own, tokio::time::sleep(HANDSHAKE)).await
    }

    /// The session with the other code-code, which has heard hello from `own`: once it
    /// says its welcome through `input`; `output` goes to it. It is waited for until
    /// `patience` ends.
    pub(crate) async fn greeted<R, W>(input: R, output: W, own: &Caller, patience: impl Future<Output = ()>) -> Result<(Session, mpsc::UnboundedReceiver<Event>)>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let mut frames_in = FramedRead::new(input, Codec::default());
        let welcome = tokio::select! {
            welcome = welcome(&mut frames_in) => welcome?,
            () = patience => bail!("code-code there didn't answer in time"),
        };

        let (outgoing, to_send) = mpsc::channel(OUTGOING);
        let (control, to_control) = mpsc::channel(CONTROL);
        let (events, heard) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared { routes: Mutex::default(), events, in_flight: Semaphore::new(IN_FLIGHT), control, stop: CancellationToken::new() });
        tokio::spawn(write(output, to_send, to_control, shared.clone()));
        tokio::spawn(read(frames_in, shared.clone()));
        let inner = Inner { welcome, own: own.clone(), outgoing, next_id: AtomicU64::new(1), shared };
        Ok((Session { inner: Arc::new(inner) }, heard))
    }

    /// What the other code-code said of itself.
    pub fn welcome(&self) -> &Welcome {
        &self.inner.welcome
    }

    /// This side, as it said it is.
    pub(crate) fn own(&self) -> &Caller {
        &self.inner.own
    }

    /// Whether the connection ended, whichever side ended it: what is asked
    /// through it from now on fails.
    pub fn has_ended(&self) -> bool {
        lock(&self.inner.shared.routes).ended.is_some()
    }

    /// End the connection now, for every clone: what waits fails, the chats
    /// end and [`Event::Ended`] follows.
    pub fn close(&self) {
        self.inner.shared.end("the connection was closed".to_owned());
    }

    /// What `call` asks of the other code-code, unless it is too old to answer.
    pub async fn call<T>(&self, call: Call<T>) -> Result<T> {
        call.ensure_spoken(&self.welcome().peer)?;
        let wait = call.wait;
        let (request, read) = call.split();
        read(self.request(request, wait).await?)
    }

    /// Ask `request`, and wait for its answer, as long as `wait` says. A request
    /// that got no answer fails as not sent when it never left, else with
    /// [`OutcomeUnknown`].
    async fn request(&self, request: Request, wait: Wait) -> Result<Response> {
        match self.ask(request, wait, None).await? {
            Answered::Response(response) => Ok(response),
            Answered::Chat(claim) => Err(unexpected(&Response::Chat { chat: claim.chat })),
            Answered::Tunnel(claim) => Err(unexpected(&Response::Tunnel { tunnel: claim.tunnel })),
        }
    }

    /// Ask `request`, one that opens what `opening` routes, if any, and wait
    /// for its answer until its deadline, which holds from now on: through
    /// its turn among the requests, the queue and the writing.
    async fn ask(&self, request: Request, wait: Wait, opening: Option<Opening>) -> Result<Answered> {
        let dispatch = Arc::new(Dispatch::new(Instant::now() + wait.patience()));
        match tokio::time::timeout_at(dispatch.deadline, self.ask_now(request, opening, dispatch.clone())).await {
            Ok(answered) => answered,
            Err(_) => Err(dispatch.failure("code-code there didn't answer in time")),
        }
    }

    async fn ask_now(&self, request: Request, opening: Option<Opening>, dispatch: Arc<Dispatch>) -> Result<Answered> {
        let shared = &self.inner.shared;
        let Ok(_turn) = shared.in_flight.acquire().await else {
            return Err(dispatch.failure(&shared.why_ended()));
        };
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message = protocol::encode(&ClientMessage::Request { id, request }).context("couldn't say the request")?;
        let (answer, answered) = oneshot::channel();
        let _waiting = shared.wait(id, Waiter { answer, opening }, dispatch.clone()).map_err(|why| dispatch.failure(&why))?;
        if self.inner.outgoing.send(Outgoing::Request { id, message, dispatch: dispatch.clone() }).await.is_err() {
            return Err(dispatch.failure(&shared.why_ended()));
        }
        match answered.await {
            Ok(Ok(answered)) => Ok(answered),
            Ok(Err(Failure::Refused(why))) => Err(anyhow!(why)),
            Ok(Err(Failure::Unreadable(why))) => Err(OutcomeUnknown { why }.into()),
            Err(_) => Err(dispatch.failure(&shared.why_ended())),
        }
    }

    /// Read original bytes without attaching to the workspace or creating a tab.
    pub async fn read_bytes(&self, project: PathBuf, thread: Option<(String, u64)>, path: PathBuf) -> Result<Vec<u8>> {
        let path = path.to_str().context("Expected a UTF-8 path")?;
        protocol::files::read_bytes(path, |mut args| async move {
            args["project"] = serde_json::json!(project);
            match thread {
                Some((id, revision)) => self.call(calls::thread_tool(project, id, revision, "read_file", args)).await,
                None => self.call(calls::tool("read_file", args)).await,
            }
        }).await
    }

    /// Connect to the agent-chat host there, starting it when none runs: the
    /// chat opened, whose frames come through what is returned from now on.
    pub(crate) async fn open_chat_route(&self) -> Result<(ChatClaim, ChatFrames)> {
        let (route, frames) = chat_route();
        match self.ask(Request::OpenChat, Wait::Slow, Some(Opening::Chat(route))).await? {
            Answered::Chat(claim) => Ok((claim, frames)),
            Answered::Tunnel(claim) => Err(unexpected(&Response::Tunnel { tunnel: claim.tunnel })),
            Answered::Response(other) => Err(unexpected(&other)),
        }
    }

    /// Have code-code there connect to the one of `machine`, which it added, saying
    /// `hello` to it: the tunnel opened, what comes through it from now on.
    pub(crate) async fn open_tunnel_route(&self, machine: String, hello: Value) -> Result<(TunnelClaim, mpsc::UnboundedReceiver<Tunnelled>)> {
        let (route, heard) = mpsc::unbounded_channel();
        match self.ask(Request::OpenTunnel { machine, hello }, Wait::Quick, Some(Opening::Tunnel(route))).await? {
            Answered::Tunnel(claim) => Ok((claim, heard)),
            Answered::Chat(claim) => Err(unexpected(&Response::Chat { chat: claim.chat })),
            Answered::Response(other) => Err(unexpected(&other)),
        }
    }

    /// Say `message`, as it goes on the wire, to the other side, once there is
    /// room for it; fails once the connection has ended.
    pub(crate) async fn send(&self, message: Value) -> Result<()> {
        self.inner.outgoing.send(Outgoing::Message(message)).await.map_err(|_| anyhow!("the connection ended"))
    }

    /// Done with the chat `claim` holds: the host's connection ends, after
    /// what was said in the chat before.
    pub(crate) async fn close_chat(&self, mut claim: ChatClaim) {
        claim.owned = false;
        let route = lock(&self.inner.shared.routes).chats.remove(&claim.chat);
        drop(route);
        let _ = self.send(protocol::close_chat(claim.chat)).await;
    }
}

impl Shared {
    /// Wait for the answer to request `id` with `waiter`, unless the
    /// connection has ended; the place is given up when what is returned goes.
    fn wait(&self, id: u64, waiter: Waiter, dispatch: Arc<Dispatch>) -> Result<Waiting<'_>, String> {
        let mut routes = lock(&self.routes);
        if let Some(why) = &routes.ended {
            return Err(why.clone());
        }
        routes.answers.insert(id, waiter);
        Ok(Waiting { shared: self, id, dispatch })
    }

    /// Say `event`, unless the connection ended: [`Event::Ended`] is the last
    /// event said.
    fn publish(&self, event: Event) {
        let routes = lock(&self.routes);
        if routes.ended.is_none() {
            let _ = self.events.send(event);
        }
    }

    /// Why the connection ended, once it has.
    fn why_ended(&self) -> String {
        lock(&self.routes).ended.clone().unwrap_or_else(|| "the connection ended".to_owned())
    }

    /// Answer request `id` with `result`. A chat or a tunnel it opened is routed
    /// first, so that what follows the answer reaches it, and closed again when
    /// no one takes it.
    fn answer(self: &Arc<Self>, id: u64, result: Result<Response, Failure>) {
        let mut routes = lock(&self.routes);
        let Some(waiter) = routes.answers.remove(&id) else {
            drop(routes);
            match result {
                Ok(Response::Chat { chat }) => self.abandon_chat(chat),
                Ok(Response::Tunnel { tunnel }) => self.abandon_tunnel(tunnel),
                _ => {}
            }
            return;
        };
        let answer = match (result, waiter.opening) {
            (Ok(Response::Chat { chat }), Some(Opening::Chat(route))) => {
                routes.chats.insert(chat, route);
                Ok(Answered::Chat(ChatClaim { chat, shared: Arc::downgrade(self), owned: true }))
            }
            (Ok(Response::Tunnel { tunnel }), Some(Opening::Tunnel(route))) => {
                routes.tunnels.insert(tunnel, route);
                Ok(Answered::Tunnel(TunnelClaim { tunnel, shared: Arc::downgrade(self) }))
            }
            (result, _) => result.map(Answered::Response),
        };
        drop(routes);
        let _ = waiter.answer.send(answer);
    }

    /// Hand `frame` to chat `chat`, unless no chat takes it. A chat whose
    /// client is gone, or fell [`CHAT_BACKLOG`] behind, ends.
    fn deliver(&self, chat: u64, frame: String) {
        let routes = lock(&self.routes);
        let Some(route) = routes.chats.get(&chat) else {
            return;
        };
        let size = frame.len();
        let behind = route.backlog.fetch_add(size, Ordering::AcqRel) + size > CHAT_BACKLOG;
        if behind {
            tracing::warn!(chat, "a chat's client fell too far behind its frames, so the chat ends");
        }
        if !behind && route.frames.send(frame).is_ok() {
            return;
        }
        drop(routes);
        self.abandon_chat(chat);
    }

    /// No one holds chat `chat` any more: its route goes, and code-code there
    /// is told to close it, ahead of what waits to go. When even that can't
    /// wait, the connection ends, which closes every chat there.
    fn abandon_chat(&self, chat: u64) {
        let route = lock(&self.routes).chats.remove(&chat);
        drop(route);
        self.close_now(protocol::close_chat(chat));
    }

    /// No one holds tunnel `tunnel` any more: as [`Self::abandon_chat`] for a chat.
    fn abandon_tunnel(&self, tunnel: u64) {
        let route = lock(&self.routes).tunnels.remove(&tunnel);
        drop(route);
        self.close_now(protocol::close_tunnel(tunnel));
    }

    /// Say `closing`, that a chat or a tunnel closes, ahead of what waits to go.
    fn close_now(&self, closing: Value) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.control.try_send(closing) {
            self.end("too many chats to close at once".to_owned());
        }
    }

    /// The connection ended, for `why`: what waits fails, the chats and tunnels end, the
    /// reading and writing stop and [`Event::Ended`] says why, once.
    fn end(&self, why: String) {
        let mut routes = lock(&self.routes);
        if routes.ended.is_some() {
            return;
        }
        routes.ended = Some(why.clone());
        routes.watches.clear();
        let answers: Vec<Waiter> = routes.answers.drain().map(|(_, waiter)| waiter).collect();
        let chats: Vec<ChatRoute> = routes.chats.drain().map(|(_, route)| route).collect();
        let tunnels: Vec<TunnelRoute> = routes.tunnels.drain().map(|(_, route)| route).collect();
        drop(routes);
        drop((answers, chats));
        for tunnel in tunnels {
            let _ = tunnel.send(Tunnelled::Ended(why.clone()));
        }
        self.in_flight.close();
        self.stop.cancel();
        let _ = self.events.send(Event::Ended(why));
    }
}

/// The other code-code's welcome, the first thing it says.
async fn welcome<R>(frames: &mut FramedRead<R, Codec>) -> Result<Welcome>
where
    R: AsyncRead + Unpin,
{
    let first = frames.next().await.ok_or_else(|| anyhow!("the connection ended before code-code there answered"))??;
    match protocol::decode(first)? {
        ServerMessage::Welcome(welcome) => Ok(welcome),
        ServerMessage::Dismissed(dismissal) => Err(TurnedAway(dismissal).into()),
        _ => bail!("code-code there said something else than its welcome"),
    }
}

/// Say what `control` and `outgoing` bring to the other side until the
/// connection ends, `control` first, ending it when the other side can't be
/// written to. A request is written only when claimed; a message is written
/// whole or the connection ends: nothing follows a message cut short. Once the
/// connection has ended, nothing more is written, not even what was cut short.
async fn write<W>(mut output: W, mut outgoing: mpsc::Receiver<Outgoing>, mut control: mpsc::Receiver<Value>, shared: Arc<Shared>)
where
    W: AsyncWrite + Unpin,
{
    let mut codec = Codec::default();
    let mut bytes = BytesMut::new();
    loop {
        let next = tokio::select! {
            biased;
            () = shared.stop.cancelled() => return,
            Some(message) = control.recv() => Outgoing::Message(message),
            next = outgoing.recv() => match next {
                Some(next) => next,
                None => return,
            },
        };
        bytes.clear();
        let deadline = match next {
            Outgoing::Message(message) => {
                if let Err(err) = codec.encode(message, &mut bytes) {
                    shared.end(format!("couldn't say a message: {err}"));
                    return;
                }
                Instant::now() + STALL
            }
            Outgoing::Request { id, message, dispatch } => {
                if dispatch.given_up() {
                    continue;
                }
                if let Err(err) = codec.encode(message, &mut bytes) {
                    dispatch.give_up();
                    shared.answer(id, Err(Failure::Refused(format!("couldn't say the request: {err}"))));
                    continue;
                }
                if !dispatch.claim() {
                    continue;
                }
                dispatch.deadline
            }
        };
        let written = tokio::select! {
            biased;
            () = shared.stop.cancelled() => return,
            written = write_all(&mut output, &bytes, deadline) => written,
        };
        if let Err(why) = written {
            shared.end(why);
            return;
        }
    }
}

/// Write all of `bytes` to `output`, and flush them, by `deadline`.
async fn write_all<W>(output: &mut W, bytes: &[u8], deadline: Instant) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    let writing = async {
        output.write_all(bytes).await?;
        output.flush().await
    };
    match tokio::time::timeout_at(deadline, writing).await {
        Err(_) => Err("the connection stalled: code-code there didn't take a message in time".to_owned()),
        Ok(Err(err)) => Err(format!("the connection failed: {err}")),
        Ok(Ok(())) => Ok(()),
    }
}

/// Route what comes from the other side until the connection ends, then end
/// it for why it did. An answer that doesn't read fails its request; anything
/// else that doesn't read ends the connection, which no longer says what it means.
async fn read<R>(mut frames: FramedRead<R, Codec>, shared: Arc<Shared>)
where
    R: AsyncRead + Unpin,
{
    let why = loop {
        let next = tokio::select! {
            biased;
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
                shared.answer(id, Err(Failure::Unreadable(format!("code-code there answered something unreadable: {err}"))));
                continue;
            }
            (Err(err), None) => break format!("code-code there said something unreadable: {err}"),
        };
        match message {
            ServerMessage::Response { id, result } => shared.answer(id, result.map_err(Failure::Refused)),
            ServerMessage::Navigate { watch, path, line, column } => lock(&shared.routes).watches.navigated(watch, (path, line, column)),
            ServerMessage::TerminalFrame { watch, frame } => {
                if let Err(why) = lock(&shared.routes).watches.heard_frame(watch, frame) {
                    break why;
                }
            }
            ServerMessage::Projects(projects) => shared.publish(Event::Projects(projects)),
            ServerMessage::Machines(machines) => shared.publish(Event::Machines(machines)),
            ServerMessage::Load(load) => shared.publish(Event::Load(load)),
            ServerMessage::Callers(callers) => shared.publish(Event::Callers(callers)),
            ServerMessage::TestMachine(is_one) => shared.publish(Event::TestMachine(is_one)),
            ServerMessage::Dismissed(dismissal) => {
                shared.publish(Event::Dismissed(dismissal));
                break TurnedAway(dismissal).to_string();
            }
            ServerMessage::Tunnelled { tunnel, message } => {
                if let Some(route) = lock(&shared.routes).tunnels.get(&tunnel) {
                    let _ = route.send(Tunnelled::Message(message));
                }
            }
            ServerMessage::TunnelAsks { tunnel, prompt, secret } => {
                if let Some(route) = lock(&shared.routes).tunnels.get(&tunnel) {
                    let _ = route.send(Tunnelled::Asks { prompt, secret });
                }
            }
            ServerMessage::TunnelEnded { tunnel, reason, .. } => {
                let route = lock(&shared.routes).tunnels.remove(&tunnel);
                if let Some(route) = route {
                    let _ = route.send(Tunnelled::Ended(reason));
                }
            }
            ServerMessage::ChatFrame { chat, frame } => shared.deliver(chat, frame),
            ServerMessage::ChatEnded { chat } => {
                let route = lock(&shared.routes).chats.remove(&chat);
                drop(route);
            }
            ServerMessage::Update { .. } | ServerMessage::Closed { .. } => {}
            ServerMessage::Welcome { .. }
            | ServerMessage::DiskChanged { .. }
            | ServerMessage::OpenUrl(_)
            | ServerMessage::CopyToClipboard(_)
            | ServerMessage::Notice { .. }
            | ServerMessage::WindowCall { .. }
            | ServerMessage::TestsHeard { .. }
            | ServerMessage::Stopping
            | ServerMessage::Error { .. } => {}
        }
    };
    shared.end(why);
}

fn lock(routes: &Mutex<Routes>) -> std::sync::MutexGuard<'_, Routes> {
    routes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
