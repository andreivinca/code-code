//! A machine the phone reaches: its connection, kept up while the app runs
//! and made again when it breaks, what its code-code says (its projects, the
//! machines it added), and the [`Link`] its chats open through. A machine
//! another one added is reached through that one's connection.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_chat_connect::{Link, Linked, Stream, Where};
use agent_chat_ui::host::Runtime;
use anyhow::{Context as _, Result, anyhow};
use code_code_core::events::Question;
use code_code_core::plugin::Capabilities;
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::remote::{Caller, CallerChange, Callers, Dismissal, LoadRefresh, MachineLoad, RemoteProjectInfo};
use code_code_remote_client::ssh::{self, Credentials, DeviceKey, PasswordNeeded, Reached, Untrusted};
use code_code_remote_client::{Event, Session, TurnedAway, calls};
use code_code_remote_protocol::DEFAULT_PROGRAM;
use gpui_kit::{App, AsyncApp, Context, Entity, EventEmitter, Task, WeakEntity};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::assets;
use crate::profiles::Profile;

/// The name the device's key carries in a machine's `authorized_keys`.
const KEY_NAME: &str = "code-code phone";

/// The wait before trying again after the first failure, doubled after each
/// one that follows, up to [`MOST_BACKOFF`].
const FIRST_BACKOFF: Duration = Duration::from_secs(1);

/// The longest wait between tries.
const MOST_BACKOFF: Duration = Duration::from_secs(30);

/// How long after it was asked an answer lets `ssh` in: an SSH server hangs up two
/// minutes after a connection that didn't sign in.
const ANSWERED_WITHIN: Duration = Duration::from_secs(100);

/// How long a chat, or a request, waits for the machine's connection.
const SESSION_WAIT: Duration = Duration::from_secs(30);

/// How the phone reaches a machine's code-code.
pub trait Dial: Send + Sync {
    /// Who the phone says it is to the machines it connects to.
    fn own(&self) -> Caller;

    /// A new connection to the code-code of `profile`'s machine, signed in
    /// with the account's `password` when the machine doesn't know the phone
    /// yet. What the machine says for the user to read meanwhile goes to
    /// `banners`. Fails with [`Untrusted`] when the machine shows another host key
    /// than the one trusted for it, with [`PasswordNeeded`] when it doesn't
    /// let the phone in.
    fn dial(&self, profile: &Profile, password: Option<String>, banners: mpsc::UnboundedSender<String>) -> Pin<Box<dyn Future<Output = Result<Reached>> + Send>>;
}

/// Machines reached over SSH as this device, as the desktop reaches them
/// ([`ssh::connect`]), code-code being on the PATH there ([`DEFAULT_PROGRAM`]).
pub struct SshDial {
    key: Arc<DeviceKey>,
    /// This device, as it says it is to the machines it connects to.
    own: Arc<Caller>,
}

impl SshDial {
    /// Reach machines as the phone `device`, which its `key` tells from other phones.
    pub fn new(key: DeviceKey, device: &str) -> Self {
        let own = Caller { computer: device.to_owned(), identity: Some(key.fingerprint()), phone: true };
        Self { key: Arc::new(key), own: Arc::new(own) }
    }
}

impl Dial for SshDial {
    fn own(&self) -> Caller {
        (*self.own).clone()
    }

    fn dial(&self, profile: &Profile, password: Option<String>, banners: mpsc::UnboundedSender<String>) -> Pin<Box<dyn Future<Output = Result<Reached>> + Send>> {
        let (key, own, target, pinned) = (self.key.clone(), self.own.clone(), profile.target(), profile.fingerprint.clone());
        Box::pin(async move {
            let credentials = Credentials { key: &key, name: KEY_NAME, password: password.as_deref() };
            ssh::connect(&target, credentials, pinned.as_deref(), DEFAULT_PROGRAM, &own, banners).await
        })
    }
}

/// Where a machine's connection is.
#[derive(Clone)]
pub enum Connection {
    Connecting {
        /// What the machine said for the user to read while it signs the
        /// phone in: where to approve it, say.
        banner: Option<String>,
    },
    /// `ssh` asks what only the user can answer, on the machine that added this one, to
    /// reach it: its password.
    Asking {
        question: Question,
        /// Whether it asked the same just before: the answer wasn't right.
        refused: bool,
        /// Since when it waits.
        since: Instant,
    },
    Connected {
        session: Session,
        /// Its code-code's projects, as it last said.
        projects: Vec<RemoteProjectInfo>,
        /// The names of the machines it added, as it last said.
        machines: Vec<String>,
        /// Who connects to it, once it said.
        callers: Option<Callers>,
        /// How busy it is, once it said.
        load: Option<MachineLoad>,
        /// The last time the user asked it to measure that again.
        load_refresh: Option<LoadRefresh>,
    },
    /// The machine showed another host key than the one trusted for it: the
    /// user trusts the new one only once they know why it changed.
    Untrusted(Untrusted),
    /// The machine doesn't know the phone yet: the account's password, once,
    /// signs it in and adds its key there. `refused` when the last one given was wrong.
    PasswordNeeded { refused: bool },
    /// Not reached, for `reason`; tried again by itself when `retrying`.
    Unreachable { reason: String, retrying: bool },
    /// The user disconnected from it: nothing connects to it but them.
    Disconnected,
}

impl Connection {
    pub fn is_online(&self) -> bool {
        matches!(self, Connection::Connected { .. })
    }

    /// Whether the phone is reaching the machine by itself, now or after a wait.
    pub fn is_being_reached(&self) -> bool {
        matches!(self, Connection::Connecting { .. } | Connection::Unreachable { retrying: true, .. })
    }

    /// The link the machine gave to approve the phone at, while it waits for that.
    pub fn approval_link(&self) -> Option<&str> {
        match self {
            Connection::Connecting { banner: Some(banner) } => banner.split_whitespace().find(|word| word.starts_with("https://")),
            _ => None,
        }
    }

    /// The machine's projects; none while it isn't online.
    pub fn projects(&self) -> &[RemoteProjectInfo] {
        match self {
            Connection::Connected { projects, .. } => projects,
            _ => &[],
        }
    }

    /// The names of the machines it added, reached through it; none while it isn't online.
    pub fn machines(&self) -> &[String] {
        match self {
            Connection::Connected { machines, .. } => machines,
            _ => &[],
        }
    }

    /// Who connects to the machine, as it last said; `None` while it isn't online.
    pub fn callers(&self) -> Option<&Callers> {
        match self {
            Connection::Connected { callers, .. } => callers.as_ref(),
            _ => None,
        }
    }

    /// How busy the machine is, as it last said; `None` while it isn't online.
    pub fn load(&self) -> Option<MachineLoad> {
        match self {
            Connection::Connected { load, .. } => *load,
            _ => None,
        }
    }

    /// Whether the user is to see that the machine measures itself again.
    pub fn is_refreshing_load(&self) -> bool {
        matches!(self, Connection::Connected { load_refresh: Some(refresh), .. } if refresh.is_shown())
    }

    /// The folder the machine's Lead works in, its home folder, as the chat names
    /// folders; `None` when it has none, or while it isn't online.
    pub fn lead_home(&self) -> Option<String> {
        match self {
            Connection::Connected { session, .. } => session.welcome().home.as_deref().map(|home| home.to_string_lossy().into_owned()),
            _ => None,
        }
    }
}

/// The machine's host key was trusted on the first connection: the
/// fingerprint to keep for it.
pub struct Pinned(pub String);

/// The machine removed the phone from those that connect to it: it is to be forgotten.
pub struct Removed;

/// How a machine is reached.
enum Route {
    /// Over SSH, as the phone's profile of it says.
    Direct(Direct),
    /// Through the machine that added it, which signs in to it with its own keys.
    Through {
        /// Its id among the phone's machines.
        id: String,
        /// Its name on the machine that added it.
        name: String,
        /// The machine that added it.
        through: Entity<Machine>,
    },
}

/// A machine the user added on the phone.
struct Direct {
    profile: Profile,
    dial: Arc<dyn Dial>,
    /// The host key the machine showed first, while the profile keeps none:
    /// the connections that follow, the password's too, go only to a machine
    /// showing it.
    seen: Option<String>,
}

/// A connection made to a machine's code-code.
struct Dialed {
    session: Session,
    events: mpsc::UnboundedReceiver<Event>,
    /// The host key the machine showed, when the phone signed in to it itself.
    fingerprint: Option<String>,
}

/// A machine the phone reaches, as long as the app runs.
pub struct Machine {
    route: Route,
    /// Where connections run, off the screen's thread.
    runtime: Runtime,
    connection: Connection,
    /// The session chats open through, while connected.
    current: watch::Sender<Option<Session>>,
    /// The kinds of project its code-code opens, as it said when it last connected.
    kinds: Vec<KindLook>,
    /// Whether it is a test machine, as it last said, online or not.
    test_machine: Option<bool>,
    /// What was asked and answered last on the way to the connection being made.
    answered: Option<String>,
    /// The failed tries since the last connection, which make the wait longer.
    failures: u32,
    /// What connects or follows the connection; dropping it stops that.
    task: Option<Task<()>>,
    /// The connections ended so far: what follows one changes the machine
    /// only while no other ended since it was dialed, as dropping `task`
    /// stops it only at its next wait.
    ended: u64,
}

impl Machine {
    /// The machine of `profile`, reached through `dial`, connecting now.
    pub fn new(profile: Profile, dial: Arc<dyn Dial>, runtime: Runtime, cx: &mut Context<Self>) -> Self {
        Self::reached(Route::Direct(Direct { profile, dial, seen: None }), runtime, cx)
    }

    /// The machine `through` added as `name`, `id` among the phone's machines,
    /// connecting now.
    pub fn through(through: Entity<Machine>, id: String, name: String, runtime: Runtime, cx: &mut Context<Self>) -> Self {
        Self::reached(Route::Through { id, name, through }, runtime, cx)
    }

    /// The machine reached by `route`, connecting now.
    fn reached(route: Route, runtime: Runtime, cx: &mut Context<Self>) -> Self {
        let mut machine = Self {
            route,
            runtime,
            connection: Connection::Connecting { banner: None },
            current: watch::Sender::new(None),
            kinds: Vec::new(),
            test_machine: None,
            answered: None,
            failures: 0,
            task: None,
            ended: 0,
        };
        machine.connect(cx);
        machine
    }

    /// Its id among the phone's machines: its profile's, or, for one another
    /// machine added, that one's id and its name there ([`code_code_core::machine_name::joined`]).
    pub fn id(&self) -> &str {
        match &self.route {
            Route::Direct(direct) => &direct.profile.id,
            Route::Through { id, .. } => id,
        }
    }

    pub fn name(&self) -> &str {
        match &self.route {
            Route::Direct(direct) => &direct.profile.name,
            Route::Through { name, .. } => name,
        }
    }

    /// The phone's profile of it; `None` for one another machine added.
    pub fn profile(&self) -> Option<&Profile> {
        match &self.route {
            Route::Direct(direct) => Some(&direct.profile),
            Route::Through { .. } => None,
        }
    }

    /// The name of the machine that added it; `None` for one added on the phone.
    pub fn added_by<'a>(&self, cx: &'a App) -> Option<&'a str> {
        match &self.route {
            Route::Direct(_) => None,
            Route::Through { through, .. } => Some(through.read(cx).name()),
        }
    }

    /// Where it is reached: the account SSH signs in to, or the machine that added it.
    pub fn address(&self, cx: &App) -> String {
        match &self.route {
            Route::Direct(direct) => direct.profile.target().to_string(),
            Route::Through { through, .. } => format!("via {}", through.read(cx).name()),
        }
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// The session the machine is connected through now, if it is.
    pub fn session(&self) -> Option<Session> {
        self.current.borrow().clone()
    }

    /// What its projects of `kind` have, as its code-code said when it last connected:
    /// files alone, while it did not say.
    pub fn capabilities(&self, kind: &str) -> Capabilities {
        self.kinds.iter().find(|known| known.kind == kind).map(|known| known.capabilities).unwrap_or_default()
    }

    /// Whether it could not be reached even when tried again: it may be off for long.
    pub fn stays_away(&self) -> bool {
        self.failures > 1
    }

    /// Where chats find the agents' host of this machine: through whichever
    /// connection is up when they open.
    pub fn place(&self) -> Where {
        let link = MachineLink { current: self.current.subscribe() };
        Where::Linked { machine: Some(self.name().to_owned()), id: Some(self.id().to_owned()), link: Linked(Arc::new(link)) }
    }

    /// The profile changed (a host key trusted, the address edited): connect
    /// with it.
    pub fn set_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        let Route::Direct(direct) = &mut self.route else {
            return;
        };
        direct.profile = profile;
        direct.seen = None;
        self.failures = 0;
        self.connect(cx);
    }

    /// The phone kept `fingerprint`, the host key the machine showed first, as its profile's.
    pub fn kept(&mut self, fingerprint: String) {
        if let Route::Direct(direct) = &mut self.route {
            direct.profile.fingerprint = Some(fingerprint);
            direct.seen = None;
        }
    }

    /// The phone couldn't keep the host key the machine showed first, for
    /// `why`: the connection stops until the user tries again, which tries to
    /// keep the key again. Until then the key stays the one the machine must show.
    pub fn not_kept(&mut self, why: String, cx: &mut Context<Self>) {
        self.end_connection();
        self.connection = Connection::Unreachable { reason: format!("the phone couldn't keep its host key: {why}"), retrying: false };
        cx.notify();
    }

    /// The machine is no longer one the phone reaches, for `reason`: its
    /// connection ends now, and the chats and requests going through it with it.
    pub fn close(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.end_connection();
        self.connection = Connection::Unreachable { reason: reason.to_owned(), retrying: false };
        cx.notify();
    }

    /// The user disconnects from the machine: its connection ends, until they connect again.
    pub fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.end_connection();
        self.connection = Connection::Disconnected;
        cx.notify();
    }

    /// Stop connecting or following the connection, and end the connection there is.
    fn end_connection(&mut self) {
        self.task = None;
        self.ended += 1;
        if let Some(session) = self.current.send_replace(None) {
            session.close();
        }
    }

    /// The app came back to the foreground, or the network changed: a machine
    /// that wasn't reached is tried now.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        if matches!(self.connection, Connection::Unreachable { .. }) {
            self.failures = 0;
            self.connect(cx);
        }
    }

    /// Connect now, dropping the connection there is.
    pub fn connect(&mut self, cx: &mut Context<Self>) {
        self.dial_with(None, cx);
    }

    /// Connect signed in with the account's `password`, which the phone uses
    /// once, to add its key there, and doesn't keep.
    pub fn sign_in(&mut self, password: String, cx: &mut Context<Self>) {
        self.dial_with(Some(password), cx);
    }

    /// Connect now with `password`, if any, dropping the connection there is.
    fn dial_with(&mut self, password: Option<String>, cx: &mut Context<Self>) {
        self.end_connection();
        self.connection = Connection::Connecting { banner: None };
        self.answered = None;
        let (banners, mut said) = mpsc::unbounded_channel();
        let (questions, mut asked) = mpsc::unbounded_channel();
        let mut dialing = self.runtime.spawn(self.dial(password, banners, questions, cx));
        let ended = self.ended;
        self.task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let dialed = loop {
                tokio::select! {
                    Some(banner) = said.recv() => {
                        let _ = this.update(cx, |machine, cx| machine.said(banner, cx));
                    }
                    Some(question) = asked.recv() => {
                        let _ = this.update(cx, |machine, cx| machine.asked(question, cx));
                    }
                    dialed = &mut dialing => {
                        break dialed.map_err(anyhow::Error::from).and_then(|dialed| dialed);
                    }
                }
            };
            let Ok(Some(dialed)) = this.update(cx, |machine, cx| machine.dialed(dialed, cx)) else {
                return;
            };
            follow(Followed { this, ended }, dialed.session, dialed.events, cx).await;
        }));
        cx.notify();
    }

    /// A new connection to the machine by its route: signed in over SSH with
    /// `password`, if any, what it says meanwhile going to `banners`; or through the
    /// machine that added it, once that one is connected, what `ssh` asks there going
    /// to `questions`.
    fn dial(&self, password: Option<String>, banners: mpsc::UnboundedSender<String>, questions: mpsc::UnboundedSender<Question>, cx: &App) -> Pin<Box<dyn Future<Output = Result<Dialed>> + Send>> {
        match &self.route {
            Route::Direct(Direct { profile, dial, seen }) => {
                let profile = Profile { fingerprint: profile.fingerprint.clone().or_else(|| seen.clone()), ..profile.clone() };
                let dialing = dial.dial(&profile, password, banners);
                Box::pin(async move {
                    let Reached { session, events, fingerprint } = dialing.await?;
                    Ok(Dialed { session, events, fingerprint: Some(fingerprint) })
                })
            }
            Route::Through { name, through, .. } => {
                let mut current = through.read(cx).current.subscribe();
                let name = name.clone();
                Box::pin(async move {
                    let (session, events) = connected(&mut current).await.context("the machine that added it")?.connect_through(&name, questions).await?;
                    Ok(Dialed { session, events, fingerprint: None })
                })
            }
        }
    }

    /// The machine said `banner` for the user to read while it signs the phone in.
    fn said(&mut self, banner: String, cx: &mut Context<Self>) {
        self.connection = Connection::Connecting { banner: Some(banner) };
        cx.notify();
    }

    /// `ssh` asks `question` on the machine that added this one, to reach it.
    fn asked(&mut self, question: Question, cx: &mut Context<Self>) {
        let refused = self.answered.as_ref() == Some(&question.prompt);
        self.connection = Connection::Asking { question, refused, since: cx.background_executor().now() };
        cx.notify();
    }

    /// The user answers what is asked of them.
    pub fn answer(&mut self, answer: String, cx: &mut Context<Self>) {
        let Connection::Asking { question, .. } = &self.connection else {
            return;
        };
        question.answer(Some(answer));
        self.answered = Some(question.prompt.clone());
        self.connection = Connection::Connecting { banner: None };
        cx.notify();
    }

    /// The user turns to the machine: what was asked too long ago for its answer to be
    /// taken still is asked again, by a new connection.
    pub fn ask_again(&mut self, cx: &mut Context<Self>) {
        if let Connection::Asking { since, .. } = self.connection
            && cx.background_executor().now().duration_since(since) > ANSWERED_WITHIN
        {
            self.connect(cx);
        }
    }

    /// The dial ended with `dialed`: the connection to follow, if it was made.
    /// The first host key the machine shows, connected or asking for the
    /// password, is the machine's from now on.
    fn dialed(&mut self, dialed: Result<Dialed>, cx: &mut Context<Self>) -> Option<Dialed> {
        cx.notify();
        match dialed {
            Ok(dialed) => {
                if let Some(fingerprint) = &dialed.fingerprint {
                    self.showed(fingerprint, cx);
                }
                Some(dialed)
            }
            Err(err) => {
                if let Some(untrusted) = err.downcast_ref::<Untrusted>() {
                    self.connection = Connection::Untrusted(untrusted.clone());
                } else if let Some(needed) = err.downcast_ref::<PasswordNeeded>() {
                    self.showed(&needed.fingerprint, cx);
                    self.connection = Connection::PasswordNeeded { refused: needed.refused };
                } else if let Some(TurnedAway(dismissal)) = err.downcast_ref::<TurnedAway>() {
                    self.dismissed(*dismissal, cx);
                } else {
                    self.lost(format!("{err:#}"), cx);
                }
                None
            }
        }
    }

    /// The machine showed the host key `fingerprint`: while the profile keeps
    /// none, the one to keep ([`Pinned`]), and to bind the next connections to.
    fn showed(&mut self, fingerprint: &str, cx: &mut Context<Self>) {
        if let Route::Direct(direct) = &mut self.route
            && direct.profile.fingerprint.is_none()
        {
            direct.seen = Some(fingerprint.to_owned());
            cx.emit(Pinned(fingerprint.to_owned()));
        }
    }

    /// The connection came up and its code-code listed `projects` and the `machines` it added.
    fn connected(&mut self, session: Session, projects: Vec<RemoteProjectInfo>, machines: Vec<String>, cx: &mut Context<Self>) {
        self.failures = 0;
        self.kinds = session.welcome().looks.clone();
        assets::learn(&self.kinds);
        self.current.send_replace(Some(session.clone()));
        self.connection = Connection::Connected { session, projects, machines, callers: None, load: None, load_refresh: None };
        cx.notify();
    }

    /// The machine's list of projects changed.
    fn projects_changed(&mut self, changed: Vec<RemoteProjectInfo>, cx: &mut Context<Self>) {
        if let Connection::Connected { projects, .. } = &mut self.connection {
            *projects = changed;
            cx.notify();
        }
    }

    /// The machine's list of the machines it added changed.
    fn machines_changed(&mut self, changed: Vec<String>, cx: &mut Context<Self>) {
        if let Connection::Connected { machines, .. } = &mut self.connection {
            *machines = changed;
            cx.notify();
        }
    }

    /// The machine said who connects to it now.
    fn callers_changed(&mut self, changed: Callers, cx: &mut Context<Self>) {
        if let Connection::Connected { callers, .. } = &mut self.connection {
            *callers = Some(changed);
            cx.notify();
        }
    }

    /// Have the machine do what `change` says about one that connects to it.
    pub fn change_callers(&self, change: CallerChange) -> impl Future<Output = Result<()>> + 'static + use<> {
        self.with_session(|session| async move { session.call(calls::change_callers(change)).await })
    }

    /// Whether the machine is a test machine, as it last said, online or not: it looks the same
    /// while the phone reaches it again.
    pub fn is_test_machine(&self) -> Option<bool> {
        self.test_machine
    }

    /// The machine said whether it is a test machine now.
    fn test_machine_changed(&mut self, is_one: bool, cx: &mut Context<Self>) {
        self.test_machine = Some(is_one);
        cx.notify();
    }

    /// Make the machine a test machine, or no longer one.
    pub fn set_test_machine(&self, on: bool) -> impl Future<Output = Result<()>> + 'static + use<> {
        self.with_session(move |session| async move { session.call(calls::set_test_machine(on)).await })
    }

    /// The machine said how busy it is now.
    fn load_changed(&mut self, changed: MachineLoad, cx: &mut Context<Self>) {
        if let Connection::Connected { load, .. } = &mut self.connection {
            *load = Some(changed);
            cx.notify();
        }
        self.end_load_refresh(cx);
    }

    /// Have the machine measure how busy it is again; what it finds comes as it says it.
    pub fn refresh_load(&mut self, cx: &mut Context<Self>) {
        let Connection::Connected { load_refresh, .. } = &mut self.connection else {
            return;
        };
        *load_refresh = Some(LoadRefresh::start());
        cx.notify();
        let asking = self.with_session(|session| async move { session.call(calls::watch_load()).await });
        cx.spawn(async move |this, cx| {
            if let Err(err) = asking.await {
                tracing::warn!("couldn't ask a machine how busy it is: {err:#}");
                let _ = this.update(cx, |machine, cx| machine.end_load_refresh(cx));
            }
        })
        .detach();
    }

    /// The machine measured itself, or won't: the refresh the user asked for, if any, ends
    /// once it showed for long enough.
    fn end_load_refresh(&mut self, cx: &mut Context<Self>) {
        let Connection::Connected { load_refresh: Some(refresh), .. } = &mut self.connection else {
            return;
        };
        let left = refresh.answer();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(left).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The machine ended the connection for what `dismissal` says: nothing connects to it
    /// again but the user.
    fn dismissed(&mut self, dismissal: Dismissal, cx: &mut Context<Self>) {
        self.current.send_replace(None);
        self.connection = Connection::Unreachable { reason: dismissal.reason(self.name()), retrying: false };
        if dismissal == Dismissal::Removed {
            cx.emit(Removed);
        }
        cx.notify();
    }

    /// The machine wasn't reached, or the connection ended, for `reason`: try
    /// again after a wait that grows with each failure, up to [`MOST_BACKOFF`].
    fn lost(&mut self, reason: String, cx: &mut Context<Self>) {
        self.current.send_replace(None);
        self.connection = Connection::Unreachable { reason, retrying: true };
        let wait = FIRST_BACKOFF.saturating_mul(1 << self.failures.min(5)).min(MOST_BACKOFF);
        self.failures += 1;
        self.task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |machine, cx| machine.connect(cx));
        }));
        cx.notify();
    }

    /// Run `work`, which reads what is there, with the session where
    /// connections run, once there is one (waiting `SESSION_WAIT` at most):
    /// what it gives, or why there was none. Dropping what is returned stops it.
    pub fn with_session<T, F, W>(&self, work: W) -> impl Future<Output = Result<T>> + 'static + use<T, F, W>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
        W: FnOnce(Session) -> F + Send + 'static,
    {
        let mut current = self.current.subscribe();
        let mut running = Stopped(self.runtime.spawn(async move { work(connected(&mut current).await?).await }));
        async move { (&mut running.0).await? }
    }

    /// Run `work`, which changes something there, through `seen`, the session
    /// the user saw what they change through: refused at once unless the
    /// machine is still connected through it, so that what the user confirmed
    /// applies only to what they saw. Once started, it goes on to its end.
    pub fn change<T, F, W>(&self, seen: &Session, work: W) -> impl Future<Output = Result<T>> + 'static + use<T, F, W>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
        W: FnOnce(Session) -> F + Send + 'static,
    {
        let running = match self.session() {
            Some(session) if session == *seen => Ok(self.runtime.spawn(async move { work(session).await })),
            Some(_) => Err(anyhow!("the machine was connected again since: look again before changing it")),
            None => Err(anyhow!("the machine isn't connected")),
        };
        async move { running?.await? }
    }
}

/// Work on the connections' runtime, stopped when dropped.
struct Stopped<T>(JoinHandle<T>);

impl<T> Drop for Stopped<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl EventEmitter<Pinned> for Machine {}

impl EventEmitter<Removed> for Machine {}

/// Watch the projects of the machine's new connection `session`, the machines
/// it added, who connects to it, whether it is a test machine and how busy it is, and follow what it says until it ends.
async fn follow(dialed: Followed, session: Session, mut events: mpsc::UnboundedReceiver<Event>, cx: &mut AsyncApp) {
    let watching = {
        let session = session.clone();
        dialed.this.read_with(cx, |machine, _| machine.runtime.spawn(async move { tokio::join!(session.call(calls::watch_projects()), session.call(calls::watch_machines()), session.call(calls::watch_load()), session.call(calls::watch_callers()), session.call(calls::watch_test_machine())) }))
    };
    let Ok(watching) = watching else {
        return;
    };
    let watched = watching.await.map_err(anyhow::Error::from).and_then(|(projects, machines, load, callers, test_machine)| Ok((projects?, machines, load, callers, test_machine)));
    let (projects, machines, load, callers, test_machine) = match watched {
        Ok(watched) => watched,
        Err(err) => {
            dialed.update(cx, |machine, cx| machine.lost(format!("{err:#}"), cx));
            return;
        }
    };
    let machines = machines.unwrap_or_else(|err| {
        tracing::warn!("couldn't list the machines added on a machine: {err:#}");
        Vec::new()
    });
    if let Err(err) = load {
        tracing::debug!("a machine doesn't say how busy it is: {err:#}");
    }
    if let Err(err) = callers {
        tracing::debug!("a machine doesn't say who connects to it: {err:#}");
    }
    if let Err(err) = test_machine {
        tracing::debug!("a machine doesn't say whether it is a test machine: {err:#}");
    }
    if !dialed.update(cx, |machine, cx| machine.connected(session.clone(), projects, machines, cx)) {
        session.close();
        return;
    }
    while let Some(event) = events.recv().await {
        let followed = match event {
            Event::Projects(projects) => dialed.update(cx, |machine, cx| machine.projects_changed(projects, cx)),
            Event::Machines(machines) => dialed.update(cx, |machine, cx| machine.machines_changed(machines, cx)),
            Event::Load(load) => dialed.update(cx, |machine, cx| machine.load_changed(load, cx)),
            Event::Callers(callers) => dialed.update(cx, |machine, cx| machine.callers_changed(callers, cx)),
            Event::TestMachine(is_one) => dialed.update(cx, |machine, cx| machine.test_machine_changed(is_one, cx)),
            Event::Dismissed(dismissal) => {
                dialed.update(cx, |machine, cx| machine.dismissed(dismissal, cx));
                return;
            }
            Event::Ended(reason) => dialed.update(cx, |machine, cx| machine.lost(reason, cx)),
        };
        if !followed {
            return;
        }
    }
}

/// The machine a connection was dialed for, while no connection ended since.
struct Followed {
    this: WeakEntity<Machine>,
    /// The machine's [`Machine::ended`] when it was dialed.
    ended: u64,
}

impl Followed {
    /// Make `change` to the machine: whether it was made, which it isn't
    /// once the machine is gone or a connection ended since the dial.
    fn update(&self, cx: &mut AsyncApp, change: impl FnOnce(&mut Machine, &mut Context<Machine>)) -> bool {
        let ended = self.ended;
        let changed = self.this.update(cx, |machine, cx| {
            if machine.ended != ended {
                return false;
            }
            change(machine, cx);
            true
        });
        changed.unwrap_or(false)
    }
}

/// Connections to the agents' host of a machine, through its code-code.
struct MachineLink {
    /// The machine's session, while connected.
    current: watch::Receiver<Option<Session>>,
}

impl Link for MachineLink {
    fn open(&self) -> Pin<Box<dyn Future<Output = Result<Stream>> + Send>> {
        let mut current = self.current.clone();
        Box::pin(async move { Ok(Box::new(connected(&mut current).await?.open_chat().await?) as Stream) })
    }
}

/// The session `current` holds, once it holds one, waiting `SESSION_WAIT`
/// at most. Must run within a tokio runtime.
async fn connected(current: &mut watch::Receiver<Option<Session>>) -> Result<Session> {
    let session = tokio::time::timeout(SESSION_WAIT, current.wait_for(|session| session.as_ref().is_some_and(|session| !session.has_ended())))
        .await
        .map_err(|_| anyhow!("the machine isn't connected"))?
        .map_err(|_| anyhow!("the machine was forgotten"))?;
    Ok(session.clone().expect("waited for a session"))
}
