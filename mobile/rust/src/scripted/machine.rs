//! A computer without the computer: a code-code inside the app that speaks
//! the remote protocol as `code-code --remote-stdio` does, with a few
//! folders, a project list, the tools the phone uses, what a project's new
//! thread is made with and, behind `OpenChat`, the [`ScriptedHost`]. The
//! phone dials it as it dials a machine over SSH, so
//! all of the phone runs as it will with one, without SSH or a computer.

mod serve;
mod server;
mod terminals;
mod test_runs;
#[cfg(test)]
mod tests;
mod threads;
mod tools;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use code_code_core::paths;
use code_code_core::plugin::{Capabilities, FOLDER_KIND};
use code_code_core::plugin::icons::KindLook;
#[cfg(test)]
use code_code_core::plugin::remote::{MachineChange, TestsOf};
use code_code_core::plugin::remote::{Blocked, Caller, CallerChange, Callers, Connected, RemoteProjectInfo, ReviewedClose, UnsavedDocument};
use code_code_remote_client::ssh::{PasswordNeeded, Reached, Untrusted};
use code_code_remote_client::{Event, Session};
use code_code_remote_protocol::ServerMessage;
#[cfg(test)]
use code_code_remote_protocol::machines::SavedMachine;
use serde_json::{Value, json};
use tokio::io::DuplexStream;
#[cfg(test)]
use tokio::sync::watch;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;

use super::{PROJECT, ScriptedHost, agent};
use crate::machine::Dial;
use crate::profiles::Profile;
#[cfg(test)]
use serve::say;
use server::Server;
use terminals::Shell;
use test_runs::ScriptedTests;

/// The computer, as its code-code names it.
const COMPUTER: &str = "me@scripted";

/// The computer connected to it besides the phone.
pub(crate) const LAPTOP: &str = "me@laptop";

/// The fingerprint of the machine's host key, trusted on the first connection.
pub const FINGERPRINT: &str = "SHA256:c2NyaXB0ZWQgbWFjaGluZSBob3N0IGtleQ";

/// The kind of the project the agent works in, which runs.
const API_KIND: &str = "rust";

/// The file the agent changes, in the project's folder.
const CHANGED: &str = "src/session.rs";

/// The other folders of the machine's home; one of them is a project the
/// phone can open.
const FOLDERS: [&str; 2] = ["web", "notes"];

/// The kind of a folder with a `package.json`, as the Node.js plugin claims it.
const PACKAGE_KIND: &str = "nodejs";

/// The kind of the SQL servers its form adds, as the SQL plugin has it.
const SQL_KIND: &str = "sql";

/// The kind of a solution file, as the .NET plugin claims it.
const SOLUTION_KIND: &str = "dotnet";

/// The bytes a connection holds on its way, each way.
const BUFFER: usize = 256 * 1024;

/// The code-code of a scripted machine; clones share it.
#[derive(Clone)]
pub struct ScriptedMachine {
    inner: Arc<Inner>,
}

struct Inner {
    host: ScriptedHost,
    home: PathBuf,
    state: Mutex<State>,
}

/// What the machine's code-code holds.
struct State {
    projects: Vec<RemoteProjectInfo>,
    #[cfg(test)]
    navigation: Option<(u64, mpsc::UnboundedSender<Value>)>,
    /// The connections watching the projects, each by what goes to it.
    watchers: Vec<mpsc::UnboundedSender<Value>>,
    /// The machines added on it, by the names it gives them.
    machines: Vec<(String, ScriptedMachine)>,
    /// The connections watching the machines added, each by what goes to it.
    machine_watchers: Vec<mpsc::UnboundedSender<Value>>,
    /// Who connects to it, as it says: a laptop, for the phone to find.
    callers: Callers,
    test_machine: bool,
    /// The connections watching that, each by what goes to it.
    caller_watchers: Vec<mpsc::UnboundedSender<Value>>,
    /// Whether the project runs.
    running: bool,
    /// Whether it runs under the debugger.
    debugging: bool,
    /// Whether it tells the phone of agents that wait.
    tells_phone: bool,
    make_task: Option<String>,
    /// The connections' work; dropping it hangs them up.
    connections: JoinSet<()>,
    /// The account's password while the machine doesn't know the phone's key;
    /// signing in with it adds the key.
    password: Option<String>,
    /// What it says while it waits for the user to approve the phone, and what tells it they did.
    approval: Option<(String, Arc<Notify>)>,
    /// The fingerprint of the host key it shows.
    host_key: String,
    /// The shells open in its projects, the last opened last.
    shells: Vec<Shell>,
    /// The number of the next shell opened.
    next_shell: usize,
    /// The tests of the project.
    tests: ScriptedTests,
    /// How many times each tool was run, by its name, a project was asked
    /// to open (`OpenProject`), held or not, and a chat opened (`OpenChat`)
    /// or closed (`CloseChat`).
    calls: HashMap<String, usize>,
    /// What waits for its gate before it is answered, by name (a tool's, or
    /// `OpenProject`): the next one asked.
    held: HashMap<String, Arc<Notify>>,
    /// The projects reviewed to close by, by the review's id.
    reviews: HashMap<u64, PathBuf>,
    /// What each review finds unsaved.
    unsaved: Vec<UnsavedDocument>,
    /// How the projects reviewed were closed, the last one last.
    closed: Vec<ReviewedClose>,
    /// What the SQL servers its form adds hold.
    server: Server,
    /// Whether `get_git_changes` gives no versions to revert by, as a
    /// code-code from before them.
    #[cfg(test)]
    omit_versions: bool,
    /// Whether it is off: nobody reaches it.
    #[cfg(test)]
    off: bool,
    /// Whether what its agents' host says stays on its way.
    #[cfg(test)]
    holds_chats: watch::Sender<bool>,
    /// Whether `list_files` knows no row by its id, as a code-code from before
    /// it took one.
    #[cfg(test)]
    ignore_row_ids: bool,
}

impl ScriptedMachine {
    /// A machine whose home is `home`, by its real path as code-code names
    /// folders, its agent taking steps `pace` apart. Must be called within a
    /// tokio runtime.
    pub async fn start(home: &Path, pace: Duration) -> Result<Self> {
        std::fs::create_dir_all(home)?;
        let home = &paths::canonical(home).ok_or_else(|| anyhow!("{} has no real path", home.display()))?;
        let host = ScriptedHost::start(home, pace).await?;
        let changed = host.dir.join(CHANGED);
        std::fs::create_dir_all(changed.parent().expect("a file in a folder"))?;
        std::fs::write(&changed, agent::SESSION_RS.replace(agent::BEFORE, agent::AFTER))?;
        for folder in FOLDERS {
            std::fs::create_dir_all(home.join(folder))?;
        }
        std::fs::write(home.join("web").join("package.json"), "{ \"name\": \"web\" }\n")?;
        std::fs::write(home.join("web").join("Web.sln"), "Microsoft Visual Studio Solution File, Format Version 12.00\n")?;
        let api = project(&host.dir);
        let state = State {
            projects: vec![api],
            #[cfg(test)]
            navigation: None,
            watchers: Vec::new(),
            machines: Vec::new(),
            machine_watchers: Vec::new(),
            callers: callers(),
            test_machine: false,
            caller_watchers: Vec::new(),
            running: false,
            tells_phone: false,
            debugging: false,
            make_task: None,
            connections: JoinSet::new(),
            password: None,
            approval: None,
            host_key: FINGERPRINT.to_owned(),
            shells: Vec::new(),
            next_shell: 1,
            tests: ScriptedTests::default(),
            calls: HashMap::new(),
            held: HashMap::new(),
            reviews: HashMap::new(),
            unsaved: Vec::new(),
            closed: Vec::new(),
            server: Server::default(),
            #[cfg(test)]
            omit_versions: false,
            #[cfg(test)]
            off: false,
            #[cfg(test)]
            holds_chats: watch::Sender::new(false),
            #[cfg(test)]
            ignore_row_ids: false,
        };
        Ok(Self { inner: Arc::new(Inner { host, home: home.to_path_buf(), state: Mutex::new(state) }) })
    }

    /// Give no versions to revert by from now on, as a code-code from before them.
    #[cfg(test)]
    pub(crate) fn omit_versions(&self) {
        self.inner.lock().omit_versions = true;
    }

    /// List no row by its id from now on, as a code-code from before it took one.
    #[cfg(test)]
    pub(crate) fn ignore_row_ids(&self) {
        self.inner.lock().ignore_row_ids = true;
    }

    /// The file at `path` has unsaved changes from now on, in the workspace `place` names.
    #[cfg(test)]
    pub(crate) fn leave_unsaved(&self, path: &Path, place: &str) {
        self.inner.lock().unsaved.push(UnsavedDocument { path: path.to_owned(), place: place.to_owned() });
    }

    /// How the projects reviewed were closed, the last one last.
    #[cfg(test)]
    pub(crate) fn closed(&self) -> Vec<ReviewedClose> {
        self.inner.lock().closed.clone()
    }

    /// Its home folder.
    pub fn home(&self) -> &Path {
        &self.inner.home
    }

    /// The scripted agents' host behind it.
    pub fn host(&self) -> &ScriptedHost {
        &self.inner.host
    }

    #[cfg(test)]
    pub fn navigate(&self, path: &Path, line: usize, column: usize) -> bool {
        let Some((watch, out)) = self.inner.lock().navigation.take() else {
            return false;
        };
        say(&out, &ServerMessage::Navigate { watch, path: path.to_owned(), line, column });
        true
    }

    /// `machine` is added on this one as `name`, which reaches it from now on.
    #[cfg(test)]
    pub fn add_machine(&self, name: &str, machine: &ScriptedMachine) {
        let mut state = self.inner.lock();
        state.machines.push((name.to_owned(), machine.clone()));
        state.tell_machine_watchers();
    }

    /// The machine added as `name` is removed from this one.
    #[cfg(test)]
    pub fn remove_machine(&self, name: &str) {
        let mut state = self.inner.lock();
        state.machines.retain(|(added, _)| added != name);
        state.tell_machine_watchers();
    }

    /// The machine went away: every connection to it ends.
    pub fn hang_up(&self) {
        let mut state = self.inner.lock();
        state.connections.abort_all();
        state.watchers.clear();
        state.machine_watchers.clear();
        state.caller_watchers.clear();
    }

    /// The machine is turned off, ending every connection to it, or on again.
    #[cfg(test)]
    pub fn set_off(&self, off: bool) {
        self.inner.lock().off = off;
        if off {
            self.hang_up();
        }
    }

    /// What its agents' host says stays on its way from now on, or arrives again.
    #[cfg(test)]
    pub fn hold_chats(&self, held: bool) {
        self.inner.lock().holds_chats.send_replace(held);
    }

    /// The machine doesn't know the phone's key: it lets the phone in once
    /// with the account's `password`, which adds the key.
    pub fn ask_password(&self, password: &str) {
        self.inner.lock().password = Some(password.to_owned());
    }

    /// Whether it asks for the account's password.
    fn asks_password(&self) -> bool {
        self.inner.lock().password.is_some()
    }

    /// Whether `given` is the password it asks for, which lets in whoever comes after too.
    fn takes_password(&self, given: &str) -> bool {
        self.inner.lock().password.take_if(|password| password == given).is_some()
    }

    /// From now on the machine lets the phone in once the user approved it,
    /// saying `banner` meanwhile, as Tailscale SSH does; notify what is
    /// returned to approve it.
    #[cfg(test)]
    pub fn ask_approval(&self, banner: &str) -> Arc<Notify> {
        let approved = Arc::new(Notify::new());
        self.inner.lock().approval = Some((banner.to_owned(), approved.clone()));
        approved
    }

    /// The machine was reinstalled, or someone is in between: it shows the
    /// host key `fingerprint` from now on.
    pub fn change_host_key(&self, fingerprint: &str) {
        self.inner.lock().host_key = fingerprint.to_owned();
    }

    /// List the folder `dir` as a copy of a project of `of`, whose tests run on it.
    #[cfg(test)]
    pub fn run_tests_of(&self, dir: &Path, of: TestsOf) {
        let mut state = self.inner.lock();
        state.projects.push(RemoteProjectInfo { tests_of: Some(of), ..project(dir) });
        state.tell_watchers();
    }

    /// How many connections watch its projects now.
    pub fn watching(&self) -> usize {
        self.inner.lock().watchers.iter().filter(|watcher| !watcher.is_closed()).count()
    }

    /// Hold the next `name` asked (a tool's, or `OpenProject`) until what is
    /// returned is notified: the connection asking for it waits meanwhile.
    pub fn hold_next(&self, name: &str) -> Arc<Notify> {
        let gate = Arc::new(Notify::new());
        self.inner.lock().held.insert(name.to_owned(), gate.clone());
        gate
    }

    /// Whether the request held by the last `hold_next(name)` has arrived.
    #[cfg(test)]
    pub fn received_held(&self, name: &str) -> bool {
        !self.inner.lock().held.contains_key(name)
    }

    /// How many times the tool `name` was run (`{name} in a thread` on the
    /// workspace of a chat's thread), a project asked to open (`OpenProject`),
    /// or a chat opened (`OpenChat`) or closed (`CloseChat`).
    pub fn calls(&self, name: &str) -> usize {
        self.inner.lock().calls.get(name).copied().unwrap_or_default()
    }

    /// Whether the project runs under the debugger.
    #[cfg(test)]
    pub fn debugging(&self) -> bool {
        let inner = self.inner.lock();
        inner.running && inner.debugging
    }

    #[cfg(test)]
    pub fn offer_make_tasks(&self) {
        self.inner.lock().make_task = Some("dev".into());
    }

    /// The lines typed in the shell `id`, if it is open.
    #[cfg(test)]
    pub fn typed(&self, id: &str) -> Option<Vec<String>> {
        self.inner.lock().shells.iter().find(|shell| shell.id == id).map(|shell| shell.typed.clone())
    }

    /// The text of the query titled `document`, if it is open on its server.
    #[cfg(test)]
    pub fn query_text(&self, document: &str) -> Option<String> {
        self.inner.lock().server.text(document)
    }

    /// Change the text of the query titled `document`, as an agent there does.
    #[cfg(test)]
    pub fn write_query(&self, document: &str, text: &str) {
        self.inner.lock().server.write(document, text);
    }

    /// The cell of `row` in `column` of the rows titled `document`, open there to edit.
    #[cfg(test)]
    pub fn cell(&self, document: &str, row: usize, column: usize) -> Option<String> {
        self.inner.lock().server.cell(document, row, column)
    }

    #[cfg(test)]
    pub fn terminal_line(&self, id: &str) -> Option<String> {
        self.inner.lock().shells.iter().find(|shell| shell.id == id).map(|shell| shell.line.clone())
    }

    /// Let the phone in, the host key it trusts being `pinned`: at once when
    /// the machine knows its key, else with the account's password (`given`),
    /// which adds the key. Fails with [`Untrusted`] when the machine shows
    /// another key, before any password goes to it.
    fn sign_in(&self, pinned: Option<String>, given: Option<&str>) -> Result<()> {
        let mut state = self.inner.lock();
        #[cfg(test)]
        anyhow::ensure!(!state.off, "No route to host");
        let fingerprint = state.host_key.clone();
        if let Some(pinned) = pinned
            && pinned != fingerprint
        {
            return Err(Untrusted { fingerprint, pinned }.into());
        }
        match (state.password.as_deref(), given) {
            (None, _) => Ok(()),
            (Some(password), Some(given)) if password == given => {
                state.password = None;
                Ok(())
            }
            (Some(_), given) => Err(PasswordNeeded { refused: given.is_some(), fingerprint }.into()),
        }
    }

    /// A connection to its code-code, without SSH.
    pub async fn connect(&self) -> Result<(Session, mpsc::UnboundedReceiver<Event>)> {
        Session::connect(self.open(), &self.own()).await
    }

    /// The byte stream of a new connection to its code-code.
    fn open(&self) -> DuplexStream {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        let this = self.clone();
        self.inner.lock().connections.spawn(async move { this.serve(theirs).await });
        ours
    }

    /// The open project at `path`.
    fn project(&self, path: &Path) -> Result<RemoteProjectInfo> {
        self.inner.lock().project(path).cloned()
    }

}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl State {
    /// The project of the list at `path`.
    fn project(&self, path: &Path) -> Result<&RemoteProjectInfo> {
        self.projects.iter().find(|project| project.path == path).ok_or_else(|| anyhow!("No project {} is open here", path.display()))
    }

    /// The shell `id` names, if it is open.
    fn shell(&self, id: &Value) -> Result<&Shell> {
        self.shells.iter().find(|shell| shell.id == *id).ok_or_else(|| anyhow!("No terminal {id} here"))
    }

    /// Tell the connections watching the projects what they are now.
    fn tell_watchers(&mut self) {
        let projects = ServerMessage::Projects(self.projects.clone());
        self.watchers.retain(|watcher| watcher.send(json!(projects)).is_ok());
    }

    /// The names of the machines added on it.
    fn machine_names(&self) -> Vec<String> {
        self.machines.iter().map(|(name, _)| name.clone()).collect()
    }

    /// Change the machines added on it: the one at an address edited is the same machine.
    #[cfg(test)]
    fn change_machines(&mut self, change: MachineChange) -> Result<()> {
        match change {
            MachineChange::Edit { was, saved, .. } => {
                let SavedMachine { machine, .. } = serde_json::from_value(saved)?;
                let added = self.machines.iter_mut().find(|(name, _)| *name == was).ok_or_else(|| anyhow!("No machine {was} is added"))?;
                added.0 = machine;
            }
            MachineChange::Remove { name } => self.machines.retain(|(added, _)| *added != name),
            MachineChange::Add { .. } => return Err(anyhow!("The test adds no machine from the phone")),
        }
        self.tell_machine_watchers();
        Ok(())
    }

    /// Tell the connections watching the machines added what they are now.
    #[cfg(test)]
    fn tell_machine_watchers(&mut self) {
        let machines = ServerMessage::Machines(self.machine_names());
        self.machine_watchers.retain(|watcher| !watcher.is_closed());
        for watcher in &self.machine_watchers {
            say(watcher, &machines);
        }
    }

    /// Do what `change` says about the laptop that connects to it, and tell those who watch.
    fn change_callers(&mut self, change: CallerChange) {
        let Callers { connected, blocked, .. } = &mut self.callers;
        match change {
            CallerChange::Remove(name) => connected.retain(|client| client.caller.key() != name),
            CallerChange::Block(name) => {
                let kept_out = connected.extract_if(.., |client| client.caller.key() == name);
                blocked.extend(kept_out.map(|client| Blocked { caller: client.caller, since_ms: client.since_ms }));
            }
            CallerChange::Unblock(name) => blocked.retain(|blocked| blocked.caller.key() != name),
        }
        let callers = ServerMessage::Callers(self.callers.clone());
        self.caller_watchers.retain(|watcher| watcher.send(json!(callers)).is_ok());
    }

    /// Take the project at `path` off the list.
    fn close(&mut self, path: &Path) {
        self.projects.retain(|project| project.path != path);
        self.tell_watchers();
    }
}

/// Who connects to a scripted machine from the start: a laptop.
fn callers() -> Callers {
    let named = |computer: &str| Caller { identity: Some(computer.to_owned()), ..Caller::named(computer) };
    Callers { own: named(COMPUTER), connected: vec![Connected { caller: named(LAPTOP), through: None, since_ms: 0 }], blocked: Vec::new() }
}

impl Dial for ScriptedMachine {
    fn own(&self) -> Caller {
        Caller { phone: true, ..Caller::named("phone") }
    }

    /// The scripted machine, whatever the profile's address; its host key is
    /// [`FINGERPRINT`] until it changes, trusted on the first connection as a
    /// real machine's is.
    fn dial(&self, profile: &Profile, password: Option<String>, banners: mpsc::UnboundedSender<String>) -> Pin<Box<dyn Future<Output = Result<Reached>> + Send>> {
        let this = self.clone();
        let pinned = profile.fingerprint.clone();
        Box::pin(async move {
            this.sign_in(pinned, password.as_deref())?;
            let approval = this.inner.lock().approval.clone();
            if let Some((banner, approved)) = approval {
                let _ = banners.send(banner);
                approved.notified().await;
            }
            let fingerprint = this.inner.lock().host_key.clone();
            let (session, events) = this.connect().await?;
            Ok(Reached { session, events, fingerprint })
        })
    }
}

/// The folder `dir` as a project of the list: the agent's, which runs, is a
/// Rust project; the others are plain folders, which don't.
fn project(dir: &Path) -> RemoteProjectInfo {
    let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = if name == PROJECT {
        API_KIND
    } else {
        kind_of(dir).unwrap_or(FOLDER_KIND)
    };
    RemoteProjectInfo { name, path: dir.to_path_buf(), dir: dir.to_path_buf(), kind: kind.into(), detail: "main".into(), tests_of: None }
}

/// How the scripted machine draws its kinds of project: a square in each kind's color,
/// as a machine with those plugins would say.
fn looks() -> Vec<KindLook> {
    let square = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16" rx="3"/></svg>"##;
    let look = |kind: &str, color: Option<u32>| KindLook { kind: kind.to_owned(), icon: square.to_owned(), color, capabilities: Capabilities::default() };
    let server = KindLook { capabilities: Capabilities { files: false, tree: true, runs_text: true }, ..look(SQL_KIND, None) };
    vec![look(API_KIND, Some(0xe8936f)), look(PACKAGE_KIND, Some(0x8fcf6e)), look(SOLUTION_KIND, None), server]
}

/// The project the folder or solution file at `path` opens as, as code-code
/// opens them: a solution by its name without its extension.
fn opened(path: &Path) -> Result<RemoteProjectInfo> {
    if path.is_dir() {
        return Ok(project(path));
    }
    let (Some(SOLUTION_KIND), Some(dir), Some(name)) = (kind_of(path), path.parent(), path.file_stem()) else {
        bail!("No folder or project file {} here", path.display());
    };
    let name = name.to_string_lossy().into_owned();
    Ok(RemoteProjectInfo { name, path: path.to_path_buf(), dir: dir.to_path_buf(), kind: SOLUTION_KIND.into(), detail: "main".into(), tests_of: None })
}

/// The kind of project the folder or file at `path` is, as the plugins
/// claim them, if it is one: a folder with a `package.json`, or a solution.
fn kind_of(path: &Path) -> Option<&'static str> {
    if path.is_dir() {
        return path.join("package.json").is_file().then_some(PACKAGE_KIND);
    }
    (path.is_file() && path.extension().is_some_and(|extension| extension == "sln")).then_some(SOLUTION_KIND)
}
