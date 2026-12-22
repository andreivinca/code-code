//! A connection to another machine's code-code (`code-code --remote-stdio`), over
//! any byte stream: the handshake, requests and their answers, the project list
//! as it changes, and chats with the agent-chat host there ([`crate::chat`]).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::view::{Form, FormValues};
use code_code_core::plugin::{PreparedThread, ThreadChoices};
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{self as protocol, ClientMessage, Listing, Request, Response, ServerMessage};
use bytes::BytesMut;
use code_code_core::terminal::{TerminalScreen, TerminalSize};
use code_code_core::workspace::{Reply, TerminalAction};
use tokio::sync::watch;
use futures::{SinkExt as _, StreamExt as _};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::Instant;
use tokio_util::codec::{Encoder as _, FramedRead, FramedWrite};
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

/// What the other code-code said of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Welcome {
    /// Its version, for people.
    pub version: String,
    /// The computer it runs on (`me@workpc`).
    pub computer: String,
    /// The home folder there, where the Lead's agents work; `None` when it has none.
    pub home: Option<PathBuf>,
    /// The warning to show when it speaks another protocol than this app
    /// ([`protocol::mismatch`]): connected all the same.
    pub mismatch: Option<String>,
    /// The protocol it speaks; `None` from code-codes older than the number.
    pub protocol: Option<u32>,
    /// The forms its plugins make projects from (a SQL server's), by the kind of project.
    pub forms: Vec<(String, Form)>,
    /// How its plugins' projects are drawn.
    pub looks: Vec<KindLook>,
}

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
    /// The closings of chats no one took, which go ahead of what waits in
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
    navigation: HashMap<u64, watch::Sender<Option<(PathBuf, usize, usize)>>>,
    terminals: HashMap<u64, watch::Sender<Option<(TerminalSize, TerminalScreen)>>>,
    /// The open chats, each taking the host's frames.
    chats: HashMap<u64, ChatRoute>,
    /// Why the connection ended, once it has.
    ended: Option<String>,
}

/// Only the latest requested source location matters if rendering falls behind.
pub struct NavigationWatch {
    session: Session,
    id: u64,
    locations: watch::Receiver<Option<(PathBuf, usize, usize)>>,
}

impl NavigationWatch {
    pub async fn next_location(&mut self) -> Option<(PathBuf, usize, usize)> {
        self.locations.changed().await.ok()?;
        self.locations.borrow_and_update().clone()
    }
}

impl Drop for NavigationWatch {
    fn drop(&mut self) {
        lock(&self.session.inner.shared.routes).navigation.remove(&self.id);
        let message = protocol::encode(&ClientMessage::UnwatchNavigation { watch: self.id }).expect("numeric watch id");
        if let Err(mpsc::error::TrySendError::Full(_)) = self.session.inner.outgoing.try_send(Outgoing::Message(message)) {
            self.session.inner.shared.end("The navigation connection stalled".into());
        }
    }
}

/// A live view of a single terminal. The reader applies every delta, so a
/// slow renderer can skip frames without losing changes or building a queue.
pub struct TerminalWatch {
    session: Session,
    id: u64,
    frames: watch::Receiver<Option<(TerminalSize, TerminalScreen)>>,
    input: mpsc::Sender<TerminalAction>,
    writing: tokio::task::JoinHandle<Result<()>>,
}

impl TerminalWatch {
    pub async fn next_frame(&mut self) -> Result<Option<(TerminalSize, TerminalScreen)>> {
        tokio::select! {
            biased;
            frame = self.frames.changed() => {
                frame.context("The terminal connection ended")?;
                Ok(self.frames.borrow_and_update().clone())
            }
            result = &mut self.writing => {
                result??;
                bail!("The terminal input stream ended")
            }
        }
    }

    pub fn input(&self) -> mpsc::Sender<TerminalAction> {
        self.input.clone()
    }

    /// Keep input ordered, with several requests in flight to avoid waiting
    /// a network round trip between keystrokes.
    async fn write(session: Session, watch: u64, mut actions: mpsc::Receiver<TerminalAction>) -> Result<()> {
        let mut pending = futures::stream::FuturesOrdered::new();
        loop {
            tokio::select! {
                result = pending.next(), if !pending.is_empty() => {
                    match result.unwrap()? {
                        Response::Reply(Reply::Done) => {}
                        other => return Err(unexpected(&other)),
                    }
                }
                action = actions.recv(), if pending.len() < 8 => {
                    let Some(action) = action else {
                        return Ok(());
                    };
                    pending.push_back(session.request(Request::TerminalInput { watch, action }));
                }
            }
        }
    }
}

impl Drop for TerminalWatch {
    fn drop(&mut self) {
        self.writing.abort();
        lock(&self.session.inner.shared.routes).terminals.remove(&self.id);
        // Use the ordinary FIFO so cancellation cannot overtake the watch.
        let message = protocol::encode(&ClientMessage::UnwatchTerminal { watch: self.id }).expect("numeric watch id");
        if let Err(mpsc::error::TrySendError::Full(_)) = self.session.inner.outgoing.try_send(Outgoing::Message(message)) {
            self.session.inner.shared.end("The terminal connection stalled".into());
        }
    }
}

/// A request waiting for its answer.
struct Waiter {
    answer: oneshot::Sender<Answer>,
    /// For a chat being opened: where its frames go, routed as its answer
    /// comes, before the frames that follow the answer.
    chat: Option<ChatRoute>,
}

/// What comes back for a request.
type Answer = Result<Answered, Failure>;

/// An answer of the other side.
enum Answered {
    Response(Response),
    /// The chat a request opened there, routed already.
    Chat(ChatClaim),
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
    /// Say hello over `stream` and wait for the other code-code's welcome. Must run
    /// within a tokio runtime, where the connection's reading and writing go on.
    /// With another protocol it connects all the same, [`Welcome::mismatch`] saying so.
    pub async fn connect<S>(stream: S) -> Result<(Session, mpsc::UnboundedReceiver<Event>)>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (input, output) = tokio::io::split(stream);
        let mut frames_in = FramedRead::new(input, Codec::default());
        let mut frames_out = FramedWrite::new(output, Codec::default());
        frames_out.send(protocol::hello()).await.context("couldn't say hello")?;
        let welcome = tokio::time::timeout(HANDSHAKE, welcome(&mut frames_in)).await.map_err(|_| anyhow!("code-code there didn't answer in time"))??;

        let (outgoing, to_send) = mpsc::channel(OUTGOING);
        let (control, to_control) = mpsc::channel(CONTROL);
        let (events, heard) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared { routes: Mutex::default(), events, in_flight: Semaphore::new(IN_FLIGHT), control, stop: CancellationToken::new() });
        tokio::spawn(write(frames_out.into_inner(), to_send, to_control, shared.clone()));
        tokio::spawn(read(frames_in, shared.clone()));
        let inner = Inner { welcome, outgoing, next_id: AtomicU64::new(1), shared };
        Ok((Session { inner: Arc::new(inner) }, heard))
    }

    /// What the other code-code said of itself.
    pub fn welcome(&self) -> &Welcome {
        &self.inner.welcome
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

    /// Ask `request`, and wait for its answer, as long as such a request may
    /// take. A request that got no answer fails as not sent when it never
    /// left, else with [`OutcomeUnknown`].
    pub async fn request(&self, request: Request) -> Result<Response> {
        match self.ask(request, None).await? {
            Answered::Response(response) => Ok(response),
            Answered::Chat(claim) => Err(unexpected(&Response::Chat { chat: claim.chat })),
        }
    }

    /// Ask `request`, a chat's to open when `chat` routes its frames, and wait
    /// for its answer until its deadline, which holds from now on: through
    /// its turn among the requests, the queue and the writing.
    async fn ask(&self, request: Request, chat: Option<ChatRoute>) -> Result<Answered> {
        let dispatch = Arc::new(Dispatch::new(Instant::now() + deadline(&request)));
        match tokio::time::timeout_at(dispatch.deadline, self.ask_now(request, chat, dispatch.clone())).await {
            Ok(answered) => answered,
            Err(_) => Err(dispatch.failure("code-code there didn't answer in time")),
        }
    }

    async fn ask_now(&self, request: Request, chat: Option<ChatRoute>, dispatch: Arc<Dispatch>) -> Result<Answered> {
        let shared = &self.inner.shared;
        let Ok(_turn) = shared.in_flight.acquire().await else {
            return Err(dispatch.failure(&shared.why_ended()));
        };
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let message = protocol::encode(&ClientMessage::Request { id, request }).context("couldn't say the request")?;
        let (answer, answered) = oneshot::channel();
        let _waiting = shared.wait(id, Waiter { answer, chat }, dispatch.clone()).map_err(|why| dispatch.failure(&why))?;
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

    /// The projects of the other machine's list, as it is now.
    pub async fn list_projects(&self) -> Result<Vec<RemoteProjectInfo>> {
        match self.request(Request::ListProjects).await? {
            Response::Projects(projects) => Ok(projects),
            other => Err(unexpected(&other)),
        }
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

    /// Try `values` of the creation form of `kind` there (connect to a SQL
    /// server from there): what was found.
    pub async fn test_form(&self, kind: String, values: FormValues) -> Result<String> {
        match self.request(Request::TestForm { kind, values }).await? {
            Response::Tested(found) => Ok(found),
            other => Err(unexpected(&other)),
        }
    }

    /// Make a project of `kind` there from `values` of its creation form,
    /// added to its list.
    pub async fn create_project(&self, kind: String, values: FormValues) -> Result<RemoteProjectInfo> {
        match self.request(Request::CreateProject { kind, values }).await? {
            Response::Project(project) => Ok(project),
            other => Err(unexpected(&other)),
        }
    }

    /// Read original bytes without attaching to the workspace or creating a tab.
    pub async fn read_bytes(&self, project: PathBuf, thread: Option<(String, u64)>, path: PathBuf) -> Result<Vec<u8>> {
        let path = path.to_str().context("Expected a UTF-8 path")?;
        protocol::files::read_bytes(path, |mut args| async move {
            args["project"] = serde_json::json!(project);
            match thread {
                Some((id, revision)) => self.thread_tool(project, id, revision, "read_file", args).await,
                None => self.tool("read_file", args).await,
            }
        }).await
    }

    /// Run the MCP tool `name` there with `args`: what it answered.
    pub async fn tool(&self, name: &str, args: Value) -> Result<Value> {
        match self.request(Request::Tool { name: name.to_owned(), args }).await? {
            Response::Tool(value) => Ok(value),
            other => Err(unexpected(&other)),
        }
    }

    /// Run the MCP tool `name` there with `args`, on the workspace thread
    /// `thread` of the chat of the project at `project` works in, as the chat's
    /// host there says, while it still works where it did at `revision`: what it
    /// answered. Fails without asking when code-code there is too old to check that.
    pub async fn thread_tool(&self, project: PathBuf, thread: String, revision: u64, name: &str, args: Value) -> Result<Value> {
        if !protocol::validates_threads(self.welcome().protocol) {
            bail!("code-code {} there is too old to act on a chat thread's workspace: update it there", self.welcome().version);
        }
        let request = Request::ThreadTool { project_path: project, thread_id: thread, name: name.to_owned(), args, expected_revision: Some(revision) };
        match self.request(request).await? {
            Response::Tool(value) => Ok(value),
            other => Err(unexpected(&other)),
        }
    }

    /// What a person's new thread of the chat of the project at `project` is made
    /// with, as the project's plugin there proposes it, in the words of code-code's
    /// chat adapter. Fails without asking when code-code there is too old to say.
    pub async fn new_thread(&self, project: PathBuf) -> Result<Value> {
        if !protocol::shows_threads(self.welcome().protocol) {
            bail!("code-code {} there is too old to make a chat thread in a project's workspace: update it there", self.welcome().version);
        }
        match self.request(Request::NewThread { project_path: project }).await? {
            Response::NewThread(value) => Ok(value),
            other => Err(unexpected(&other)),
        }
    }

    /// The workspaces a new thread of the chat of the project at `project` can
    /// work in, as the project's plugin there offers them now; `None` when
    /// code-code there is too old to list them, which only proposes its default
    /// ([`Session::new_thread`]).
    pub async fn thread_choices(&self, project: PathBuf) -> Result<Option<ThreadChoices>> {
        if !protocol::validates_threads(self.welcome().protocol) {
            return Ok(None);
        }
        match self.request(Request::ThreadChoices { project_path: project }).await? {
            Response::ThreadChoices(choices) => Ok(Some(choices)),
            other => Err(unexpected(&other)),
        }
    }

    /// The workspace of a person's new thread of the chat of the project at
    /// `project`, of the choice `choice`, set up there with `values` of its form.
    pub async fn configure_thread(&self, project: PathBuf, choice: String, values: FormValues) -> Result<PreparedThread> {
        if !protocol::validates_threads(self.welcome().protocol) {
            bail!("code-code {} there is too old to set up a chat thread's workspace: update it there", self.welcome().version);
        }
        match self.request(Request::ConfigureThread { project_path: project, choice, values }).await? {
            Response::PreparedThread(prepared) => Ok(prepared),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn watch_navigation(&self, path: PathBuf, thread: Option<(String, u64)>) -> Result<NavigationWatch> {
        anyhow::ensure!(self.welcome().protocol >= Some(protocol::PRIVATE_EDITORS), "Update code-code to follow file navigation");
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, locations) = watch::channel(None);
        lock(&self.inner.shared.routes).navigation.insert(id, sender);
        let view = NavigationWatch { session: self.clone(), id, locations };
        match self.request(Request::WatchNavigation { watch: id, path, thread }).await? {
            Response::Reply(Reply::Done) => Ok(view),
            other => Err(unexpected(&other)),
        }
    }

    pub async fn watch_terminal(&self, path: PathBuf, thread: Option<(String, u64)>, tab: String) -> Result<TerminalWatch> {
        anyhow::ensure!(self.welcome().protocol >= Some(protocol::TERMINAL_WATCH), "Update code-code on the computer to use interactive terminals");
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, frames) = watch::channel(None);
        lock(&self.inner.shared.routes).terminals.insert(id, sender);
        let (input, actions) = mpsc::channel(256);
        let writing = tokio::spawn(TerminalWatch::write(self.clone(), id, actions));
        let view = TerminalWatch { session: self.clone(), id, frames, input, writing };
        match self.request(Request::WatchTerminal { watch: id, path, thread, tab }).await? {
            Response::Reply(Reply::Done) => Ok(view),
            other => Err(unexpected(&other)),
        }
    }

    /// Connect to the agent-chat host there, starting it when none runs: the
    /// chat opened, whose frames come through what is returned from now on.
    pub(crate) async fn open_chat_route(&self) -> Result<(ChatClaim, ChatFrames)> {
        let (route, frames) = chat_route();
        match self.ask(Request::OpenChat, Some(route)).await? {
            Answered::Chat(claim) => Ok((claim, frames)),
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

    /// Answer request `id` with `result`. A chat it opened is routed first,
    /// so that the frames that follow the answer reach the chat, and closed
    /// again when no one takes it.
    fn answer(self: &Arc<Self>, id: u64, result: Result<Response, Failure>) {
        let mut routes = lock(&self.routes);
        let Some(waiter) = routes.answers.remove(&id) else {
            drop(routes);
            if let Ok(Response::Chat { chat }) = result {
                self.abandon_chat(chat);
            }
            return;
        };
        let opened = match (&result, waiter.chat) {
            (Ok(Response::Chat { chat }), Some(route)) => {
                routes.chats.insert(*chat, route);
                Some(*chat)
            }
            _ => None,
        };
        drop(routes);
        let answer = match opened {
            Some(chat) => Ok(Answered::Chat(ChatClaim { chat, shared: Arc::downgrade(self), owned: true })),
            None => result.map(Answered::Response),
        };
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
        if let Err(mpsc::error::TrySendError::Full(_)) = self.control.try_send(protocol::close_chat(chat)) {
            self.end("too many chats to close at once".to_owned());
        }
    }

    /// The connection ended, for `why`: what waits fails, the chats end, the
    /// reading and writing stop and [`Event::Ended`] says why, once.
    fn end(&self, why: String) {
        let mut routes = lock(&self.routes);
        if routes.ended.is_some() {
            return;
        }
        routes.ended = Some(why.clone());
        routes.terminals.clear();
        routes.navigation.clear();
        let answers: Vec<Waiter> = routes.answers.drain().map(|(_, waiter)| waiter).collect();
        let chats: Vec<ChatRoute> = routes.chats.drain().map(|(_, route)| route).collect();
        drop(routes);
        drop((answers, chats));
        self.in_flight.close();
        self.stop.cancel();
        let _ = self.events.send(Event::Ended(why));
    }
}

/// How long `request` waits for its answer.
fn deadline(request: &Request) -> Duration {
    match request {
        Request::Tool { .. }
        | Request::ThreadTool { .. }
        | Request::NewThread { .. }
        | Request::ThreadChoices { .. }
        | Request::ConfigureThread { .. }
        | Request::OpenChat
        | Request::OpenProject { .. }
        | Request::WatchTerminal { .. }
        | Request::WatchNavigation { .. }
        | Request::Attach { .. }
        | Request::AttachThread { .. }
        | Request::Command { .. }
        | Request::OpenTunnel { .. }
        | Request::TestForm { .. }
        | Request::CreateProject { .. }
        | Request::CloseReviewed { .. }
        | Request::EditProject { .. } => SLOW_ANSWER,
        Request::ListProjects
        | Request::TerminalInput { .. }
        | Request::EditForm { .. }
        | Request::WatchProjects
        | Request::CloseProject { .. }
        | Request::ReviewClose { .. }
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
    let ServerMessage::Welcome { version, computer, home, protocol, forms, looks, .. } = protocol::decode(first)? else {
        bail!("code-code there said something else than its welcome");
    };
    let mismatch = protocol::mismatch(&version, protocol);
    Ok(Welcome { version, computer, home, mismatch, protocol, forms, looks })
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
            ServerMessage::Navigate { watch, path, line, column } => {
                if let Some(to) = lock(&shared.routes).navigation.get(&watch) {
                    to.send_replace(Some((path, line, column)));
                }
            }
            ServerMessage::TerminalFrame { watch, frame } => {
                let routes = lock(&shared.routes);
                let Some(sender) = routes.terminals.get(&watch) else {
                    continue;
                };
                match frame {
                    Some((size, delta)) => {
                        let mut valid = true;
                        sender.send_modify(|current| {
                            let (grid, screen) = current.get_or_insert_with(|| (size, TerminalScreen::default()));
                            *grid = size;
                            valid = delta.lines == size.lines && delta.lines <= u16::MAX as usize && delta.apply(screen).is_ok();
                        });
                        if !valid {
                            break "Invalid terminal update".to_owned();
                        }
                    }
                    None => { sender.send_replace(None); }
                }
            }
            ServerMessage::Projects(projects) => shared.publish(Event::Projects(projects)),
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
    use code_code_remote_protocol::PROTOCOL;
    use serde_json::json;
    use std::path::Path;
    use tokio::io::{AsyncReadExt as _, DuplexStream};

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
    async fn terminal_keeps_changes_between_paints_and_unsubscribes_on_drop() {
        use code_code_core::terminal::ScreenLine;
        use protocol::screen::ScreenDelta;

        let (session, _, mut server) = connected().await;
        let opening = tokio::spawn(async move {
            session.watch_terminal("/project".into(), Some(("thread".into(), 5)), "terminal:1".into()).await.unwrap()
        });
        let request = server.next().await;
        let id = request["Request"]["id"].as_u64().unwrap();
        let watch = request["Request"]["request"]["WatchTerminal"]["watch"].as_u64().unwrap();
        assert_eq!(request["Request"]["request"]["WatchTerminal"]["thread"], json!(["thread", 5]));
        let size = TerminalSize { lines: 2, ..Default::default() };
        let mut screen = TerminalScreen::default();
        for (row, text) in ["first", "second"].into_iter().enumerate() {
            let old = screen.clone();
            screen.lines.resize_with(2, ScreenLine::default);
            screen.lines[row].text = text.into();
            let delta = ScreenDelta::between(&old, &screen);
            server.say(protocol::encode(&ServerMessage::TerminalFrame { watch, frame: Some((size, delta)) }).unwrap()).await;
        }
        server.say(protocol::encode(&ServerMessage::Response { id, result: Ok(Response::Reply(Reply::Done)) }).unwrap()).await;
        let mut view = opening.await.unwrap();
        assert_eq!(view.next_frame().await.unwrap(), Some((size, screen)));
        let keep = view.session.clone();
        drop(view);
        assert_eq!(server.next().await, json!({"UnwatchTerminal": {"watch": watch}}));
        assert!(lock(&keep.inner.shared.routes).terminals.is_empty());
    }

    #[tokio::test]
    async fn the_welcome_says_who_is_there() {
        let (session, _, _server) = connected().await;
        assert_eq!(session.welcome(), &Welcome { version: "0.0.25".into(), computer: "me@workpc".into(), home: Some("/home/me".into()), mismatch: None, protocol: Some(PROTOCOL), forms: Vec::new(), looks: Vec::new() });
    }

    #[tokio::test]
    async fn another_protocol_connects_with_a_warning() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (input, output) = tokio::io::split(theirs);
        let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
        let connecting = tokio::spawn(Session::connect(ours));
        server.next().await;
        server.say(welcome(Some(PROTOCOL + 1))).await;
        let (session, _) = connecting.await.unwrap().unwrap();
        let mismatch = session.welcome().mismatch.clone().unwrap();
        assert!(mismatch.contains(&format!("protocol {}", PROTOCOL + 1)));
    }

    #[tokio::test]
    async fn a_code_code_that_cannot_check_where_a_thread_works_is_asked_nothing_of_its_workspace() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (input, output) = tokio::io::split(theirs);
        let mut server = Server { heard: FramedRead::new(input, Codec::default()), says: FramedWrite::new(output, Codec::default()) };
        let connecting = tokio::spawn(Session::connect(ours));
        server.next().await;
        server.say(welcome(Some(1))).await;
        let (session, _) = connecting.await.unwrap().unwrap();
        let refused = session.thread_tool("/src/shop".into(), "t1".into(), 1, "get_git_changes", json!({})).await.unwrap_err();
        assert!(refused.to_string().contains("too old"), "{refused:#}");
        session.close();
        assert!(server.heard.next().await.is_none(), "the request went to the older code-code");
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
        assert!(session.has_ended(), "a request failed by the end found the session going on");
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

    /// A chat frame larger than the stream holds: the writer waits in it
    /// until the server reads.
    fn blocking_frame() -> Value {
        protocol::chat(1, "a".repeat(200_000))
    }

    /// Whether the server hears nothing more for a while.
    async fn hears_nothing(server: &mut Server) -> bool {
        tokio::time::timeout(SOON, server.next()).await.is_err()
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_out_of_time_before_it_was_written_is_never_written() {
        let (session, _, mut server) = connected().await;
        session.send(blocking_frame()).await.unwrap();
        let reverting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("revert_git_changes", json!({ "paths": ["a.rs"] })).await }
        });
        let failed = reverting.await.unwrap().unwrap_err();
        assert!(failed.downcast_ref::<OutcomeUnknown>().is_none(), "{failed}");
        assert!(failed.to_string().contains("wasn't sent"), "{failed}");
        assert!(lock(&session.inner.shared.routes).answers.is_empty());

        assert!(server.next().await.get("Chat").is_some());
        let listing = tokio::spawn(async move { session.list_directory(None).await });
        let id = server.asked(json!({ "ListDirectory": { "path": null } })).await;
        server.say(json!({ "Response": { "id": id, "result": { "Err": "no home" } } })).await;
        assert_eq!(listing.await.unwrap().unwrap_err().to_string(), "no home");
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_given_up_before_it_was_written_is_never_written() {
        let (session, _, mut server) = connected().await;
        session.send(blocking_frame()).await.unwrap();
        let reverting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("revert_git_changes", json!({ "paths": ["a.rs"] })).await }
        });
        tokio::task::yield_now().await;
        assert_eq!(lock(&session.inner.shared.routes).answers.len(), 1, "the request isn't waiting yet");
        reverting.abort();
        assert!(reverting.await.unwrap_err().is_cancelled());
        assert!(server.next().await.get("Chat").is_some());
        let listing = tokio::spawn(async move { session.list_directory(None).await });
        server.asked(json!({ "ListDirectory": { "path": null } })).await;
        drop(listing);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_written_and_never_answered_has_an_unknown_outcome() {
        let (session, _, mut server) = connected().await;
        let reverting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("revert_git_changes", json!({ "paths": ["a.rs"] })).await }
        });
        server.asked(json!({ "Tool": { "name": "revert_git_changes", "args": { "paths": ["a.rs"] } } })).await;
        let failed = reverting.await.unwrap().unwrap_err();
        assert!(failed.downcast_ref::<OutcomeUnknown>().is_some(), "{failed}");
        assert!(hears_nothing(&mut server).await, "the request was asked again");
        let listing = tokio::spawn(async move { session.list_directory(None).await });
        server.asked(json!({ "ListDirectory": { "path": null } })).await;
        drop(listing);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_given_up_while_it_is_written_is_written_whole() {
        let (session, _, mut server) = connected().await;
        let large = json!({ "text": "a".repeat(200_000) });
        let reverting = tokio::spawn({
            let (session, large) = (session.clone(), large.clone());
            async move { session.tool("edit_file", large).await }
        });
        tokio::task::yield_now().await;
        reverting.abort();
        assert!(reverting.await.unwrap_err().is_cancelled());
        server.asked(json!({ "Tool": { "name": "edit_file", "args": large } })).await;
        let listing = tokio::spawn(async move { session.list_directory(None).await });
        server.asked(json!({ "ListDirectory": { "path": null } })).await;
        drop(listing);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_while_a_write_waits_stops_everything_at_once() {
        let (session, mut events, mut server) = connected().await;
        let opening = tokio::spawn({
            let session = session.clone();
            async move { session.open_chat().await }
        });
        let id = server.asked(json!("OpenChat")).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 4 } } } } })).await;
        let mut chat = opening.await.unwrap().unwrap();
        session.send(blocking_frame()).await.unwrap();
        let flooding = tokio::spawn({
            let session = session.clone();
            async move {
                loop {
                    if session.send(protocol::chat(1, "b".into())).await.is_err() {
                        return;
                    }
                }
            }
        });
        let waiting = tokio::spawn({
            let session = session.clone();
            async move { session.tool("get_status", json!({})).await }
        });
        tokio::task::yield_now().await;
        session.close();
        session.close();
        assert!(matches!(events.recv().await, Some(Event::Ended(_))));
        tokio::time::timeout(SOON, session.inner.outgoing.closed()).await.expect("the writer goes on");
        tokio::time::timeout(SOON, flooding).await.expect("a sender still waits for room").unwrap();
        assert!(waiting.await.unwrap().is_err());
        let mut rest = Vec::new();
        tokio::time::timeout(SOON, chat.read_to_end(&mut rest)).await.expect("the chat didn't end").unwrap();
        assert!(events.try_recv().is_err(), "the end was said twice");
        assert!(!matches!(server.heard.next().await, Some(Ok(_))), "the cut frame was finished");
    }

    #[tokio::test(start_paused = true)]
    async fn a_chat_opened_after_its_opener_left_is_closed_there() {
        let (session, _, mut server) = connected().await;
        let opening = tokio::spawn({
            let session = session.clone();
            async move { session.open_chat().await }
        });
        let id = server.asked(json!("OpenChat")).await;
        opening.abort();
        assert!(opening.await.unwrap_err().is_cancelled());
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 31 } } } } })).await;
        assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 31 } }));

        let opening = tokio::spawn(async move { session.open_chat().await });
        let id = server.asked(json!("OpenChat")).await;
        server.say(json!({ "Response": { "id": id, "result": { "Ok": { "Chat": { "chat": 32 } } } } })).await;
        let mut chat = opening.await.unwrap().unwrap();
        server.say(json!({ "ChatFrame": { "chat": 32, "frame": "{}" } })).await;
        let mut length = [0u8; 4];
        chat.read_exact(&mut length).await.unwrap();
        assert_eq!(u32::from_be_bytes(length), 2);
    }

    /// A chat answered to request `id`, which waits for it from now on, and
    /// the answer, delivered.
    fn opened(session: &Session, id: u64, chat: u64) -> (Waiting<'_>, oneshot::Receiver<Answer>) {
        let (route, _frames) = chat_route();
        let (answer, answered) = oneshot::channel();
        let dispatch = Arc::new(Dispatch::new(Instant::now() + SOON));
        let waiting = session.inner.shared.wait(id, Waiter { answer, chat: Some(route) }, dispatch).unwrap();
        session.inner.shared.answer(id, Ok(Response::Chat { chat }));
        (waiting, answered)
    }

    #[tokio::test(start_paused = true)]
    async fn a_chat_answered_and_never_taken_is_closed_there() {
        let (session, _, mut server) = connected().await;
        let (waiting, answered) = opened(&session, 77, 9);
        assert!(lock(&session.inner.shared.routes).chats.contains_key(&9));
        drop(waiting);
        drop(answered);
        assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 9 } }));
        assert!(!lock(&session.inner.shared.routes).chats.contains_key(&9));
    }

    #[tokio::test(start_paused = true)]
    async fn the_closing_of_a_chat_no_one_took_goes_ahead_of_a_full_queue() {
        let (session, _, mut server) = connected().await;
        session.send(blocking_frame()).await.unwrap();
        let flooding = tokio::spawn({
            let session = session.clone();
            async move {
                for _ in 0..OUTGOING + 8 {
                    let _ = session.send(protocol::chat(1, "b".into())).await;
                }
            }
        });
        tokio::task::yield_now().await;
        session.inner.shared.answer(99, Ok(Response::Chat { chat: 5 }));
        assert!(server.next().await.get("Chat").is_some());
        assert_eq!(server.next().await, json!({ "CloseChat": { "chat": 5 } }));
        flooding.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn too_many_chats_to_close_end_the_session() {
        let (session, mut events, _server) = connected().await;
        session.send(blocking_frame()).await.unwrap();
        tokio::task::yield_now().await;
        for chat in 0..=CONTROL as u64 {
            session.inner.shared.answer(1000 + chat, Ok(Response::Chat { chat }));
        }
        assert!(matches!(events.recv().await, Some(Event::Ended(why)) if why.contains("too many chats")));
    }

    /// A request the other side takes a byte at a time ends the session by the
    /// request's deadline, not one wait per byte later.
    #[tokio::test(start_paused = true)]
    async fn a_request_taken_too_slowly_ends_the_session_by_its_deadline() {
        let (session, _, mut server) = connected().await;
        let sending = tokio::spawn({
            let session = session.clone();
            async move { session.tool("edit_file", json!({ "text": "a".repeat(200_000) })).await }
        });
        let mut byte = [0; 1];
        server.heard.get_mut().read_exact(&mut byte).await.unwrap();
        assert_eq!(byte, [b'C']);
        for _ in 0..4 {
            tokio::time::advance(STALL / 2).await;
            tokio::task::yield_now().await;
            if session.has_ended() {
                break;
            }
            server.heard.get_mut().read_exact(&mut byte).await.unwrap();
            tokio::task::yield_now().await;
        }
        assert!(sending.await.unwrap().unwrap_err().is::<OutcomeUnknown>());
        assert!(session.has_ended(), "the other side still holds the writer past the request's deadline");
    }

    /// A project list that comes as the session closes is said before its
    /// end, or not at all.
    #[tokio::test(start_paused = true)]
    async fn ended_is_the_last_event_even_with_a_project_list_ready() {
        for _ in 0..64 {
            let (session, mut events, mut server) = connected().await;
            server.say(json!({ "Projects": [] })).await;
            session.close();
            drop(session);
            let mut ended = false;
            while let Some(event) = events.recv().await {
                assert!(!ended, "received {event:?} after Ended");
                ended = matches!(event, Event::Ended(_));
            }
            assert!(ended);
        }
    }
}
