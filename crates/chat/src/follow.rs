//! Telling an agent what came of the work it sent to other threads. An agent that sends a
//! message to another thread follows it ([`follow`]) and can end its turn: once that work
//! is done, fails or needs an answer, a message in its own thread says so and wakes it.
//!
//! One watch per machine listens to that machine's host ([`watch`]) while something there
//! is followed. A thread that changed is looked at a moment later, so that a queued message
//! that goes on at once does not pass for the end of the work. The host is told which of its
//! threads wait to be woken, so that whoever shows them can. The watch of this machine's
//! threads, once started, also logs what happens in them for agents waiting for events, and
//! tells the user's phone of those that go on waiting for an answer, when they want that
//! ([`code_code_core::phone_notifications`]).

#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashMap};
use std::future::pending;
use std::time::{Duration, Instant};

use agent_chat_connect::thread_workspace;
use agent_chat_model::threads::row_title;
use code_code_core::Ide;
use code_code_core::chat::ChatLink;
use code_code_core::events::Event as EngineEvent;
use code_code_core::ide::{Attended, HappenedThread, What};
use code_code_core::runtime::{self, Model, WeakModel};
use code_code_core::state::FollowedThread;
use loft_client::{Client, ClientEvent};
use loft_protocol::{ErrorBody, ErrorCode, Event, Request, Snapshot, Thread, ThreadId, ThreadStatus, Topic};
use serde_json::Value;
use smol::channel::Receiver;
use smol::future::or;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::link::stream;
use crate::runtime::run;
use crate::standing::{Ending, Standing, message, requests};
use crate::threads::{connect, connect_hearing, outcome_of};
use crate::waiting::Waiting;

/// How long a thread that changed settles before it is looked at.
const SETTLE: Duration = Duration::from_millis(500);

/// How long after a host that did not answer the same is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(5);

/// How long after a connection ended the next is tried, at first and at most.
const RECONNECT: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));

/// Have `followed.by` be told when the work it sent to that thread ends or needs an answer.
pub fn follow(ide: &Model<Ide>, followed: FollowedThread) {
    watch(ide, None);
    let machine = followed.machine.clone();
    ide.update(|ide| ide.follow_thread(followed));
    if machine.is_some() {
        watch(ide, machine);
    }
}

/// Go on watching the threads followed when code-code last ended, and those of this machine
/// when the user's phone is told of them.
pub fn resume(ide: &Model<Ide>) {
    if matches!(ide.read().told_phone(), Ok(Some(_))) {
        watch(ide, None);
    }
    let followed = ide.read().followed_threads();
    if followed.is_empty() {
        return;
    }
    watch(ide, None);
    for followed in followed {
        watch(ide, followed.machine);
    }
}

/// Take what `by` read of a thread of `machine` itself, its `outcome`, as told: it is not
/// told the same again.
pub fn heard(ide: &Model<Ide>, by: &str, machine: Option<&str>, outcome: &Value) {
    let thread = outcome["thread_id"].as_str().unwrap_or_default();
    let followed = ide.read().followed_threads().into_iter().find(|followed| followed.by == by && followed.is(machine, thread));
    let standing = match outcome["waits_for_spawned"].as_bool() {
        Some(true) => Standing::Working,
        _ => Standing::of(outcome),
    };
    if followed.is_some_and(|followed| standing.is_news_to(&followed)) {
        ide.update(|ide| settle(ide, by, machine, thread, &standing));
    }
}

/// Keep that `by` was told how `thread` of `machine` stands: the work it sent there is
/// followed no more once it ended.
fn settle(ide: &mut Ide, by: &str, machine: Option<&str>, thread: &str, standing: &Standing) {
    match standing {
        Standing::Working => {}
        Standing::Needs(requests) => ide.told_of_requests(by, machine, thread, requests.clone()),
        Standing::Ended { .. } => drop(ide.unfollow_thread(by, machine, thread)),
    }
}

/// An agent's own wait for a thread, for as long as this lives: it is told nothing of that
/// thread meanwhile, since the wait answers it.
pub struct Attention {
    ide: WeakModel<Ide>,
    attended: Attended,
}

impl Attention {
    pub fn new(ide: &Model<Ide>, attended: Attended) -> Self {
        ide.update(|ide| ide.attend(attended.clone()));
        Self { ide: ide.downgrade(), attended }
    }
}

impl Drop for Attention {
    fn drop(&mut self) {
        let _ = self.ide.update(|ide| ide.end_attending(&self.attended));
    }
}

/// Watch the threads of `machine` (this one for `None`) unless they are watched already:
/// another machine's while one of them is followed, this machine's for as long as the
/// engine lives.
pub fn watch(ide: &Model<Ide>, machine: Option<String>) {
    let Some(named) = ide.update(|ide| ide.watch_threads(machine.clone())) else {
        return;
    };
    let watcher = Watcher { ide: ide.downgrade(), machine, phases: HashMap::new(), titles: HashMap::new(), looks: HashMap::new(), asked: HashMap::new(), waiting: Waiting::default(), listened: false };
    runtime::spawn(watcher.run(named)).detach();
}

/// What a thread's agent does, as far as the host's list of threads says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Working,
    Needs,
    Rests,
}

impl Phase {
    fn of(thread: &Thread) -> Self {
        match thread.status {
            ThreadStatus::Running => Phase::Working,
            ThreadStatus::WaitingApproval => Phase::Needs,
            _ if thread.is_waiting() => Phase::Working,
            _ => Phase::Rests,
        }
    }
}

/// A look a thread is to be given.
struct Look {
    due: Instant,
    /// Whether something happened in the thread, which the engine's log is told.
    happened: bool,
}

/// What a watch hears.
enum Heard {
    /// The host said something.
    Host(Box<ClientEvent>),
    /// The engine names a thread to look at.
    Named(String),
    /// The connection ended, or nothing is to be watched any more.
    Ended,
    /// It is time to look at a thread, or to tell the phone of one.
    Due,
}

/// Whether an agent was told something.
pub(crate) enum Told {
    Yes,
    /// Its thread is closed, archived or stopped by the user: it is left alone.
    LeftAlone,
    /// Its thread is there no more.
    Gone,
}

/// The watch of a machine's threads.
struct Watcher {
    ide: WeakModel<Ide>,
    /// The machine; this one for `None`.
    machine: Option<String>,
    /// What each thread did when the host last said so.
    phases: HashMap<String, Phase>,
    /// The title of each thread, as the host last said it.
    titles: HashMap<String, String>,
    /// The threads to look at.
    looks: HashMap<String, Look>,
    /// The approvals and questions logged of each thread that waits for some.
    asked: HashMap<String, Vec<String>>,
    /// The threads the user's phone may be told of.
    waiting: Waiting,
    /// Whether the host has said which threads it has.
    listened: bool,
}

impl Watcher {
    /// Watch until nothing is to be watched, connecting again when the connection ends;
    /// `named` are the threads the engine asks to look at.
    async fn run(mut self, named: Receiver<String>) {
        let (first, last) = RECONNECT;
        let mut wait = first;
        while self.is_wanted() {
            if let Ok((client, events)) = self.connect().await {
                wait = first;
                self.listen(&client, events, &named).await;
            }
            runtime::sleep(wait).await;
            wait = (wait * 2).min(last);
        }
        let _ = self.ide.update(|ide| ide.end_watching_threads(self.machine.as_deref()));
    }

    /// Whether the engine lives and something is to be watched on the machine.
    fn is_wanted(&self) -> bool {
        let here = self.machine.is_none();
        self.ide.read_with(|ide| here || ide.followed_threads().iter().any(|followed| followed.machine == self.machine)).unwrap_or(false)
    }

    /// A connection to the machine's host that hears of its threads.
    async fn connect(&self) -> anyhow::Result<(Client, UnboundedReceiver<ClientEvent>)> {
        let link = self.open_link(self.machine.as_deref()).await?;
        run(async move {
            let (client, events) = connect_hearing(stream(link)).await?;
            client.subscribe(Topic::Workspace);
            Ok((client, events))
        })
        .await
    }

    async fn open_link(&self, machine: Option<&str>) -> anyhow::Result<ChatLink> {
        let opening = self.ide.read_with(|ide| ide.open_chat(machine))?;
        opening.await
    }

    /// Hear the host out and look at its threads, until the connection ends or nothing is
    /// to be watched.
    async fn listen(&mut self, client: &Client, mut events: UnboundedReceiver<ClientEvent>, named: &Receiver<String>) {
        let mut said = BTreeMap::new();
        while self.is_wanted() {
            match self.next(&mut events, named).await {
                Heard::Host(event) => self.take(*event),
                Heard::Named(thread) => self.look_later(thread, false),
                Heard::Ended => return,
                Heard::Due => {}
            }
            self.title_followed();
            self.say_who_waits(client, &mut said).await;
            self.look_at_due(client).await;
            self.tell_phone_of_due();
        }
    }

    /// Have the engine know what the followed threads of the machine are titled.
    fn title_followed(&self) {
        for followed in self.followed() {
            if let Some(title) = self.titles.get(&followed.thread) {
                let _ = self.ide.update(|ide| ide.title_followed(self.machine.as_deref(), &followed.thread, title));
            }
        }
    }

    /// Tell this machine's host which of its threads' agents are woken once other threads are
    /// done, unless that is what it was `said` over this connection. A host too old to show
    /// it refuses.
    async fn say_who_waits(&self, client: &Client, said: &mut BTreeMap<String, Vec<String>>) {
        if self.machine.is_some() {
            return;
        }
        let waited = self.ide.read_with(Ide::waited_threads).unwrap_or_default();
        if waited == *said {
            return;
        }
        *said = waited.clone();
        let waits = waited.into_iter().map(|(thread, titles)| (ThreadId(thread), titles)).collect();
        let client = client.clone();
        let _ = run(async move { Ok(client.request(Request::SetWaitedThreads { waits }).await?) }).await;
    }

    async fn next(&self, events: &mut UnboundedReceiver<ClientEvent>, named: &Receiver<String>) -> Heard {
        let due = self.looks.values().map(|look| look.due).chain(self.waiting.next()).min();
        let look = async {
            match due {
                Some(due) => runtime::sleep(due.saturating_duration_since(Instant::now())).await,
                None => pending().await,
            }
            Heard::Due
        };
        let host = async {
            match events.recv().await {
                None | Some(ClientEvent::Disconnected | ClientEvent::Fatal(_)) => Heard::Ended,
                Some(event) => Heard::Host(Box::new(event)),
            }
        };
        let engine = async { named.recv().await.map_or(Heard::Ended, Heard::Named) };
        or(host, or(engine, look)).await
    }

    fn take(&mut self, event: ClientEvent) {
        match event {
            ClientEvent::Snapshot { snapshot: Snapshot::Workspace { threads, .. }, .. } => {
                for thread in &threads {
                    self.note(thread);
                }
                self.listened = true;
                for followed in self.followed() {
                    self.look_later(followed.thread, false);
                }
            }
            ClientEvent::Event { event, .. } => match event.event {
                Event::ThreadCreated { thread } | Event::ThreadUpdated { thread } => self.note(&thread),
                Event::ThreadDeleted { thread_id } => self.forget(&thread_id.0),
                _ => {}
            },
            _ => {}
        }
    }

    /// The threads of the machine that are followed.
    fn followed(&self) -> Vec<FollowedThread> {
        let mut followed = self.ide.read_with(Ide::followed_threads).unwrap_or_default();
        followed.retain(|followed| followed.machine == self.machine);
        followed
    }

    /// Note what `thread` does now, and look at it when that changed or it asks for something.
    fn note(&mut self, thread: &Thread) {
        self.waiting.note(thread, !self.listened, Instant::now());
        let phase = Phase::of(thread);
        let id = thread.id.to_string();
        self.titles.insert(id.clone(), row_title(thread).to_owned());
        let Some(before) = self.phases.insert(id.clone(), phase) else {
            return;
        };
        if before != phase || phase == Phase::Needs {
            self.look_later(id, phase != Phase::Working);
        }
    }

    fn look_later(&mut self, thread: String, happened: bool) {
        self.look_after(SETTLE, thread, happened);
    }

    fn look_after(&mut self, wait: Duration, thread: String, happened: bool) {
        let look = self.looks.entry(thread).or_insert(Look { due: Instant::now() + wait, happened });
        look.happened |= happened;
    }

    /// Drop what is kept of `thread`, which its host has no more: nobody follows it, and it
    /// follows none.
    fn forget(&mut self, thread: &str) {
        self.phases.remove(thread);
        self.titles.remove(thread);
        self.looks.remove(thread);
        self.asked.remove(thread);
        self.waiting.forget(thread);
        let machine = self.machine.clone();
        let _ = self.ide.update(|ide| {
            for followed in ide.followed_threads() {
                if followed.is(machine.as_deref(), thread) || (machine.is_none() && followed.by == thread) {
                    ide.unfollow_thread(&followed.by, followed.machine.as_deref(), &followed.thread);
                }
            }
        });
    }

    async fn look_at_due(&mut self, client: &Client) {
        let now = Instant::now();
        let due: Vec<String> = self.looks.iter().filter(|(_, look)| look.due <= now).map(|(thread, _)| thread.clone()).collect();
        for thread in due {
            if let Some(look) = self.looks.remove(&thread) {
                self.look_at(client, thread, look.happened).await;
            }
        }
    }

    /// Tell the user's phone of the threads of this machine that waited long enough, if they
    /// want that; what keeps it from being told is shown at the computer.
    fn tell_phone_of_due(&mut self) {
        let due = self.waiting.due(Instant::now());
        if due.is_empty() || self.machine.is_some() {
            return;
        }
        let settings = match self.ide.read_with(Ide::told_phone) {
            Ok(Ok(Some(settings))) => settings,
            Ok(Err(error)) => return phone_not_told(&self.ide, &error),
            Ok(Ok(None)) | Err(_) => return,
        };
        for thread in due {
            let (settings, ide) = (settings.clone(), self.ide.clone());
            runtime::spawn(async move {
                if let Err(error) = runtime::background(move || settings.tell_of(&thread)).await {
                    phone_not_told(&ide, &error);
                }
            })
            .detach();
        }
    }

    /// See how `thread` stands, log it when something `happened` there, and tell those that
    /// follow it what is news to them.
    async fn look_at(&mut self, client: &Client, thread: String, happened: bool) {
        let attended = |followed: &FollowedThread| Attended { by: followed.by.clone(), machine: followed.machine.clone(), thread: followed.thread.clone() };
        let followed = self.followed().into_iter().filter(|followed| followed.thread == thread);
        let (attended, followed): (Vec<_>, Vec<_>) = followed.partition(|followed| self.ide.read_with(|ide| ide.attends(&attended(followed))).unwrap_or(false));
        if !attended.is_empty() {
            self.look_later(thread.clone(), false);
        }
        if followed.is_empty() && !happened {
            return;
        }
        let (asked, id) = (client.clone(), ThreadId(thread.clone()));
        let outcome = match run(async move { outcome_of(&asked, &id).await }).await {
            Ok(outcome) => outcome,
            Err(error) if is_gone(&error) => return self.forget(&thread),
            Err(_) => return self.look_after(TRY_AGAIN, thread, happened),
        };
        let standing = self.standing_of(&thread, &outcome);
        if happened && self.machine.is_none() {
            self.log(&thread, &standing, &outcome);
        }
        for followed in followed {
            if standing.is_news_to(&followed) {
                self.tell(client, followed, &standing, &outcome).await;
            } else if standing == Standing::Working && !followed.told.is_empty() {
                let _ = self.ide.update(|ide| ide.told_of_requests(&followed.by, followed.machine.as_deref(), &followed.thread, Vec::new()));
            }
        }
    }

    /// How `thread` stands, its host giving `outcome`: one of this machine whose agent rests
    /// while threads it started work is not done; one that was stopped follows none.
    fn standing_of(&self, thread: &str, outcome: &Value) -> Standing {
        let standing = Standing::of(outcome);
        let Standing::Ended { ending, .. } = &standing else {
            return standing;
        };
        if self.machine.is_some() {
            return standing;
        }
        if *ending == Ending::Stopped {
            self.stop_followed_by(thread);
        }
        let waits = self.ide.read_with(|ide| ide.waits_for_its_threads(thread)).unwrap_or(false);
        if waits {
            return Standing::Working;
        }
        standing
    }

    /// Have the stopped `thread` follow none, and stop its test runs and the threads it started
    /// on other machines: its own host stopped those it started there.
    fn stop_followed_by(&self, thread: &str) {
        let _ = self.ide.update(|ide| ide.stop_tests_of(thread));
        let followed = self.ide.read_with(Ide::followed_threads).unwrap_or_default();
        for followed in followed.into_iter().filter(|followed| followed.by == thread) {
            let _ = self.ide.update(|ide| ide.unfollow_thread(&followed.by, followed.machine.as_deref(), &followed.thread));
            let Some(machine) = followed.machine.filter(|_| followed.started) else {
                continue;
            };
            let Ok(opening) = self.ide.read_with(|ide| ide.open_chat(Some(&machine))) else {
                return;
            };
            runtime::spawn(async move {
                let link = opening.await?;
                run(async move {
                    connect(link).await?.request(Request::Interrupt { thread_id: ThreadId(followed.thread), send_held: false }).await?;
                    Ok(())
                })
                .await
            })
            .detach();
        }
    }

    /// Log what `standing` says happened in `thread` of this machine.
    fn log(&mut self, thread: &str, standing: &Standing, outcome: &Value) {
        let text = |value: &Value| value.as_str().map(str::to_string);
        let happened = HappenedThread { id: thread.to_string(), title: text(&outcome["title"]).unwrap_or_default(), spawned_by: text(&outcome["spawned_by"]) };
        let what = match standing {
            Standing::Working => return,
            Standing::Needs(ids) => {
                let logged = self.asked.insert(thread.to_string(), ids.clone()).unwrap_or_default();
                let new = requests(outcome).filter(|request| !logged.iter().any(|id| request["request_id"] == id.as_str()));
                let requests: Vec<String> = new.filter_map(|request| text(&request["title"])).collect();
                if requests.is_empty() {
                    return;
                }
                What::ThreadNeedsAnswer { thread: happened, requests }
            }
            Standing::Ended { ending: Ending::Failed(error), .. } => What::ThreadFailed { thread: happened, error: error.clone() },
            Standing::Ended { ending, .. } => What::ThreadFinished { thread: happened, outcome: text(&outcome["result"]["outcome"]), stopped: *ending == Ending::Stopped },
        };
        let project = text(&outcome["workspace"]["project_path"]).map(Into::into);
        let _ = self.ide.update(|ide| ide.activity().update(|activity| activity.log(None, project, what)));
    }

    /// Tell `followed.by` how the thread stands, unless it stopped following it meanwhile;
    /// tried again later when its host cannot be reached.
    async fn tell(&mut self, client: &Client, followed: FollowedThread, standing: &Standing, outcome: &Value) {
        if !self.followed().contains(&followed) {
            return;
        }
        let text = message(standing, outcome, self.machine.as_deref());
        let machine = self.machine.as_deref();
        match self.wake(client, followed.by.clone(), text).await {
            Ok(Told::Yes | Told::LeftAlone) => drop(self.ide.update(|ide| settle(ide, &followed.by, machine, &followed.thread, standing))),
            Ok(Told::Gone) => drop(self.ide.update(|ide| ide.unfollow_thread(&followed.by, machine, &followed.thread))),
            Err(_) => self.look_after(TRY_AGAIN, followed.thread, false),
        }
    }

    /// Queue `text` for the agent of `thread` of this machine, which starts a turn when it
    /// rests; `client` is a connection to the watched machine's host.
    async fn wake(&self, client: &Client, thread: String, text: String) -> anyhow::Result<Told> {
        let client = match self.machine {
            None => client.clone(),
            Some(_) => run(connect(self.open_link(None).await?)).await?,
        };
        wake(client, thread, text).await
    }
}

/// Queue `text` for the agent of `thread` of the host `client` is connected to, which starts
/// a turn when it rests.
pub(crate) async fn wake(client: Client, thread: String, text: String) -> anyhow::Result<Told> {
    run(async move {
        let thread_id = ThreadId(thread);
        let kept = match thread_workspace(&client, thread_id.clone()).await {
            Ok(kept) => kept,
            Err(error) if is_gone(&error) => return Ok(Told::Gone),
            Err(error) => return Err(error),
        };
        let closed = kept.active_at_ms == Some(0) || kept.status == ThreadStatus::Archived;
        let stopped = || async { anyhow::Ok(matches!(Standing::of(&outcome_of(&client, &thread_id).await?), Standing::Ended { ending: Ending::Stopped, .. })) };
        if closed || stopped().await? {
            return Ok(Told::LeftAlone);
        }
        client.request(Request::Enqueue { thread_id, text, attachments: Vec::new() }).await?;
        Ok(Told::Yes)
    })
    .await
}

/// Show at the computer that the user's phone could not be told, for `error`.
fn phone_not_told(ide: &WeakModel<Ide>, error: &anyhow::Error) {
    let _ = ide.read_with(|ide| ide.events().emit(EngineEvent::Error { workspace: None, title: "Could not notify the phone".to_string(), message: format!("{error:#}") }));
}

/// Whether `error` is the host's answer that it has no such thread.
pub(crate) fn is_gone(error: &anyhow::Error) -> bool {
    error.downcast_ref::<ErrorBody>().is_some_and(|error| error.code == ErrorCode::NotFound)
}
