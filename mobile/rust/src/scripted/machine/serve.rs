//! The connections to the scripted machine: what each says is answered as code-code's
//! remote server answers it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use bytes::Bytes;
use code_code_chat::closing::CLOSE_CHAT_THREAD;
use code_code_core::events::FrontendId;
use code_code_core::plugin::remote::{MachineLoad, RemoteCloseReview, RemoteProjectInfo, Usage};
use code_code_core::plugin::view::{FieldKind, Form, FormField};
use code_code_core::workspace::{Command, Reply, create_folder};
use code_code_remote_protocol::codec::Codec;
use code_code_remote_protocol::{ClientMessage, Entry, Listing, Peer, Request, Response, ServerMessage, Welcome};
use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

use super::threads::{prepared, thread_choices};
use super::{COMPUTER, SQL_KIND, ScriptedMachine, kind_of, looks, opened};

/// How busy it says it is, its disk nearly full.
const LOAD: MachineLoad = MachineLoad {
    cpu_percent: 34,
    memory: Usage { used_bytes: 12 << 30, total_bytes: 32 << 30 },
    disk: Some(Usage { used_bytes: 470 << 30, total_bytes: 500 << 30 }),
};

/// The largest chat frame, as the host's clients take them.
const MAX_FRAME: usize = 256 * 1024 * 1024;

impl ScriptedMachine {
    /// Speak the remote protocol over `stream`, as `code-code --remote-stdio` does.
    pub(super) async fn serve(self, stream: DuplexStream) {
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
        let mut tunnels: HashMap<u64, mpsc::UnboundedSender<Value>> = HashMap::new();
        let mut asking: HashMap<u64, (ScriptedMachine, Value)> = HashMap::new();
        let mut next_tunnel = 1;
        let mut watches = HashMap::new();
        while let Some(Ok(message)) = heard.next().await {
            let Ok(message) = serde_json::from_value::<ClientMessage>(message) else {
                continue;
            };
            match message {
                ClientMessage::Hello(_) => {
                    let welcome = Welcome {
                        peer: Peer::this(),
                        frontend: FrontendId::next(),
                        computer: COMPUTER.into(),
                        home: Some(self.inner.home.clone()),
                        openings: Vec::new(),
                        forms: vec![(SQL_KIND.to_owned(), sql_form())],
                        looks: looks(),
                        mcp_port: None,
                        ends_with_uis: false,
                    };
                    say(&out, &ServerMessage::Welcome(welcome));
                }
                ClientMessage::Request { id, request: Request::OpenChat } => {
                    *self.inner.lock().calls.entry("OpenChat".to_owned()).or_default() += 1;
                    let chat = next_chat;
                    next_chat += 1;
                    say(&out, &ServerMessage::Response { id, result: Ok(Response::Chat { chat }) });
                    chats.insert(chat, self.open_chat(chat, out.clone(), &mut work).await);
                }
                ClientMessage::Request { id, request: Request::OpenTunnel { machine, hello } } => {
                    let added = self.inner.lock().machines.iter().find(|(name, _)| *name == machine).map(|(_, added)| added.clone());
                    let Some(added) = added else {
                        say(&out, &ServerMessage::Response { id, result: Err(format!("No machine {machine} is added there")) });
                        continue;
                    };
                    let tunnel = next_tunnel;
                    next_tunnel += 1;
                    say(&out, &ServerMessage::Response { id, result: Ok(Response::Tunnel { tunnel }) });
                    if added.asks_password() {
                        say(&out, &password_asked(tunnel));
                        asking.insert(tunnel, (added, hello));
                    } else {
                        tunnels.insert(tunnel, open_tunnel(tunnel, &added, hello, out.clone(), &mut work));
                    }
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
                    say(&out, &ServerMessage::Response { id, result });
                }
                ClientMessage::Chat { chat, frame } => {
                    if let Some(chat) = chats.get(&chat) {
                        let _ = chat.send(frame);
                    }
                }
                ClientMessage::UnwatchNavigation { watch: _id } => {
                    #[cfg(test)]
                    self.inner.lock().navigation.take_if(|(watch, tx)| *watch == _id && tx.same_channel(&out));
                }
                ClientMessage::UnwatchTerminal { watch } => { watches.remove(&watch); }
                ClientMessage::CloseChat { chat } => {
                    *self.inner.lock().calls.entry("CloseChat".to_owned()).or_default() += 1;
                    chats.remove(&chat);
                }
                ClientMessage::Tunnel { tunnel, message } => {
                    if let Some(tunnel) = tunnels.get(&tunnel) {
                        let _ = tunnel.send(message);
                    }
                }
                ClientMessage::CloseTunnel { tunnel } => {
                    tunnels.remove(&tunnel);
                    asking.remove(&tunnel);
                }
                ClientMessage::AnswerTunnel { tunnel, answer } => {
                    let Some((added, hello)) = asking.remove(&tunnel) else {
                        continue;
                    };
                    match answer {
                        None => say(&out, &ServerMessage::TunnelEnded { tunnel, reason: "Permission denied (publickey,password).".into(), program_missing: false }),
                        Some(password) if added.takes_password(&password) => {
                            tunnels.insert(tunnel, open_tunnel(tunnel, &added, hello, out.clone(), &mut work));
                        }
                        Some(_) => {
                            say(&out, &password_asked(tunnel));
                            asking.insert(tunnel, (added, hello));
                        }
                    }
                }
                ClientMessage::WindowAnswer { .. } => {}
            }
        }
    }

    /// Refuse `request`, about a chat's thread's workspace as of a revision of where
    /// it works, when the thread works elsewhere since, as the host keeps it: as
    /// code-code refuses it.
    async fn check_revision(&self, request: &Request) -> Result<()> {
        let (thread, expected) = match request {
            Request::WatchNavigation { thread: Some((thread, revision)), .. } | Request::WatchTerminal { thread: Some((thread, revision)), .. } => (thread, *revision),
            Request::ThreadTool { thread_id, expected_revision, .. } | Request::AttachThread { thread_id, expected_revision, .. } => (thread_id, *expected_revision),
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
        #[cfg(test)]
        let mut held = self.inner.lock().holds_chats.subscribe();
        work.spawn(async move {
            while let Some(Ok(frame)) = host_said.next().await {
                #[cfg(test)]
                if held.wait_for(|held| !held).await.is_err() {
                    break;
                }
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
            Request::ThreadChoices { project_path } => Ok(Response::ThreadChoices(thread_choices(self.project(&project_path)?).await?)),
            Request::ConfigureThread { project_path, choice, values } => Ok(Response::PreparedThread(prepared(self.project(&project_path)?, choice, values).await?)),
            Request::ThreadTool { name, thread_id, expected_revision, args, .. }
                if name == code_code_chat::branches::SWITCH_THREAD_BRANCH =>
            {
                let branch = args["branch"].as_str().context("Missing branch")?;
                self.inner.host.switch_branch(thread_id, expected_revision, branch.into()).await?;
                Ok(Response::Tool(Value::Null))
            }
            Request::Tool { name, args } if name == CLOSE_CHAT_THREAD => {
                let thread = args["thread"].as_str().context("Missing thread")?;
                let running = self.inner.host.close(thread.into(), args["stop"] == true).await?;
                Ok(Response::Tool(json!({ "thread_id": thread, "closed": running.is_empty(), "running": running })))
            }
            request => self.answer(request, out),
        }
    }

    /// The answer to `request`, from the connection whose messages go to `out`.
    fn answer(&self, request: Request, out: &mpsc::UnboundedSender<Value>) -> Result<Response> {
        let mut state = self.inner.lock();
        match request {
            Request::WatchNavigation { watch: _id, .. } => {
                #[cfg(test)]
                { state.navigation = Some((_id, out.clone())); }
                Ok(Response::Reply(Reply::Done))
            }
            Request::ListProjects => Ok(Response::Projects(state.projects.clone())),
            Request::WatchProjects => {
                state.watchers.push(out.clone());
                Ok(Response::Projects(state.projects.clone()))
            }
            Request::ListDirectory { path } => listing(path.unwrap_or_else(|| self.inner.home.clone())).map(Response::Directory),
            Request::CreateFolder { parent, name } => create_folder(&parent, &name).and_then(listing).map(Response::Directory),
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
                Ok(Response::CloseReview(RemoteCloseReview { review, unsaved: state.unsaved.clone() }))
            }
            Request::CloseReviewed { review, how } => {
                let path = state.reviews.remove(&review).ok_or_else(|| anyhow!("That review of unsaved files is gone: review them again"))?;
                state.closed.push(how);
                state.close(&path);
                Ok(Response::Reply(Reply::Done))
            }
            Request::Tool { name, args } => self.tool(&mut state, &name, &args).map(Response::Tool),
            Request::ThreadTool { name, args, .. } => {
                *state.calls.entry(format!("{name} in a thread")).or_default() += 1;
                self.tool(&mut state, &name, &args).map(Response::Tool)
            }
            Request::WatchMachines => {
                state.machine_watchers.push(out.clone());
                Ok(Response::Machines(state.machine_names()))
            }
            #[cfg(test)]
            Request::ChangeMachines { change } => {
                state.change_machines(change)?;
                Ok(Response::Reply(Reply::Done))
            }
            Request::WatchLoad => {
                *state.calls.entry("WatchLoad".to_owned()).or_default() += 1;
                say(out, &ServerMessage::Load(LOAD));
                Ok(Response::Reply(Reply::Done))
            }
            Request::WatchCallers => {
                say(out, &ServerMessage::Callers(state.callers.clone()));
                state.caller_watchers.push(out.clone());
                Ok(Response::Reply(Reply::Done))
            }
            Request::ChangeCallers { change } => {
                state.change_callers(change);
                Ok(Response::Reply(Reply::Done))
            }
            Request::WatchTestMachine => {
                say(out, &ServerMessage::TestMachine(state.test_machine));
                Ok(Response::Reply(Reply::Done))
            }
            Request::SetTestMachine { on } => {
                state.test_machine = on;
                say(out, &ServerMessage::TestMachine(on));
                Ok(Response::Reply(Reply::Done))
            }
            Request::TestForm { kind, values } if kind == SQL_KIND => Ok(Response::Tested(format!("Reached {} from {COMPUTER}", values.get("engine").map_or("", String::as_str)))),
            Request::CreateProject { kind, values } if kind == SQL_KIND => {
                let name = values.get("name").cloned().unwrap_or_default();
                let added = RemoteProjectInfo { path: self.inner.home.join(format!("{name}.sqlserver")), dir: self.inner.home.clone(), name, kind: SQL_KIND.into(), detail: String::new(), tests_of: None };
                std::fs::write(&added.path, "{}")?;
                state.projects.push(added.clone());
                state.tell_watchers();
                Ok(Response::Project(added))
            }
            Request::TestForm { kind, .. } | Request::CreateProject { kind, .. } => bail!("No form makes {kind} projects here"),
            Request::EditForm { .. } | Request::EditProject { .. } => bail!("The scripted machine changes no projects made from forms"),
            _ => bail!("The phone asks no such thing of a machine"),
        }
    }
}

/// What tunnel `tunnel` asks as `ssh` does while the machine at its other end asks for a password.
fn password_asked(tunnel: u64) -> ServerMessage {
    ServerMessage::TunnelAsks { tunnel, prompt: format!("{COMPUTER}'s password: "), secret: true }
}

/// A connection to `machine` as tunnel `tunnel`, saying `hello` first: what it says
/// goes out as `Tunnelled`, and what is sent to the returned sender goes to it. It
/// ends once that sender is dropped.
fn open_tunnel(tunnel: u64, machine: &ScriptedMachine, hello: Value, out: mpsc::UnboundedSender<Value>, work: &mut JoinSet<()>) -> mpsc::UnboundedSender<Value> {
    let (to_machine, mut messages) = mpsc::unbounded_channel::<Value>();
    let _ = to_machine.send(hello);
    let (from_machine, into_machine) = tokio::io::split(machine.open());
    let mut heard = FramedRead::new(from_machine, Codec::default());
    work.spawn(async move {
        while let Some(Ok(message)) = heard.next().await {
            say(&out, &ServerMessage::Tunnelled { tunnel, message });
        }
        say(&out, &ServerMessage::TunnelEnded { tunnel, reason: "The machine went away".into(), program_missing: false });
    });
    let mut said = FramedWrite::new(into_machine, Codec::default());
    work.spawn(async move {
        while let Some(message) = messages.recv().await {
            if said.send(message).await.is_err() {
                return;
            }
        }
        let _ = said.close().await;
    });
    to_machine
}

/// Send `message` to the connection.
pub(super) fn say(out: &mpsc::UnboundedSender<Value>, message: &ServerMessage) {
    let _ = out.send(json!(message));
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
        Request::Attach { .. } | Request::AttachThread { .. } => Some("Attach"),
        Request::OpenProject { .. } => Some("OpenProject"),
        Request::Command { command: Command::OpenFile { .. }, .. } => Some("OpenFile"),
        Request::Command { command: Command::ImageBytes { .. }, .. } => Some("ImageBytes"),
        Request::Command { command: Command::CloseDocument { .. }, .. } => Some("CloseDocument"),
        Request::Detach { .. } => Some("Detach"),
        Request::Tool { name, .. } | Request::ThreadTool { name, .. } => Some(name),
        _ => None,
    }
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
