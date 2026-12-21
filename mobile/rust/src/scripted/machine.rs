//! A computer without the computer: a code-code inside the app that speaks
//! the remote protocol as `code-code --remote-stdio` does, with a few
//! folders, a project list, the tools the phone uses, what a project's new
//! thread is made with and, behind `OpenChat`, the [`ScriptedHost`]. The
//! phone dials it as it dials a machine over SSH, so
//! all of the phone runs as it will with one, without SSH or a computer.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use code_code_core::events::{FrontendId, WorkspaceId};
use code_code_chat::bindings::PersonThread;
use code_code_core::plugin::thread_workspace::{LOCAL, checkout_choices_in, ensure_choosable};
use code_code_core::plugin::{ConfiguredThread, FOLDER_KIND, PreparedThread, Provisioning, Requester, ThreadChoice, ThreadChoices, ThreadSettings};
use code_code_core::plugin::icons::KindLook;
use code_code_core::plugin::remote::{RemoteCloseReview, RemoteProjectInfo};
use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use code_code_core::workspace::{Command, Reply, TerminalAction};
use code_code_core::terminal::{TerminalScreen, TerminalSize, ScreenLine, ScreenRun, ScreenColor, CellStyle};
use code_code_remote_protocol::screen::ScreenDelta;
use code_code_remote_client::ssh::{PasswordNeeded, Reached, Untrusted};
use code_code_remote_client::{Event, Session};
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{ClientMessage, Entry, Listing, PROTOCOL, Request, Response, ServerMessage, WorkspaceData};
use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use super::{PROJECT, ScriptedHost, agent};
use crate::machine::Dial;
use crate::profiles::Profile;

/// The computer, as its code-code names it.
const COMPUTER: &str = "me@scripted";

/// The fingerprint of the machine's host key, trusted on the first connection.
pub const FINGERPRINT: &str = "SHA256:c2NyaXB0ZWQgbWFjaGluZSBob3N0IGtleQ";

/// The kind of the project the agent works in, which runs.
const API_KIND: &str = "rust";

/// The branch the scripted project is on.
const BRANCH: &str = "main";

/// The file the agent changes, in the project's folder.
const CHANGED: &str = "src/session.rs";

/// The other folders of the machine's home; one of them is a project the
/// phone can open.
const FOLDERS: [&str; 2] = ["web", "notes"];

/// The kind of a folder with a `package.json`, as the Node.js plugin claims it.
const PACKAGE_KIND: &str = "nodejs";

/// The id of the tab of the project's app while it runs.
const APP_TAB: &str = "app-1";

/// The folder whose threads choose where they work: the project, or a sandbox.
const CHOOSING: &str = "notes";

/// The choice of a sandbox of a thread's own.
const SANDBOX: &str = "sandbox";

/// The field of a sandbox's settings that names it.
const SANDBOX_NAME: &str = "name";

/// The kind of the SQL servers its form adds, as the SQL plugin has it.
const SQL_KIND: &str = "sql";

/// The kind of a solution file, as the .NET plugin claims it.
const SOLUTION_KIND: &str = "dotnet";

/// What the project prints while it runs.
const RUN_OUTPUT: &str = "   Compiling api v0.1.0
    Finished `dev` profile in 2.41s
     Running `target/debug/api`
Listening on http://127.0.0.1:8080
GET /login 200 3ms
GET /sessions/42 200 1ms";

/// The bytes a connection holds on its way, each way.
const BUFFER: usize = 256 * 1024;

/// The largest chat frame, as the host's clients take them.
const MAX_FRAME: usize = 256 * 1024 * 1024;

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
    /// The document tabs the explorer opens, by project and thread.
    workspaces: HashMap<(PathBuf, Option<String>), (WorkspaceId, WorkspaceData)>,
    /// The connections watching the projects, each by what goes to it.
    watchers: Vec<mpsc::UnboundedSender<Value>>,
    /// Whether the project runs.
    running: bool,
    make_task: Option<String>,
    /// The connections' work; dropping it hangs them up.
    connections: JoinSet<()>,
    /// The account's password while the machine doesn't know the phone's key;
    /// signing in with it adds the key.
    password: Option<String>,
    /// The fingerprint of the host key it shows.
    host_key: String,
    /// The shells open in its projects, the last opened last.
    shells: Vec<Shell>,
    /// The number of the next shell opened.
    next_shell: usize,
    /// How many times each tool was run, by its name, a project was asked
    /// to open (`OpenProject`), held or not, and a chat opened (`OpenChat`)
    /// or closed (`CloseChat`).
    calls: HashMap<String, usize>,
    /// What waits for its gate before it is answered, by name (a tool's, or
    /// `OpenProject`): the next one asked.
    held: HashMap<String, Arc<Notify>>,
    /// The projects reviewed to close by, by the review's id: nothing is unsaved in them.
    reviews: HashMap<u64, PathBuf>,
    /// Whether `get_git_changes` gives no versions to revert by, as a
    /// code-code from before them.
    #[cfg(test)]
    omit_versions: bool,
}

impl ScriptedMachine {
    /// A machine whose home is `home`, by its real path as code-code names
    /// folders, its agent taking steps `pace` apart. Must be called within a
    /// tokio runtime.
    pub async fn start(home: &Path, pace: Duration) -> Result<Self> {
        std::fs::create_dir_all(home)?;
        let home = &std::fs::canonicalize(home)?;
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
            workspaces: HashMap::new(),
            watchers: Vec::new(),
            running: false,
            make_task: None,
            connections: JoinSet::new(),
            password: None,
            host_key: FINGERPRINT.to_owned(),
            shells: Vec::new(),
            next_shell: 1,
            calls: HashMap::new(),
            held: HashMap::new(),
            reviews: HashMap::new(),
            #[cfg(test)]
            omit_versions: false,
        };
        Ok(Self { inner: Arc::new(Inner { host, home: home.to_path_buf(), state: Mutex::new(state) }) })
    }

    /// Give no versions to revert by from now on, as a code-code from before them.
    #[cfg(test)]
    pub(crate) fn omit_versions(&self) {
        self.inner.lock().omit_versions = true;
    }

    /// Its home folder.
    pub fn home(&self) -> &Path {
        &self.inner.home
    }

    /// The scripted agents' host behind it.
    pub fn host(&self) -> &ScriptedHost {
        &self.inner.host
    }

    /// The machine went away: every connection to it ends.
    pub fn hang_up(&self) {
        let mut state = self.inner.lock();
        state.connections.abort_all();
        state.watchers.clear();
    }

    /// The machine doesn't know the phone's key: it lets the phone in once
    /// with the account's `password`, which adds the key.
    pub fn ask_password(&self, password: &str) {
        self.inner.lock().password = Some(password.to_owned());
    }

    /// The machine was reinstalled, or someone is in between: it shows the
    /// host key `fingerprint` from now on.
    pub fn change_host_key(&self, fingerprint: &str) {
        self.inner.lock().host_key = fingerprint.to_owned();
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

    #[cfg(test)]
    pub fn offer_make_tasks(&self) {
        self.inner.lock().make_task = Some("dev".into());
    }

    /// The lines typed in the shell `id`, if it is open.
    #[cfg(test)]
    pub fn typed(&self, id: &str) -> Option<Vec<String>> {
        self.inner.lock().shells.iter().find(|shell| shell.id == id).map(|shell| shell.typed.clone())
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
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        let this = self.clone();
        self.inner.lock().connections.spawn(async move { this.serve(theirs).await });
        Session::connect(ours).await
    }

    /// Speak the remote protocol over `stream`, as `code-code --remote-stdio` does.
    async fn serve(self, stream: DuplexStream) {
        let (input, output) = tokio::io::split(stream);
        let mut heard = FramedRead::new(input, Codec::default());
        let (out, mut to_send) = mpsc::unbounded_channel::<Value>();
        let mut work = JoinSet::new();
        work.spawn(async move {
            let mut said = FramedWrite::new(output, Codec::default());
            while let Some(message) = to_send.recv().await {
                if said.send(message).await.is_err() {
                    break;
                }
            }
        });
        let mut chats: HashMap<u64, mpsc::UnboundedSender<String>> = HashMap::new();
        let mut next_chat = 1;
        let mut watches = HashMap::new();
        while let Some(Ok(message)) = heard.next().await {
            let Ok(message) = serde_json::from_value::<ClientMessage>(message) else {
                continue;
            };
            match message {
                ClientMessage::Hello { .. } => {
                    let welcome = ServerMessage::Welcome {
                        version: code_code_remote_protocol::version(),
                        frontend: FrontendId::next(),
                        computer: COMPUTER.into(),
                        home: Some(self.inner.home.clone()),
                        protocol: Some(PROTOCOL),
                        openings: Vec::new(),
                        forms: vec![(SQL_KIND.to_owned(), sql_form())],
                        looks: looks(),
                    };
                    say(&out, &welcome);
                }
                ClientMessage::Request { id, request: Request::OpenChat } => {
                    *self.inner.lock().calls.entry("OpenChat".to_owned()).or_default() += 1;
                    let chat = next_chat;
                    next_chat += 1;
                    say(&out, &ServerMessage::Response { id, result: Ok(Response::Chat { chat }) });
                    chats.insert(chat, self.open_chat(chat, out.clone(), &mut work).await);
                }
                ClientMessage::Request { id, request } => {
                    let held = {
                        let mut state = self.inner.lock();
                        if let Some(name) = named(&request)
                            && !matches!(request, Request::Tool { .. } | Request::ThreadTool { .. })
                        {
                            *state.calls.entry(name.to_owned()).or_default() += 1;
                        }
                        named(&request).and_then(|name| state.held.remove(name))
                    };
                    if let Some(gate) = held {
                        gate.notified().await;
                    }
                    let result = match self.check_revision(&request).await {
                        Ok(()) => match request {
                            Request::WatchTerminal { watch, tab, .. } => {
                                watches.insert(watch, tab);
                                self.terminal_frame(&watches, watch, None, &out)
                            }
                            Request::TerminalInput { watch, action } => self.terminal_frame(&watches, watch, Some(action), &out),
                            request => self.respond(request, &out).await,
                        },
                        Err(err) => Err(err),
                    }
                    .map_err(|err| format!("{err:#}"));
                    let attached = match &result {
                        Ok(Response::Attached { workspace, .. }) => Some(*workspace),
                        _ => None,
                    };
                    say(&out, &ServerMessage::Response { id, result });
                    if let Some(workspace) = attached {
                        self.inner.lock().send_tabs(workspace, &out);
                    }
                }
                ClientMessage::Chat { chat, frame } => {
                    if let Some(chat) = chats.get(&chat) {
                        let _ = chat.send(frame);
                    }
                }
                ClientMessage::UnwatchTerminal { watch } => { watches.remove(&watch); }
                ClientMessage::CloseChat { chat } => {
                    *self.inner.lock().calls.entry("CloseChat".to_owned()).or_default() += 1;
                    chats.remove(&chat);
                }
                ClientMessage::Tunnel { .. } | ClientMessage::CloseTunnel { .. } => {}
            }
        }
    }

    /// Refuse `request`, about a chat's thread's workspace as of a revision of where
    /// it works, when the thread works elsewhere since, as the host keeps it: as
    /// code-code refuses it.
    async fn check_revision(&self, request: &Request) -> Result<()> {
        let (thread, expected) = match request {
            Request::WatchTerminal { thread: Some((thread, revision)), .. } => (thread, *revision),
            Request::ThreadTool { thread_id, expected_revision, .. } | Request::AttachThread { thread_id, expected_revision, .. } => {
                (thread_id, code_code_remote_protocol::required_revision(*expected_revision)?)
            }
            _ => return Ok(()),
        };
        let revision = self.inner.host.workspace_revision(thread.clone()).await?;
        anyhow::ensure!(revision == expected, "Thread {thread} works elsewhere since (revision {revision}, not {expected}): look again where it works");
        Ok(())
    }

    /// A connection to the agents' host as chat `chat`: the host's frames go
    /// out as `ChatFrame`s, and the frames sent to the returned sender go to it.
    async fn open_chat(&self, chat: u64, out: mpsc::UnboundedSender<Value>, work: &mut JoinSet<()>) -> mpsc::UnboundedSender<String> {
        let (to_host, mut frames) = mpsc::unbounded_channel::<String>();
        let Ok(stream) = agent_chat_connect::Link::open(&self.inner.host.link()).await else {
            say(&out, &ServerMessage::ChatEnded { chat });
            return to_host;
        };
        let (from_host, into_host) = tokio::io::split(stream);
        let codec = || LengthDelimitedCodec::builder().max_frame_length(MAX_FRAME).new_codec();
        let mut host_said = FramedRead::new(from_host, codec());
        work.spawn(async move {
            while let Some(Ok(frame)) = host_said.next().await {
                let frame = String::from_utf8_lossy(&frame).into_owned();
                say(&out, &ServerMessage::ChatFrame { chat, frame });
            }
            say(&out, &ServerMessage::ChatEnded { chat });
        });
        let mut to_say = FramedWrite::new(into_host, codec());
        work.spawn(async move {
            while let Some(frame) = frames.recv().await {
                if to_say.send(Bytes::from(frame)).await.is_err() {
                    break;
                }
            }
        });
        to_host
    }

    /// The answer to `request`, from the connection whose messages go to `out`: about
    /// a new thread's workspace once Git said what the project's checkout is.
    async fn respond(&self, request: Request, out: &mpsc::UnboundedSender<Value>) -> Result<Response> {
        match request {
            Request::NewThread { project_path } => {
                let prepared = prepared(self.project(&project_path)?, None, FormValues::new()).await?;
                Ok(Response::NewThread(serde_json::to_value(PersonThread::of(&prepared))?))
            }
            Request::ThreadChoices { project_path } => Ok(Response::ThreadChoices(thread_choices(self.project(&project_path)?).await?)),
            Request::ConfigureThread { project_path, choice, values } => Ok(Response::PreparedThread(prepared(self.project(&project_path)?, Some(choice), values).await?)),
            Request::ThreadTool { name, thread_id, expected_revision: Some(revision), args, .. }
                if name == code_code_chat::branches::SWITCH_THREAD_BRANCH =>
            {
                let branch = args["branch"].as_str().context("Missing branch")?;
                self.inner.host.switch_branch(thread_id, revision, branch.into()).await?;
                Ok(Response::Tool(Value::Null))
            }
            request => self.answer(request, out),
        }
    }

    /// The open project at `path`.
    fn project(&self, path: &Path) -> Result<RemoteProjectInfo> {
        self.inner.lock().project(path).cloned()
    }

    /// The answer to `request`, from the connection whose messages go to `out`.
    fn answer(&self, request: Request, out: &mpsc::UnboundedSender<Value>) -> Result<Response> {
        let mut state = self.inner.lock();
        match request {
            Request::ListProjects => Ok(Response::Projects(state.projects.clone())),
            Request::WatchProjects => {
                state.watchers.push(out.clone());
                Ok(Response::Projects(state.projects.clone()))
            }
            Request::ListDirectory { path } => listing(path.unwrap_or_else(|| self.inner.home.clone())).map(Response::Directory),
            Request::OpenProject { path } => {
                let opened = opened(&path)?;
                if !state.projects.contains(&opened) {
                    state.projects.push(opened.clone());
                    state.tell_watchers();
                }
                Ok(Response::Project(opened))
            }
            Request::CloseProject { path, .. } => {
                state.close(&path);
                Ok(Response::Reply(Reply::Done))
            }
            Request::ReviewClose { path } => {
                state.project(&path)?;
                let review = state.reviews.keys().max().map_or(1, |last| last + 1);
                state.reviews.insert(review, path);
                Ok(Response::CloseReview(RemoteCloseReview { review, unsaved: Vec::new() }))
            }
            Request::CloseReviewed { review, .. } => {
                let path = state.reviews.remove(&review).ok_or_else(|| anyhow!("That review of unsaved files is gone: review them again"))?;
                state.close(&path);
                Ok(Response::Reply(Reply::Done))
            }
            Request::Tool { name, args } => self.tool(&mut state, &name, &args).map(Response::Tool),
            Request::ThreadTool { name, args, .. } => {
                *state.calls.entry(format!("{name} in a thread")).or_default() += 1;
                self.tool(&mut state, &name, &args).map(Response::Tool)
            }
            Request::WatchMachines => Ok(Response::Machines(Vec::new())),
            Request::OpenTunnel { machine, .. } => bail!("No machine {machine} added here"),
            Request::TestForm { kind, values } if kind == SQL_KIND => Ok(Response::Tested(format!("Reached {} from {COMPUTER}", values.get("engine").map_or("", String::as_str)))),
            Request::CreateProject { kind, values } if kind == SQL_KIND => {
                let name = values.get("name").cloned().unwrap_or_default();
                let added = RemoteProjectInfo { path: self.inner.home.join(format!("{name}.sqlserver")), dir: self.inner.home.clone(), name, kind: SQL_KIND.into(), detail: String::new() };
                state.projects.push(added.clone());
                state.tell_watchers();
                Ok(Response::Project(added))
            }
            Request::TestForm { kind, .. } | Request::CreateProject { kind, .. } => bail!("No form makes {kind} projects here"),
            Request::EditForm { .. } | Request::EditProject { .. } => bail!("The scripted machine changes no projects made from forms"),
            Request::NewThread { .. } | Request::ThreadChoices { .. } | Request::ConfigureThread { .. } => unreachable!("answered in respond"),
            Request::Attach { path } => state.attach(path, None, None),
            Request::AttachThread { project_path, thread_id, expected_revision } => state.attach(project_path, Some(thread_id), expected_revision),
            Request::Detach { .. } => Ok(Response::Reply(Reply::Done)),
            Request::Command { workspace, command } => state.command(workspace, command, out).map(Response::Reply),
            Request::EditDocument { .. } => bail!("The scripted machine has no editor"),
            Request::WatchTerminal { .. } | Request::TerminalInput { .. } | Request::OpenChat => unreachable!("chats open in serve"),
        }
    }

    /// The changes of the project, as `get_git_changes` lists them with
    /// `include_revert_versions`: its changed file while it differs from the
    /// file before the agent's edit, then each file added to the project
    /// since, untracked; each with the version of its contents.
    fn git_changes(&self) -> Result<Value> {
        let dir = &self.inner.host.dir;
        let mut changes = Vec::new();
        let changed = dir.join(CHANGED);
        if std::fs::read_to_string(&changed)? != agent::SESSION_RS {
            changes.push(json!({ "path": text(&changed), "relative_path": CHANGED, "kind": "modified", "revert_version": version(&changed)? }));
        }
        let mut files = Vec::new();
        files_under(dir, &mut files)?;
        for file in files {
            let relative = file.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
            if relative != CHANGED {
                changes.push(json!({ "path": text(&file), "relative_path": relative, "kind": "untracked", "revert_version": version(&file)? }));
            }
        }
        Ok(json!({ "repository": text(dir), "branch": BRANCH, "changes": changes }))
    }

    /// Undo the `reviewed` changes, as `revert_git_changes` does with
    /// `reviewed_changes`: none when one changed since its version was given;
    /// else the changed file goes back to before the agent's edit, and an
    /// added file is deleted. Then the changes left.
    fn revert_git_changes(&self, reviewed: &Value) -> Result<Value> {
        let dir = &self.inner.host.dir;
        let reviewed = reviewed.as_array().context("reviewed_changes must be a list of changes")?;
        let mut files = Vec::new();
        for change in reviewed {
            let (Some(path), Some(seen)) = (change["relative_path"].as_str(), change["revert_version"].as_str()) else {
                bail!("reviewed_changes must be a list of {{ relative_path, revert_version }}");
            };
            let file = dir.join(path);
            if !file.is_file() {
                bail!("{path} has no change any more: nothing was reverted. Look at the changes again.");
            }
            if version(&file)? != seen {
                bail!("{path} changed since it was looked at: nothing was reverted. Look at the changes again.");
            }
            files.push(file);
        }
        for file in files {
            match file == dir.join(CHANGED) {
                true => std::fs::write(&file, agent::SESSION_RS)?,
                false => std::fs::remove_file(&file)?,
            }
        }
        self.git_changes()
    }

    /// What tool `name` answers for `args`: those the phone uses, as code-code's do.
    fn tool(&self, state: &mut State, name: &str, args: &Value) -> Result<Value> {
        *state.calls.entry(name.to_owned()).or_default() += 1;
        let project = args["project"].as_str().unwrap_or_default();
        let api = text(&self.inner.host.dir) == project;
        match name {
            #[cfg(test)]
            "get_artifact" if args["name"] == "session-report" => Ok(json!({ "html": "<p>Session report</p>" })),
            "get_git_changes" if api && args["diff"] == true => {
                let mut listing = self.git_changes()?;
                for change in listing["changes"].as_array_mut().unwrap() {
                    if change["path"] == args["path"] {
                        change["context_lines"] = args["context_lines"].clone();
                        change["diff"] = json!("--- a/src/session.rs\n+++ b/src/session.rs\n@@ -1 +1 @@\n-fn before() {}\n+fn after() {}\n");
                    }
                }
                Ok(listing)
            }
            #[cfg(test)]
            "get_git_changes" if api && state.omit_versions => {
                let mut listing = self.git_changes()?;
                for change in listing["changes"].as_array_mut().unwrap() {
                    change.as_object_mut().unwrap().remove("revert_version");
                }
                Ok(listing)
            }
            "get_git_changes" if api => self.git_changes(),
            "revert_git_changes" if api => self.revert_git_changes(&args["reviewed_changes"]),
            "get_git_changes" => Ok(json!({ "repository": null })),
            "read_file" => {
                let path = args["path"].as_str().context("read_file takes a path")?;
                if args["image"] == true {
                    let bytes = code_code_core::document::read_image(Path::new(path))?;
                    return Ok(json!({ "path": path, "image_base64": BASE64.encode(bytes) }));
                }
                let content = std::fs::read_to_string(path).with_context(|| format!("No file {path} here"))?;
                let lines: Vec<&str> = content.lines().collect();
                let count = args["line_count"].as_u64().map_or(lines.len(), |count| count as usize);
                let start = args["start_line"].as_u64().unwrap_or(1) as usize;
                let shown: Vec<_> = lines.iter().skip(start - 1).take(count).copied().collect();
                Ok(json!({ "path": path, "total_lines": lines.len(), "start_line": start, "line_count": shown.len(), "unsaved": false, "text": shown.join("\n") }))
            }
            "list_files" => {
                let path = args["path"].as_str().map_or_else(|| PathBuf::from(project), PathBuf::from);
                Ok(json!({ "tree": tree_row(&path, true)? }))
            }
            "search_files" => {
                let query = args["query"].as_str().context("search_files takes a query")?;
                let mut files = Vec::new();
                search(Path::new(project), &query.to_lowercase(), &mut files)?;
                let total: usize = files.iter().map(|file: &Value| file["matches"].as_array().map_or(0, Vec::len)).sum();
                Ok(json!({ "files": files, "total_matches": total, "truncated": false }))
            }
            "get_status" if api => {
                let mut run = json!({ "state": if state.running { "running" } else { "idle" }, "starts": PROJECT, "how": "cargo run" });
                if let Some(task) = &state.make_task {
                    run["starts"] = json!(format!("make {task}"));
                    run["how"] = json!("Make");
                    run["options"] = json!([{"section":"Make task","choices":[
                        {"id":"dev","label":"make dev","selected":task=="dev"},
                        {"id":"test","label":"make test","selected":task=="test"}
                    ]}]);
                }
                Ok(json!({ "project": project, "kind": API_KIND, "status": "Ready", "run": run }))
            }
            "get_status" => Ok(json!({ "project": project, "kind": FOLDER_KIND, "status": "Ready" })),
            "set_run_options" if state.make_task.is_some() => {
                let task = args["options"]["Make task"].as_str().context("missing Make task")?;
                state.make_task = Some(task.into());
                Ok(json!({}))
            }
            "start" => {
                state.running = true;
                Ok(json!({ "state": "running" }))
            }
            "stop" => {
                state.running = false;
                Ok(json!({ "state": "idle" }))
            }
            "get_terminal_output" if state.running && args["terminal"].is_null() => Ok(json!({ "title": PROJECT, "total_lines": RUN_OUTPUT.lines().count(), "text": RUN_OUTPUT })),
            "get_terminal_output" if args["terminal"] == APP_TAB && state.running => Ok(json!({ "id": APP_TAB, "title": PROJECT, "kind": "app", "total_lines": RUN_OUTPUT.lines().count(), "text": RUN_OUTPUT })),
            "get_terminal_output" if args["terminal"].is_string() => {
                let shell = state.shell(&args["terminal"])?;
                let text = shell.typed.iter().map(|line| format!("$ {line}\n")).collect::<String>() + "$";
                Ok(json!({ "id": shell.id, "title": shell.title, "kind": "shell", "total_lines": text.lines().count(), "text": text }))
            }
            "get_terminal_output" => bail!("No bottom-panel tab is selected; use list_terminals"),
            "list_terminals" => {
                let app = state.running.then(|| json!({ "id": APP_TAB, "title": PROJECT, "kind": "app", "running": true, "accepts_input": false }));
                let tabs = state.shells.iter().map(Shell::tab).chain(app).collect::<Vec<_>>();
                Ok(json!({ "tabs": tabs, "active_tab": state.running.then_some(APP_TAB) }))
            }
            "open_terminal" => {
                let number = state.next_shell;
                state.next_shell += 1;
                let shell = Shell { id: format!("terminal-{number}"), title: format!("Terminal {number}"), typed: Vec::new(), line: String::new(), size: TerminalSize::default() };
                let tab = shell.tab();
                state.shells.push(shell);
                Ok(tab)
            }
            "close_terminal" => {
                let id = state.shell(&args["terminal"])?.id.clone();
                state.shells.retain(|shell| shell.id != id);
                Ok(json!({ "closed": { "id": id } }))
            }
            _ => Err(anyhow!("No tool {name} here")),
        }
    }
    fn terminal_frame(&self, watches: &HashMap<u64, String>, watch: u64, action: Option<TerminalAction>, out: &mpsc::UnboundedSender<Value>) -> Result<Response> {
        let id = watches.get(&watch).context("Not watching this shell")?;
        let mut state = self.inner.lock();
        let shell = state.shells.iter_mut().find(|s| s.id == *id).context("Shell closed")?;
        match action {
            Some(TerminalAction::Resize(size)) => shell.size = size,
            Some(TerminalAction::Paste(text)) => shell.line.push_str(&text),
            Some(TerminalAction::Type(bytes)) => {
                for ch in String::from_utf8(bytes)?.chars() {
                    match ch {
                        '\r' => shell.typed.push(std::mem::take(&mut shell.line)),
                        '\x7f' => { shell.line.pop(); }
                        '\x03' => shell.line.clear(),
                        ch => shell.line.push(ch),
                    }
                }
            }
            _ => {}
        }
        let frame = if shell.typed.last().is_some_and(|line| line == "exit") {
            state.shells.retain(|shell| shell.id != *id);
            None
        } else {
            let mut screen = TerminalScreen::default();
            for text in shell.typed.iter().chain([&shell.line]).map(|line| format!("$ {line}")) {
                let run = ScreenRun { len: text.len(), fg: ScreenColor::Foreground, bg: ScreenColor::Background, style: CellStyle::default() };
                screen.lines.push(ScreenLine { text, runs: vec![run] });
            }
            screen.lines.resize_with(shell.size.lines, ScreenLine::default);
            Some((shell.size, ScreenDelta::between(&TerminalScreen::default(), &screen)))
        };
        say(out, &ServerMessage::TerminalFrame { watch, frame });
        Ok(Response::Reply(Reply::Done))
    }

}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A shell open in a project of the machine.
struct Shell {
    id: String,
    title: String,
    /// The lines typed in it, each with Enter.
    typed: Vec<String>,
    line: String,
    size: TerminalSize,
}

impl Shell {
    /// Its tab, as `list_terminals` lists it.
    fn tab(&self) -> Value {
        json!({ "id": self.id, "title": self.title, "kind": "shell", "running": true, "accepts_input": true })
    }
}

impl State {
    fn attach(&mut self, project: PathBuf, thread: Option<String>, revision: Option<u64>) -> Result<Response> {
        self.project(&project)?;
        let (workspace, _) = self.workspaces.entry((project, thread)).or_insert_with(|| (WorkspaceId::next(), WorkspaceData::default()));
        Ok(Response::Attached { workspace: *workspace, revision })
    }

    fn send_tabs(&self, workspace: WorkspaceId, out: &mpsc::UnboundedSender<Value>) {
        let (_, data) = self.workspaces.values().find(|(id, _)| *id == workspace).unwrap();
        let update = data.update_from(&WorkspaceData::default(), &Default::default());
        say(out, &ServerMessage::Update { workspace, update: Box::new(update) });
    }

    fn command(&mut self, workspace: WorkspaceId, command: Command, out: &mpsc::UnboundedSender<Value>) -> Result<Reply> {
        let (_, data) = self.workspaces.values_mut().find(|(id, _)| *id == workspace).context("The project was closed")?;
        let docs = &mut data.docs;
        match command {
            Command::OpenFile { path, .. } if code_code_core::document::is_image(&path) => {
                if !docs.iter().any(|doc| doc.is_file(&path)) {
                    docs.add_image(path);
                }
            }
            Command::ImageBytes { id } => {
                let doc = docs.iter().find(|doc| doc.id() == id).context("The image was closed")?;
                return Ok(Reply::Bytes(std::fs::read(&doc.path)?));
            }
            Command::CloseDocument { id, .. } => {
                let ix = docs.position(|doc| doc.id() == id).context("The image was closed")?;
                docs.remove(ix);
            }
            _ => bail!("Unknown workspace command"),
        }
        self.send_tabs(workspace, out);
        Ok(Reply::Done)
    }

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

    /// Take the project at `path` off the list.
    fn close(&mut self, path: &Path) {
        self.projects.retain(|project| project.path != path);
        self.tell_watchers();
    }
}

impl Dial for ScriptedMachine {
    /// The scripted machine, whatever the profile's address; its host key is
    /// [`FINGERPRINT`] until it changes, trusted on the first connection as a
    /// real machine's is.
    fn dial(&self, profile: &Profile, password: Option<String>) -> Pin<Box<dyn Future<Output = Result<Reached>> + Send>> {
        let this = self.clone();
        let pinned = profile.fingerprint.clone();
        Box::pin(async move {
            this.sign_in(pinned, password.as_deref())?;
            let fingerprint = this.inner.lock().host_key.clone();
            let (session, events) = this.connect().await?;
            Ok(Reached { session, events, fingerprint })
        })
    }
}

/// Where a new thread of `project` can work, as code-code's plugins offer it: the
/// project itself, and in a Git repository a worktree of its own; for the folder
/// [`CHOOSING`], a sandbox of its own in place of the worktree, asked its name.
async fn thread_choices(project: RemoteProjectInfo) -> Result<ThreadChoices> {
    if project.name != CHOOSING {
        return Ok(tokio::task::spawn_blocking(move || checkout_choices_in(&project.dir)).await?);
    }
    let name = FormField::new(SANDBOX_NAME, "Name", FieldKind::Text).required();
    let form = Form { title: "Sandbox".into(), fields: vec![name], submit: "Start".into(), test: None };
    let sandbox = ThreadChoice { id: SANDBOX.into(), label: "Sandbox".into(), description: "A model of its own, shared with no other thread".into(), form: Some(form), provisioning: Provisioning::NewInstance, unavailable: None };
    Ok(ThreadChoices { choices: vec![ThreadChoice::local("The project itself, shared with the other threads"), sandbox], default: LOCAL.into(), agent_default: None })
}

/// The workspace of a person's new thread of `project`, in the choice `choice`
/// (the default when `None`), set up with `values`, as code-code's plugins check
/// and set it up.
async fn prepared(project: RemoteProjectInfo, choice: Option<String>, values: FormValues) -> Result<PreparedThread> {
    let (path, kind) = (project.path.clone(), project.kind.clone());
    let files = kind != SQL_KIND;
    let choices = thread_choices(project).await?;
    let chosen = choices.choose(Requester::Person, choice.as_deref())?;
    ensure_choosable(chosen, &values)?;
    let configured = match chosen.provisioning {
        Provisioning::NewInstance => {
            let name = &values[SANDBOX_NAME];
            ConfiguredThread { settings: Some(ThreadSettings { version: 1, value: json!({ "name": name }).to_string() }), label: Some(format!("Sandbox {name}")) }
        }
        Provisioning::ReuseOriginal | Provisioning::MappedCheckout => ConfiguredThread::default(),
    };
    let pinned = choices.pins(&chosen.id);
    Ok(PreparedThread { project: path, kind, files, choice: chosen.id.clone(), provisioning: chosen.provisioning, configured, pinned })
}

/// Send `message` to the connection.
fn say(out: &mpsc::UnboundedSender<Value>, message: &ServerMessage) {
    let _ = out.send(json!(message));
}

/// The folder `dir` as a project of the list: the agent's, which runs, is a
/// Rust project; the others are plain folders, which don't.
fn project(dir: &Path) -> RemoteProjectInfo {
    let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = if name == PROJECT { API_KIND } else { kind_of(dir).unwrap_or(FOLDER_KIND) };
    RemoteProjectInfo { name, path: dir.to_path_buf(), dir: dir.to_path_buf(), kind: kind.into(), detail: "main".into() }
}

/// How the scripted machine draws its kinds of project: a square in each kind's color,
/// as a machine with those plugins would say.
fn looks() -> Vec<KindLook> {
    let square = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16" rx="3"/></svg>"##;
    let look = |kind: &str, color: Option<u32>| KindLook { kind: kind.to_owned(), icon: square.to_owned(), color };
    vec![look(API_KIND, Some(0xe8936f)), look(PACKAGE_KIND, Some(0x8fcf6e)), look(SOLUTION_KIND, None), look(SQL_KIND, None)]
}

/// The form that adds a SQL server, as the SQL plugin's asks: which server,
/// its name, and whether to trust its certificate.
fn sql_form() -> Form {
    let engines = vec![("postgres".to_owned(), "PostgreSQL".to_owned()), ("sql_server".to_owned(), "SQL Server".to_owned())];
    let fields = vec![
        FormField::new("engine", "Server type", FieldKind::Dropdown(engines)).value("postgres"),
        FormField::new("name", "Name", FieldKind::Text).value("orders").required(),
        FormField::new("trust_certificate", "Trust the server's certificate", FieldKind::Checkbox).value("false").advanced(),
    ];
    Form { title: "Add SQL Server".into(), fields, submit: "Add".into(), test: Some("Test Connection".into()) }
}

/// The name `request` is held by ([`ScriptedMachine::hold_next`]), if it can be.
fn named(request: &Request) -> Option<&str> {
    match request {
        Request::OpenProject { .. } => Some("OpenProject"),
        Request::Command { command: Command::OpenFile { .. }, .. } => Some("OpenFile"),
        Request::Command { command: Command::ImageBytes { .. }, .. } => Some("ImageBytes"),
        Request::Command { command: Command::CloseDocument { .. }, .. } => Some("CloseDocument"),
        Request::Detach { .. } => Some("Detach"),
        Request::Tool { name, .. } | Request::ThreadTool { name, .. } => Some(name),
        _ => None,
    }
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
    Ok(RemoteProjectInfo { name, path: path.to_path_buf(), dir: dir.to_path_buf(), kind: SOLUTION_KIND.into(), detail: "main".into() })
}

/// The kind of project the folder or file at `path` is, as the plugins
/// claim them, if it is one: a folder with a `package.json`, or a solution.
fn kind_of(path: &Path) -> Option<&'static str> {
    if path.is_dir() {
        return path.join("package.json").is_file().then_some(PACKAGE_KIND);
    }
    (path.is_file() && path.extension().is_some_and(|extension| extension == "sln")).then_some(SOLUTION_KIND)
}

/// What is in the folder `path`, hidden entries left out, folders first.
fn listing(path: PathBuf) -> Result<Listing> {
    let read = std::fs::read_dir(&path).with_context(|| format!("No folder {} here", path.display()))?;
    let mut entries: Vec<Entry> = read
        .filter_map(|entry| entry.ok())
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| {
            let folder = entry.path().is_dir();
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = kind_of(&entry.path()).map(str::to_owned);
            Entry { name, path: entry.path(), folder, kind }
        })
        .filter(|entry| entry.folder || entry.kind.is_some())
        .collect();
    entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(Listing { parent: path.parent().map(Path::to_path_buf), path, entries })
}

/// `path` as a row of `list_files`' tree, with the rows of what is in it when
/// `with_children`, else only how many there are.
fn tree_row(path: &Path, with_children: bool) -> Result<Value> {
    let label = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    if !path.is_dir() {
        return Ok(json!({ "label": label, "kind": "file", "path": text(path) }));
    }
    let read = std::fs::read_dir(path).with_context(|| format!("No folder {} here", path.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    if !with_children {
        return Ok(json!({ "label": label, "kind": "folder", "path": text(path), "children_count": inside.len() }));
    }
    inside.sort_by(|a, b| b.is_dir().cmp(&a.is_dir()).then_with(|| a.file_name().cmp(&b.file_name())));
    let children = inside.iter().map(|child| tree_row(child, false)).collect::<Result<Vec<_>>>()?;
    Ok(json!({ "label": label, "kind": "folder", "path": text(path), "children": children }))
}

/// The version of the file at `path` to revert it by: its contents' hash.
fn version(path: &Path) -> Result<String> {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&std::fs::read(path)?, &mut hasher);
    Ok(format!("v1:{:x}", std::hash::Hasher::finish(&hasher)))
}

/// Add to `files` each file under `dir`, in the order of their paths.
fn files_under(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let read = std::fs::read_dir(dir).with_context(|| format!("No folder {} here", dir.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    inside.sort();
    for path in inside {
        if path.file_name().is_some_and(|name| name == ".git") {
            continue;
        }
        match path.is_dir() {
            true => files_under(&path, files)?,
            false => files.push(path),
        }
    }
    Ok(())
}

/// Add to `files` each file under `dir` with the lines holding `query`, which
/// is lowercase, as `search_files` answers them.
fn search(dir: &Path, query: &str, files: &mut Vec<Value>) -> Result<()> {
    let read = std::fs::read_dir(dir).with_context(|| format!("No folder {} here", dir.display()))?;
    let mut inside: Vec<PathBuf> = read.filter_map(|entry| entry.ok()).map(|entry| entry.path()).collect();
    inside.sort();
    for path in inside {
        if path.is_dir() {
            search(&path, query, files)?;
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let matches: Vec<Value> = content
            .lines()
            .enumerate()
            .filter_map(|(ix, line)| {
                let column = line.to_lowercase().find(query)?;
                Some(json!({ "line": ix + 1, "column": column + 1, "text": line }))
            })
            .collect();
        if !matches.is_empty() {
            files.push(json!({ "path": text(&path), "matches": matches }));
        }
    }
    Ok(())
}

/// A path as code-code's messages carry it.
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machine's steps, short for a test.
    const PACE: Duration = Duration::from_millis(20);

    #[tokio::test(flavor = "multi_thread")]
    async fn the_machine_lists_opens_and_tells_its_watchers() {
        let home = tempfile::tempdir().unwrap();
        let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
        let (session, mut events) = machine.connect().await.unwrap();
        assert_eq!(session.welcome().home.as_deref(), Some(machine.home()));
        let projects = session.watch_projects().await.unwrap();
        assert_eq!(projects.iter().map(|project| project.name.as_str()).collect::<Vec<_>>(), [PROJECT]);

        let home_listing = session.list_directory(None).await.unwrap();
        let names: Vec<&str> = home_listing.entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, [PROJECT, "notes", "web"]);
        let web = home_listing.entries.iter().find(|entry| entry.name == "web").unwrap();
        session.open_project(web.path.clone()).await.unwrap();
        let Some(Event::Projects(now)) = events.recv().await else {
            panic!("the watcher wasn't told");
        };
        assert_eq!(now.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_file_viewer_reads_past_a_blank_line_at_the_page_boundary() {
        let home = tempfile::tempdir().unwrap();
        let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
        let (session, _events) = machine.connect().await.unwrap();
        let api = session.watch_projects().await.unwrap().remove(0);
        let path = api.dir.join(CHANGED);
        let page = code_code_remote_protocol::files::FILE_LINES;
        std::fs::write(&path, "x\n".repeat(page - 1) + "\nlast line\n\n").unwrap();
        let file = crate::tools::read_file(session, Some(crate::tools::Target::project(api)), text(&path)).await.unwrap();
        assert_eq!(file.text, "x\n".repeat(page - 1) + "\nlast line\n");
        assert_eq!(machine.calls("read_file"), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn leaving_during_open_releases_the_image_tab_and_attachment() {
        let home = tempfile::tempdir().unwrap();
        let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
        let (session, _events) = machine.connect().await.unwrap();
        let api = session.list_projects().await.unwrap().remove(0);
        let gate = machine.hold_next("OpenFile");
        let opening = tokio::spawn(async move {
            session.open_image(api.path, None, api.dir.join("logo.ico")).await
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !machine.received_held("OpenFile") {
                tokio::task::yield_now().await;
            }
            opening.abort();
            assert!(opening.await.is_err());
            gate.notify_one();
            while machine.calls("Detach") == 0 {
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert_eq!(machine.calls("CloseDocument"), 1);
        assert_eq!(machine.calls("ImageBytes"), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_thread_s_tool_runs_only_while_the_thread_works_where_it_was_seen() {
        let home = tempfile::tempdir().unwrap();
        let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
        let (session, _events) = machine.connect().await.unwrap();
        let api = session.watch_projects().await.unwrap().remove(0);
        let dir = text(&api.dir);
        let thread = machine.host().draft_thread(dir.clone(), None, "Look around").await.unwrap();
        let revision = machine.host().workspace_revision(thread.0.clone()).await.unwrap();
        let args = json!({ "project": dir });
        session.thread_tool(api.path.clone(), thread.0.clone(), revision, "list_files", args.clone()).await.unwrap();
        let path = api.dir.join("logo.ico");
        let stale_image = session.open_image(api.path.clone(), Some((thread.0.clone(), revision + 1)), path).await;
        assert!(stale_image.is_err_and(|error| error.to_string().contains("works elsewhere since")));
        assert_eq!(machine.calls("OpenFile"), 0);
        let stale = session.thread_tool(api.path, thread.0, revision + 1, "list_files", args).await.unwrap_err();
        assert!(format!("{stale:#}").contains("works elsewhere since"), "{stale:#}");
        assert_eq!(machine.calls("list_files in a thread"), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hang_up_ends_the_session() {
        let home = tempfile::tempdir().unwrap();
        let machine = ScriptedMachine::start(home.path(), PACE).await.unwrap();
        let (_session, mut events) = machine.connect().await.unwrap();
        machine.hang_up();
        assert!(matches!(events.recv().await, Some(Event::Ended(_))));
    }
}
