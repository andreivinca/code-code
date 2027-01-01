// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf:
// crates/loft-core/src/lib.rs, and changed: only what threads need is kept, and
// code-code's project threads (their role, IDE binding and worktree) are made here.

//! The core of the chat: Agentloft's core (`loft-core`) cut down to threads.
//! It handles the clients' requests about projects and threads, runs one
//! actor per active thread that drives its harness session (`thread.rs`,
//! copied, with its MCP servers and checkpoints changed), persists domain
//! events and fans them out on a broadcast bus together with ephemeral
//! streaming deltas.
//!
//! Agentloft's worktrees, pull requests, the browser, devices, terminals, voice and
//! automations are left out. The worktrees a project's threads work in are
//! code-code's own (`worktrees.rs`): made from the commit the original checkout
//! was at when the thread was made, never cleaned up here. `thread.rs` still calls into two of them
//! (`pull_requests`, `cleanup`): those modules are kept to what it calls.

mod asides;
mod checkout_gates;
mod checkpoints;
mod cleanup;
mod closing;
pub mod copilot;
// Copied whole: some of it serves forks, which the chat doesn't offer yet.
#[allow(dead_code)]
mod handoff;
mod item_pages;
mod limits;
mod project_threads;
mod pull_requests;
mod remote;
mod suggestions;
mod test_threads;
// Copied whole: some commands come from Agentloft features the chat leaves out.
#[allow(dead_code)]
mod thread;
mod titles;
mod waits;
mod workbench;
mod worktrees;

use anyhow::Result;
use loft_harness::Harness;
use loft_protocol::{
    Delta, ErrorBody, ErrorCode, Event, EventEnvelope, HarnessId, Item, ItemId, ItemStatus,
    PermissionMode, Project, ProjectId, Request, RequestStatus, Response, Snapshot, Thread,
    ThreadActivity, ThreadId, ThreadStatus, Topic, TurnStatus, WorkIn,
};
use loft_store::{Store, now_ms};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use thread::{ThreadCmd, ThreadHandle, Written};
pub use waits::Waits;
use tokio::sync::{broadcast, oneshot};

/// A committed event, streaming delta or transient storage error.
#[derive(Debug, Clone)]
pub enum BusMsg {
    /// Shared: the bus clones each message per subscriber.
    Event(Arc<EventEnvelope>),
    Delta(Delta),
    WriteFailed { thread_id: ThreadId, error: ErrorBody },
}

/// How agent sessions reach an MCP server of the host's own. The chat has
/// none yet: [`CoreOptions::mcp_bridge`] stays `None`.
#[derive(Debug, Clone)]
pub struct McpBridge {
    pub exe: PathBuf,
    pub home: PathBuf,
}

/// Names the thread an agent process works for, in its environment.
pub const THREAD_ENV: &str = "AGENTLOFT_THREAD_ID";

impl McpBridge {
    /// Where the commands agents run in their shells live; first on their
    /// `PATH`.
    pub fn bin_dir(&self) -> PathBuf {
        self.home.join("bin")
    }
}

type FileIndex = (std::time::Instant, Arc<Vec<String>>);

/// Slash commands per (harness, folder), with when they were asked.
type CommandCache =
    HashMap<(String, String), (std::time::Instant, Vec<loft_protocol::SlashCommandInfo>)>;

/// Uses an early reset of an agent's plan limits: the agent's environment and binary, which
/// reset (its service picks when `None`) and the attempt's key. Blocking.
pub type ResetLimits =
    fn(&HashMap<String, String>, Option<PathBuf>, Option<&str>, &str) -> anyhow::Result<loft_protocol::LimitReset>;

pub struct CoreOptions {
    /// Initial environment; callers inside `Core` must read [`Core::env`] or
    /// [`Core::env_async`] so background login-shell updates take effect.
    pub env: Arc<HashMap<String, String>>,
    pub config: loft_config::Config,
    /// Snapshot cadence for streaming items (ADR-0006: ≈250 ms).
    pub flush_interval: Duration,
    /// Attach an MCP server of the host's own to agent sessions.
    pub mcp_bridge: Option<McpBridge>,
    /// MCP servers every agent session gets, besides the host's own; each is
    /// told the session's thread ([`CoreOptions::mcp_servers_for`]).
    pub mcp_servers: Vec<loft_harness::McpServer>,
    /// Where chats (threads without a project) work.
    pub chats_dir: PathBuf,
    /// `config.toml`; its folder keeps what the user allowed.
    pub config_file: Option<PathBuf>,
    /// Where uploaded attachments are stored.
    pub attachments_dir: PathBuf,
    /// Where the worktrees of code-code's project threads are made, one folder each.
    pub worktrees_dir: PathBuf,
    /// How the agents that offer early resets of their limits use one, by agent.
    pub limit_resets: HashMap<HarnessId, ResetLimits>,
    /// Signals when background login-shell env capture has populated `Core`'s
    /// live env (`None` when env is already ready at construction time).
    pub env_ready: Option<tokio::sync::watch::Receiver<bool>>,
}

impl CoreOptions {
    /// [`CoreOptions::mcp_servers`] for the agent of `thread`: each started with
    /// `--thread <id>` after its own arguments, so it knows whose calls it serves.
    pub(crate) fn mcp_servers_for<'a>(
        &'a self,
        thread: &'a ThreadId,
    ) -> impl Iterator<Item = loft_harness::McpServer> + 'a {
        self.mcp_servers.iter().map(move |server| {
            let mut server = server.clone();
            server.args.extend(["--thread".to_owned(), thread.to_string()]);
            server
        })
    }
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            env: Arc::new(loft_config::process_env()),
            config: loft_config::Config::default(),
            flush_interval: Duration::from_millis(250),
            limit_resets: HashMap::new(),
            mcp_bridge: None,
            mcp_servers: Vec::new(),
            chats_dir: std::env::temp_dir().join("agent-chat-chats"),
            config_file: None,
            attachments_dir: std::env::temp_dir().join("agent-chat-attachments"),
            worktrees_dir: std::env::temp_dir().join("agent-chat-worktrees"),
            env_ready: None,
        }
    }
}

pub struct Core {
    store: Mutex<Store>,
    bus: broadcast::Sender<BusMsg>,
    harnesses: HashMap<String, Arc<dyn Harness>>,
    threads: Mutex<HashMap<ThreadId, ThreadHandle>>,
    /// In-progress items being streamed, overlaid on snapshots.
    live: Mutex<HashMap<ItemId, Item>>,
    /// Live config (starts as `opts.config`).
    config: std::sync::RwLock<loft_config::Config>,
    /// Live login environment (starts as `opts.env`).
    env: std::sync::RwLock<Arc<HashMap<String, String>>>,
    /// `ProbeHarness` cache (short TTL, cleared on config reload/update/env refresh)
    /// so multiple windows connecting at launch share one CLI probe.
    harness_status_cache:
        Mutex<HashMap<String, (std::time::Instant, loft_protocol::HarnessStatus)>>,
    /// `ListModels` answers per harness (probing Codex starts its CLI).
    models: Mutex<HashMap<String, Vec<loft_protocol::ModelInfo>>>,
    /// Harnesses whose `list_models` answered (with effort levels, which a
    /// session's own list lacks).
    models_listed: Mutex<std::collections::HashSet<String>>,
    /// Slash commands per (harness, folder), with when they were asked.
    commands: Mutex<CommandCache>,
    /// The plan limits each agent told (`PlanLimits`; `None` for one that doesn't
    /// report any), with when it was asked.
    plan_limits: Mutex<HashMap<String, (std::time::Instant, Option<serde_json::Value>)>>,
    /// File lists per directory for `FindFiles`, briefly cached.
    file_index: Mutex<HashMap<PathBuf, FileIndex>>,
    /// Held while a directory is walked for `file_index`, so that the key
    /// presses that arrive meanwhile wait for that walk instead of each
    /// starting another.
    file_walk: tokio::sync::Mutex<()>,
    /// Worktree setup commands to run before a thread's first prompt. The
    /// chat makes no worktrees, so nothing is ever put here.
    pending_setup: Mutex<HashMap<ThreadId, String>>,
    /// The worktree setup command the user allowed per project (by id),
    /// kept in `<home>/setup-approved.json`.
    setup_approved: Mutex<HashMap<String, String>>,
    default_model: Mutex<Option<loft_protocol::DefaultModel>>,
    /// The permission mode picked last, `Some(None)` being the agent's default.
    default_permission_mode: Mutex<Option<Option<loft_protocol::PermissionMode>>>,
    /// For a thread whose worktree was just made again: a notice for the
    /// conversation and a note for the agent. Empty in the chat, which
    /// makes no worktrees.
    pending_notes: Mutex<HashMap<ThreadId, (String, String)>>,
    /// Threads to carry on when their usage limit resets, and when that is
    /// (`limits.rs`).
    limit_resumes: Mutex<HashMap<ThreadId, i64>>,
    limit_wake: Arc<tokio::sync::Notify>,
    /// The id the next queued message gets.
    queued_ids: std::sync::atomic::AtomicU64,
    /// Held while a project's thread is made, so a request sent twice makes one thread.
    creating: tokio::sync::Mutex<()>,
    /// Held while a thread closes with those under it (`closing.rs`).
    closing: tokio::sync::Mutex<()>,
    /// The client that said last which agents wait for threads (`waits.rs`); held while
    /// that is noted in the threads.
    waits_of: tokio::sync::Mutex<u64>,
    /// Held while a folder is looked up and added, so clients adding it at once get one project.
    adding: Mutex<()>,
    opts: CoreOptions,
}

pub type CoreResult<T> = std::result::Result<T, ErrorBody>;

/// The files beside the configuration that keep what new threads start with.
const DEFAULT_MODEL_FILE: &str = "default-model.json";
const DEFAULT_PERMISSION_MODE_FILE: &str = "default-permission-mode.json";

/// What `file` keeps for new threads, if anything was kept.
fn kept_default<T: serde::de::DeserializeOwned>(opts: &CoreOptions, file: &str) -> Option<T> {
    let bytes = std::fs::read(opts.config_file.as_ref()?.with_file_name(file)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keep `value` for new threads in `file`, when the host has a configuration to keep it by.
fn keep_default<T: serde::Serialize>(opts: &CoreOptions, file: &str, value: &T) -> CoreResult<()> {
    let Some(config) = &opts.config_file else {
        return Ok(());
    };
    code_code_storage::save_json(&config.with_file_name(file), value).map_err(internal)
}

/// The extension a stored file keeps: its own, if it is a plain one.
fn file_extension(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 12 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or_else(|| "bin".to_owned(), str::to_ascii_lowercase)
}

/// What a message's attachments become for the agent: its text, with the
/// paths of the files that aren't pictures after it, and the pictures.
pub(crate) fn agent_input(
    mut text: String,
    attachments: Vec<loft_protocol::AttachmentRef>,
) -> (String, Vec<loft_harness::ImageInput>) {
    let (images, files): (Vec<_>, Vec<_>) = attachments.into_iter().partition(|a| a.is_image());
    if !files.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str("Attached files (read them from these paths):");
        for f in &files {
            text.push_str(&format!("\n- {}: {}", f.name, f.path));
        }
    }
    let images = images
        .into_iter()
        .map(|a| loft_harness::ImageInput {
            path: a.path.into(),
            mime: a.mime,
        })
        .collect();
    (text, images)
}

pub(crate) fn internal(e: impl std::fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, e.to_string())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Core {
    pub fn new(store: Store, harnesses: Vec<Arc<dyn Harness>>, opts: CoreOptions) -> Arc<Self> {
        let (bus, _) = broadcast::channel(4096);
        Arc::new(Self {
            store: Mutex::new(store),
            bus,
            harnesses: harnesses.into_iter().map(|h| (h.id().0, h)).collect(),
            threads: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            config: std::sync::RwLock::new(opts.config.clone()),
            env: std::sync::RwLock::new(opts.env.clone()),
            harness_status_cache: Mutex::new(HashMap::new()),
            models: Mutex::new(HashMap::new()),
            models_listed: Mutex::new(Default::default()),
            commands: Mutex::new(HashMap::new()),
            plan_limits: Mutex::new(HashMap::new()),
            file_index: Mutex::new(HashMap::new()),
            file_walk: tokio::sync::Mutex::new(()),
            pending_setup: Mutex::new(HashMap::new()),
            setup_approved: Mutex::new(HashMap::new()),
            default_model: Mutex::new(kept_default(&opts, DEFAULT_MODEL_FILE)),
            default_permission_mode: Mutex::new(kept_default(&opts, DEFAULT_PERMISSION_MODE_FILE)),
            pending_notes: Mutex::new(HashMap::new()),
            limit_resumes: Mutex::new(HashMap::new()),
            limit_wake: Arc::new(tokio::sync::Notify::new()),
            // From the clock, so ids from before a restart aren't given again.
            queued_ids: std::sync::atomic::AtomicU64::new(now_ms().max(0) as u64),
            creating: tokio::sync::Mutex::new(()),
            closing: tokio::sync::Mutex::new(()),
            waits_of: tokio::sync::Mutex::new(0),
            adding: Mutex::new(()),
            opts,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BusMsg> {
        self.bus.subscribe()
    }

    /// Append events, update projections and broadcast — atomically ordered.
    pub(crate) fn commit(&self, events: Vec<Event>) -> CoreResult<Vec<EventEnvelope>> {
        if events.is_empty() {
            return Ok(vec![]);
        }
        let mut store = lock(&self.store);
        let envs = store.commit(events).map_err(internal)?;
        for env in &envs {
            let _ = self.bus.send(BusMsg::Event(Arc::new(env.clone())));
        }
        Ok(envs)
    }

    pub(crate) fn publish_delta(&self, delta: Delta) {
        let _ = self.bus.send(BusMsg::Delta(delta));
    }

    pub(crate) fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> CoreResult<T> {
        f(&mut lock(&self.store)).map_err(internal)
    }

    pub(crate) fn live(&self) -> MutexGuard<'_, HashMap<ItemId, Item>> {
        lock(&self.live)
    }

    pub(crate) fn take_pending_setup(&self, thread: &ThreadId) -> Option<String> {
        lock(&self.pending_setup).remove(thread)
    }

    fn setup_approvals_file(&self) -> Option<PathBuf> {
        let home = self.opts().config_file.as_ref()?.parent()?;
        Some(home.join("setup-approved.json"))
    }

    /// Whether the user allowed exactly `cmd` as `project`'s worktree setup.
    pub(crate) fn setup_approved(&self, project: &ProjectId, cmd: &str) -> bool {
        let mut approved = lock(&self.setup_approved);
        if approved.is_empty()
            && let Some(file) = self.setup_approvals_file()
            && let Ok(text) = std::fs::read_to_string(file)
            && let Ok(saved) = serde_json::from_str::<HashMap<String, String>>(&text)
        {
            *approved = saved;
        }
        approved.get(project.as_str()).is_some_and(|c| c == cmd)
    }

    /// Remember that the user allowed `cmd` as `project`'s setup (until the
    /// project's config names another command).
    pub(crate) fn approve_setup(&self, project: &ProjectId, cmd: &str) {
        let mut approved = lock(&self.setup_approved);
        approved.insert(project.as_str().to_owned(), cmd.to_owned());
        if let Some(file) = self.setup_approvals_file()
            && let Err(err) = code_code_storage::save_json(&file, &*approved)
        {
            tracing::warn!(%err, "couldn't save the setup command's approval");
        }
    }

    pub(crate) fn take_pending_note(&self, thread: &ThreadId) -> Option<(String, String)> {
        lock(&self.pending_notes).remove(thread)
    }

    pub fn config(&self) -> loft_config::Config {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Hand the thread `thread_id` the message `text` with `attachments`, which its client
    /// named `id`, as the command `make` makes of it.
    async fn hand_message(
        self: &Arc<Self>,
        thread_id: ThreadId,
        text: String,
        attachments: Vec<loft_protocol::Attachment>,
        id: Option<loft_protocol::MessageId>,
        make: impl FnOnce(Written, thread::Reply) -> ThreadCmd,
    ) -> CoreResult<Response> {
        if text.trim().is_empty() && attachments.is_empty() {
            return Err(ErrorBody::new(ErrorCode::BadRequest, "empty message"));
        }
        let _ = self.env_async().await;
        let attachments = self.store_attachments(&thread_id, attachments).await?;
        let message = Written::now(text, attachments, id);
        self.thread_call(&thread_id, |reply| make(message, reply)).await
    }

    /// Validate and store uploaded images and files; the agent gets paths.
    async fn store_attachments(
        &self,
        thread_id: &ThreadId,
        attachments: Vec<loft_protocol::Attachment>,
    ) -> CoreResult<Vec<loft_protocol::AttachmentRef>> {
        const MAX_COUNT: usize = 10;
        const MAX_BYTES: usize = 20 * 1024 * 1024;
        if attachments.len() > MAX_COUNT {
            return Err(ErrorBody::new(
                ErrorCode::BadRequest,
                format!("at most {MAX_COUNT} attachments per message"),
            ));
        }
        let dir = self.opts.attachments_dir.join(thread_id.as_str());
        let mut stored = Vec::new();
        for mut a in attachments {
            if let Some(raw_path) = a.path {
                let path = PathBuf::from(&raw_path);
                if !path.is_absolute() {
                    return Err(ErrorBody::new(
                        ErrorCode::BadRequest,
                        format!("`{}` must be an absolute path", a.name),
                    ));
                }
                let check_path = path.clone();
                let is_file = tokio::task::spawn_blocking(move || {
                    std::fs::metadata(&check_path).map(|m| m.is_file())
                })
                .await
                .map_err(internal)?
                .unwrap_or(false);
                if !is_file {
                    return Err(ErrorBody::new(
                        ErrorCode::BadRequest,
                        format!("`{}` could not be read", a.name),
                    ));
                }
                // Path-referenced attachments always go to the agent as file
                // paths, never inline image blocks.
                if a.mime.starts_with("image/") || a.mime.is_empty() {
                    a.mime = "application/octet-stream".into();
                }
                stored.push(loft_protocol::AttachmentRef {
                    name: a.name,
                    mime: a.mime,
                    path: raw_path,
                });
                continue;
            }
            let ext = match a.mime.as_str() {
                "image/png" => "png".to_owned(),
                "image/jpeg" => "jpg".to_owned(),
                "image/gif" => "gif".to_owned(),
                "image/webp" => "webp".to_owned(),
                // Any other file keeps its own extension (so the agent's
                // tools know what it is); a picture of a type agents don't
                // take is a file too.
                mime => {
                    if mime.starts_with("image/") || mime.is_empty() {
                        a.mime = "application/octet-stream".into();
                    }
                    file_extension(&a.name)
                }
            };
            if a.data.0.len() > MAX_BYTES {
                return Err(ErrorBody::new(
                    ErrorCode::BadRequest,
                    format!("`{}` is larger than 20 MB", a.name),
                ));
            }
            let path = dir.join(format!("{}.{ext}", uuid::Uuid::now_v7()));
            let (d, p, bytes) = (dir.clone(), path.clone(), a.data.0);
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(&d)?;
                std::fs::write(&p, bytes)
            })
            .await
            .map_err(internal)?
            .map_err(internal)?;
            stored.push(loft_protocol::AttachmentRef {
                name: a.name,
                mime: a.mime,
                path: path.to_string_lossy().into_owned(),
            });
        }
        Ok(stored)
    }

    /// Models a live session reported (ACP agents list theirs at start).
    /// A session's list has no effort levels (ACP reports them only for
    /// the current model): those `list_models` found are kept.
    pub(crate) fn set_models(
        &self,
        harness: &HarnessId,
        mut models: Vec<loft_protocol::ModelInfo>,
    ) {
        let mut all = lock(&self.models);
        if let Some(known) = all.get(harness.as_str()) {
            for m in models.iter_mut().filter(|m| m.efforts.is_empty()) {
                if let Some(k) = known.iter().find(|k| k.id == m.id) {
                    m.efforts = k.efforts.clone();
                    m.default_effort = m.default_effort.take().or(k.default_effort.clone());
                }
            }
        }
        all.insert(harness.as_str().to_owned(), models);
    }

    /// Slash commands a live session reported for `(harness, cwd)`.
    pub(crate) fn set_commands(
        &self,
        harness: &HarnessId,
        cwd: &str,
        commands: Vec<loft_protocol::SlashCommandInfo>,
    ) {
        if !commands.is_empty() {
            lock(&self.commands).insert(
                (harness.as_str().to_owned(), cwd.to_owned()),
                (std::time::Instant::now(), commands),
            );
        }
    }

    /// Every file under `dir` (gitignore-aware, ≤100k), cached for 15 s so
    /// typing `@…` doesn't rewalk the tree on each keystroke.
    async fn file_index(&self, dir: PathBuf) -> CoreResult<Arc<Vec<String>>> {
        const FRESH: Duration = Duration::from_secs(15);
        let cached = |dir: &PathBuf| {
            lock(&self.file_index)
                .get(dir)
                .filter(|(at, _)| at.elapsed() < FRESH)
                .map(|(_, files)| files.clone())
        };
        if let Some(files) = cached(&dir) {
            return Ok(files);
        }
        let _walking = self.file_walk.lock().await;
        // Whoever held the lock may have walked this very directory.
        if let Some(files) = cached(&dir) {
            return Ok(files);
        }
        let d = dir.clone();
        let files = Arc::new(
            tokio::task::spawn_blocking(move || workbench::walk_files(&d))
                .await
                .map_err(internal)?,
        );
        let mut index = lock(&self.file_index);
        // Lists nobody will be given again (every worktree is a directory of
        // its own, and a list can be 100k paths) are let go.
        index.retain(|_, (at, _)| at.elapsed() < FRESH);
        index.insert(dir, (std::time::Instant::now(), files.clone()));
        Ok(files)
    }

    /// What was asked in a turn, to ask it again: its messages (the prompt
    /// and any sent into it while it ran) and the images still on disk.
    fn turn_prompt(
        &self,
        thread_id: &ThreadId,
        turn_id: &loft_protocol::TurnId,
    ) -> CoreResult<(String, Vec<loft_protocol::AttachmentRef>)> {
        let items = self.with_store(|s| s.items(thread_id))?;
        let mut texts = Vec::new();
        let mut images = Vec::new();
        for item in items {
            if item.turn_id.as_ref() != Some(turn_id) || item.parent_id.is_some() {
                continue;
            }
            if let loft_protocol::ItemBody::UserMessage { text, attachments, .. } = item.body {
                if !text.trim().is_empty() {
                    texts.push(text);
                }
                images.extend(
                    attachments
                        .into_iter()
                        .filter(|a| std::path::Path::new(&a.path).is_file()),
                );
            }
        }
        if texts.is_empty() && images.is_empty() {
            return Err(ErrorBody::new(
                ErrorCode::NotFound,
                "that turn has no message to send again",
            ));
        }
        Ok((texts.join("\n\n"), images))
    }

    /// The harness's CLI: the configured path, or its name on the login
    /// shell's PATH. `Err` names the binary that wasn't found.
    fn harness_bin(&self, harness: &HarnessId) -> Result<PathBuf, String> {
        let cfg = self.config();
        let custom_cmd = cfg
            .harness
            .acp
            .iter()
            .find(|a| a.id == harness.as_str())
            .map(|a| a.command.clone())
            .filter(|c| !c.trim().is_empty());
        let bin = match custom_cmd.as_deref() {
            Some(cmd) => cmd,
            None => match harness.as_str() {
                HarnessId::ANTIGRAVITY => "agy",
                HarnessId::KIRO => "kiro-cli",
                other => other,
            },
        };
        let env = self.env();
        let hcfg = harness_config(&cfg, harness);
        let path = if hcfg.path != "auto" {
            let candidate = PathBuf::from(&hcfg.path);
            if candidate.exists() {
                Some(candidate)
            } else {
                loft_config::which(
                    &hcfg.path,
                    env.get("PATH").map(String::as_str).unwrap_or(""),
                )
            }
        } else {
            loft_config::which(bin, env.get("PATH").map(String::as_str).unwrap_or(""))
        };
        path.ok_or_else(|| bin.to_owned())
    }

    async fn list_models(&self, harness: &HarnessId, refresh: bool) -> CoreResult<Response> {
        let cached = lock(&self.models).get(harness.as_str()).cloned();
        if !refresh
            && let Some(models) = &cached
            && lock(&self.models_listed).contains(harness.as_str())
        {
            return Ok(Response::Models {
                models: models.clone(),
            });
        }
        let h = self.harness(harness).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::BadRequest,
                format!("unknown harness `{harness}`"),
            )
        })?;
        let base_env = self.env_async().await;
        let hcfg = harness_config(&self.config(), harness);
        let binary = (hcfg.path != "auto").then(|| PathBuf::from(&hcfg.path));
        let env = agent_env(&base_env, &hcfg);
        let models = match tokio::task::spawn_blocking(move || h.list_models(&env, binary))
            .await
            .map_err(internal)?
        {
            Ok(models) => models,
            // What a session reported is better than nothing when loading
            // passively; an explicit refresh surfaces the error.
            Err(_) if !refresh && cached.is_some() => {
                return Ok(Response::Models {
                    models: cached.unwrap_or_default(),
                });
            }
            Err(e) => return Err(ErrorBody::new(ErrorCode::Harness, format!("{e:#}"))),
        };
        // An empty answer isn't kept: ACP agents report theirs once a
        // session starts.
        if models.is_empty() {
            return Ok(Response::Models {
                models: cached.unwrap_or_default(),
            });
        }
        lock(&self.models).insert(harness.as_str().to_owned(), models.clone());
        lock(&self.models_listed).insert(harness.as_str().to_owned());
        Ok(Response::Models { models })
    }

    /// The commands `harness` offers in `cwd` (asked without a session;
    /// kept for a few minutes, as skills can change on disk).
    async fn list_commands(&self, harness: &HarnessId, cwd: String) -> CoreResult<Response> {
        const FRESH_FOR: std::time::Duration = std::time::Duration::from_secs(5 * 60);
        let key = (harness.as_str().to_owned(), cwd.clone());
        if let Some((at, commands)) = lock(&self.commands).get(&key)
            && at.elapsed() < FRESH_FOR
        {
            return Ok(Response::Commands {
                commands: commands.clone(),
            });
        }
        let h = self.harness(harness).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::BadRequest,
                format!("unknown harness `{harness}`"),
            )
        })?;
        let base_env = self.env_async().await;
        let hcfg = harness_config(&self.config(), harness);
        let binary = (hcfg.path != "auto").then(|| PathBuf::from(&hcfg.path));
        let env = agent_env(&base_env, &hcfg);
        let commands = tokio::task::spawn_blocking(move || h.list_commands(&env, binary, &cwd))
            .await
            .map_err(internal)?
            .map_err(|e| ErrorBody::new(ErrorCode::Harness, format!("{e:#}")))?;
        if !commands.is_empty() {
            lock(&self.commands).insert(key, (std::time::Instant::now(), commands.clone()));
        }
        Ok(Response::Commands { commands })
    }

    /// The limits of the account's plan with `harness`, asked without a session and kept
    /// for a minute unless `refresh`. Null for an agent that doesn't report any.
    async fn plan_limits(&self, harness: &HarnessId, refresh: bool) -> CoreResult<Response> {
        const FRESH_FOR: Duration = Duration::from_secs(60);
        if !refresh
            && let Some((at, limits)) = lock(&self.plan_limits).get(harness.as_str())
            && at.elapsed() < FRESH_FOR
        {
            return Ok(Response::AgentInfo { info: limits.clone().unwrap_or_default() });
        }
        let h = self
            .harness(harness)
            .ok_or_else(|| ErrorBody::new(ErrorCode::BadRequest, format!("unknown harness `{harness}`")))?;
        let base_env = self.env_async().await;
        let hcfg = harness_config(&self.config(), harness);
        let binary = (hcfg.path != "auto").then(|| PathBuf::from(&hcfg.path));
        let env = agent_env(&base_env, &hcfg);
        let limits = tokio::task::spawn_blocking(move || h.plan_limits(&env, binary))
            .await
            .map_err(internal)?
            .map_err(|e| ErrorBody::new(ErrorCode::Harness, format!("{e:#}")))?;
        lock(&self.plan_limits).insert(harness.as_str().to_owned(), (std::time::Instant::now(), limits.clone()));
        Ok(Response::AgentInfo { info: limits.unwrap_or_default() })
    }

    /// Use an early reset of the plan's limits with `harness`, which are asked for again after.
    async fn reset_limits(&self, harness: &HarnessId, credit: Option<String>, key: String) -> CoreResult<Response> {
        let Some(reset) = self.opts().limit_resets.get(harness).copied() else {
            return Err(ErrorBody::new(ErrorCode::Unsupported, "this agent has no early resets"));
        };
        let base_env = self.env_async().await;
        let hcfg = harness_config(&self.config(), harness);
        let binary = (hcfg.path != "auto").then(|| PathBuf::from(&hcfg.path));
        let env = agent_env(&base_env, &hcfg);
        let outcome = tokio::task::spawn_blocking(move || reset(&env, binary, credit.as_deref(), &key))
            .await
            .map_err(internal)?
            .map_err(|e| ErrorBody::new(ErrorCode::Harness, format!("{e:#}")))?;
        lock(&self.plan_limits).remove(harness.as_str());
        Ok(Response::LimitReset { outcome })
    }

    /// Resolve the harness's CLI (config path or login PATH) and ask its
    /// version. (Agentloft also looks for a newer release; the chat doesn't.)
    async fn probe_harness(&self, harness: &HarnessId) -> CoreResult<Response> {
        let base_env = self.env_async().await;
        const PROBE_TTL: Duration = Duration::from_secs(60);
        if let Some((at, status)) = lock(&self.harness_status_cache).get(harness.as_str())
            && at.elapsed() < PROBE_TTL
        {
            return Ok(Response::HarnessStatus {
                status: status.clone(),
            });
        }
        let path = self.harness_bin(harness);
        let hcfg = harness_config(&self.config(), harness);
        let env = agent_env(&base_env, &hcfg);
        let id = harness.as_str().to_owned();
        let status = tokio::task::spawn_blocking(move || {
            let path = match path {
                Ok(path) => path,
                Err(bin) => {
                    return loft_protocol::HarnessStatus {
                        installed: false,
                        path: None,
                        version: None,
                        error: Some(format!("`{bin}` was not found on your login shell's PATH")),
                        update: None,
                        auth: None,
                    };
                }
            };
            let out = std::process::Command::new(&path)
                .arg("--version")
                .env_clear()
                .envs(env.iter())
                .stdin(std::process::Stdio::null())
                .output();
            let (version, error) = match out {
                Ok(o) if o.status.success() => (
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .next()
                        .map(|l| l.trim().to_owned()),
                    None,
                ),
                Ok(o) => (
                    None,
                    Some(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
                ),
                Err(e) => (None, Some(e.to_string())),
            };
            let auth = probe_harness_auth(&id, &path, &env);
            loft_protocol::HarnessStatus {
                installed: true,
                path: Some(path.to_string_lossy().into_owned()),
                version,
                error,
                update: None,
                auth,
            }
        })
        .await
        .map_err(internal)?;
        lock(&self.harness_status_cache).insert(
            harness.as_str().to_owned(),
            (std::time::Instant::now(), status.clone()),
        );
        Ok(Response::HarnessStatus { status })
    }

    /// An agent wrote a view (ADR-0018). Agentloft runs it in its own
    /// browser; the chat has none, so the view is only its tool call.
    pub(crate) fn view_written(
        self: &Arc<Self>,
        _thread: &ThreadId,
        _item: &ItemId,
        _html: String,
        _done: bool,
    ) {
    }

    /// The mode a thread's agent runs with: its own, else the harness's default.
    pub(crate) fn mode_or_default(
        &self,
        harness: &HarnessId,
        mode: Option<PermissionMode>,
    ) -> PermissionMode {
        mode.or_else(|| crate::thread_defaults(&self.config(), harness).1)
            .unwrap_or(PermissionMode::AskAll)
    }

    /// The environment agents and tools run with (the login shell's).
    pub fn env(&self) -> Arc<HashMap<String, String>> {
        self.env.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Like [`Core::env`], waiting for first-run background login-shell capture
    /// if no cached login env was available at daemon boot.
    pub(crate) async fn env_async(&self) -> Arc<HashMap<String, String>> {
        if let Some(mut rx) = self.opts.env_ready.clone()
            && !*rx.borrow()
        {
            let _ = rx.wait_for(|ready| *ready).await;
        }
        self.env()
    }

    /// Atomically replace the live login environment (called when background
    /// login-shell capture finishes after instant host boot).
    pub fn update_env(&self, new_env: Arc<HashMap<String, String>>) {
        let path_changed = {
            let mut guard = self.env.write().unwrap_or_else(|e| e.into_inner());
            let changed = guard.get("PATH") != new_env.get("PATH");
            *guard = new_env;
            changed
        };
        if path_changed {
            lock(&self.harness_status_cache).clear();
            lock(&self.models).clear();
            lock(&self.models_listed).clear();
        }
    }

    pub(crate) fn opts(&self) -> &CoreOptions {
        &self.opts
    }

    /// An id for a message joining a thread's queue.
    pub(crate) fn next_queued_id(&self) -> u64 {
        self.queued_ids
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn harness(&self, id: &HarnessId) -> Option<Arc<dyn Harness>> {
        self.harnesses.get(id.as_str()).cloned()
    }

    // -- startup ------------------------------------------------------------

    /// Crash recovery (PLAN §5.6): turns left running become interrupted,
    /// open approvals expire, streaming items are closed, threads go idle.
    pub fn recover(&self) -> CoreResult<usize> {
        let (turns, requests, items, threads) = self.with_store(|s| {
            Ok((
                s.running_turns()?,
                s.open_requests()?,
                s.in_progress_items()?,
                s.threads()?,
            ))
        })?;
        let now = now_ms();
        let mut events = Vec::new();
        for mut item in items {
            item.status = match item.body {
                loft_protocol::ItemBody::UserMessage { .. } => ItemStatus::Failed,
                _ => ItemStatus::Completed,
            };
            item.updated_at_ms = now;
            events.push(Event::ItemUpserted { item });
        }
        // A question its agent didn't stop for waits on, when its turn had ended.
        let (questions, requests): (Vec<_>, Vec<_>) = requests.into_iter().partition(|r| {
            r.is_async_question() && !turns.iter().any(|t| r.turn_id.as_ref() == Some(&t.id))
        });
        for mut request in requests {
            request.status = RequestStatus::Expired;
            events.push(Event::RequestUpdated { request });
        }
        let recovered_turns = turns.len();
        for mut turn in turns {
            turn.status = TurnStatus::Interrupted;
            turn.ended_at_ms = Some(now);
            turn.error = Some("Agentloft daemon restarted during this turn".into());
            events.push(Event::TurnUpdated { turn });
        }
        for mut thread in threads {
            // Restore the scheduler from the same scan of saved threads.
            if thread.status != ThreadStatus::Archived && thread.limit.is_some() {
                self.limit_changed(&thread.id, thread.limit);
            }
            let asks = questions.iter().any(|q| q.thread_id == thread.id);
            let busy = match thread.status {
                ThreadStatus::Running => true,
                ThreadStatus::WaitingApproval => !asks,
                _ => false,
            };
            // Background work died with the agent's process.
            let waiting = !thread.in_background().is_empty();
            // Whoever wakes agents says again which of them wait.
            let waits = !std::mem::take(&mut thread.waits_for_threads).is_empty();
            // A tab handed to a person closed with the browser.
            let handed = thread.handover.is_some();
            if busy {
                thread.status = ThreadStatus::Idle;
                thread.updated_at_ms = now;
            }
            if busy || waiting || waits || handed {
                thread.clear_background();
                thread.handover = None;
                events.push(Event::ThreadUpdated { thread });
            }
        }
        self.commit(events)?;
        Ok(recovered_turns)
    }

    // -- queries ------------------------------------------------------------

    /// More of a thread than its snapshot carried, as live as the snapshot.
    fn thread_items(
        &self,
        thread_id: &ThreadId,
        page: loft_protocol::ItemsPage,
    ) -> CoreResult<Response> {
        let (mut items, older) = match page {
            loft_protocol::ItemsPage::Steps { of } => {
                let steps = self.with_store(|s| {
                    s.thread(thread_id)?
                        .ok_or_else(|| anyhow::anyhow!("thread not found"))?;
                    s.subagent_items(thread_id, &of)
                })?;
                (steps, false)
            }
            loft_protocol::ItemsPage::Before { ordinal } => {
                let page = self.with_store(|s| {
                    s.thread(thread_id)?
                        .ok_or_else(|| anyhow::anyhow!("thread not found"))?;
                    load_item_page(s, thread_id, Some(ordinal))
                })?;
                (page.items, page.older)
            }
        };
        let live = self.live();
        for item in items.iter_mut() {
            if let Some(l) = live.get(&item.id) {
                *item = l.clone();
            }
            item.body.clip_output();
        }
        Ok(Response::Items { items, older })
    }

    /// A subscription's first message, for [`Topic::Workspace`] or
    /// [`Topic::Thread`]; the chat has no other topics.
    pub fn snapshot(&self, topic: &Topic) -> CoreResult<Snapshot> {
        // Read under the store lock so `seq` is consistent with the data.
        let snap = self.with_store(|s| {
            let seq = s.max_seq()?;
            Ok(match topic {
                Topic::Workspace => {
                    // Most threads carry identical ~20 KB slash command lists
                    // (often >95% of the workspace payload). Keep commands only
                    // on the newest thread per harness (fallback for new threads);
                    // subscribed threads receive their full list in `Topic::Thread`.
                    let mut seen_cmds = std::collections::HashSet::new();
                    let threads = s
                        .threads()?
                        .into_iter()
                        .map(|t| {
                            let has_cmds =
                                !t.slash_commands.is_empty() || !t.command_info.is_empty();
                            if has_cmds && seen_cmds.insert(t.harness.as_str().to_owned()) {
                                t
                            } else if has_cmds {
                                t.without_commands()
                            } else {
                                t
                            }
                        })
                        .collect();
                    Some(Snapshot::Workspace {
                        seq,
                        projects: s.projects()?,
                        threads,
                        automations: s.automations()?,
                    })
                }
                Topic::Thread(id) => match s.thread(id)? {
                    None => None,
                    Some(thread) => {
                        let page = load_item_page(s, id, None)?;
                        Some(Snapshot::Thread {
                            seq,
                            queue: s.queue(id)?,
                            turns: s.turns(id)?,
                            items: page.items,
                            requests: s.requests(id)?,
                            thread,
                            older: page.older,
                            outline: page.outline,
                        })
                    }
                },
                Topic::Terminal(_) | Topic::Page(_) | Topic::Devices | Topic::Device(_) => {
                    return Err(anyhow::anyhow!("the chat has no such topic"));
                }
            })
        })?;
        let mut snap =
            snap.ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        if let Snapshot::Thread { items, outline, .. } = &mut snap {
            let live = self.live();
            let work = outline.iter_mut().flat_map(|turn| turn.work.iter_mut());
            for item in items.iter_mut().chain(work) {
                if let Some(l) = live.get(&item.id) {
                    *item = l.clone();
                }
                item.body.clip_output();
            }
        }
        Ok(snap)
    }

    // -- requests -----------------------------------------------------------

    // -- requests -----------------------------------------------------------

    /// A client's request. Only those about projects and threads are
    /// served; the rest of Agentloft's protocol is answered `Unsupported`.
    pub async fn handle(self: &Arc<Self>, req: Request) -> CoreResult<Response> {
        match req {
            Request::Ping => Ok(Response::Pong),
            Request::GetSettings => {
                let saved = lock(&self.default_model);
                let choice = saved.as_ref().filter(|choice| self.harness(&choice.agent).is_some());
                let mut value = serde_json::json!({ (loft_protocol::DEFAULT_MODEL_SETTING): choice });
                if let Some(mode) = *lock(&self.default_permission_mode) {
                    value[loft_protocol::DEFAULT_PERMISSION_MODE_SETTING] = serde_json::json!(mode);
                }
                Ok(Response::Json { value })
            }
            Request::ChangeSetting { key, value, from: None } if key == loft_protocol::DEFAULT_MODEL_SETTING => {
                let choice: loft_protocol::DefaultModel = serde_json::from_value(value)
                    .map_err(|err| ErrorBody::new(ErrorCode::BadRequest, err.to_string()))?;
                if self.harness(&choice.agent).is_none() || choice.model.trim().is_empty() {
                    return Err(ErrorBody::new(ErrorCode::BadRequest, "unknown agent or empty model"));
                }
                let mut saved = lock(&self.default_model);
                keep_default(self.opts(), DEFAULT_MODEL_FILE, &choice)?;
                *saved = Some(choice);
                Ok(Response::Text { text: key })
            }
            Request::ChangeSetting { key, value, from: None } if key == loft_protocol::DEFAULT_PERMISSION_MODE_SETTING => {
                let mode: Option<loft_protocol::PermissionMode> = serde_json::from_value(value)
                    .map_err(|err| ErrorBody::new(ErrorCode::BadRequest, err.to_string()))?;
                let mut saved = lock(&self.default_permission_mode);
                keep_default(self.opts(), DEFAULT_PERMISSION_MODE_FILE, &mode)?;
                *saved = Some(mode);
                Ok(Response::Text { text: key })
            }
            Request::AddProject { path, name } => self.add_project(path, name),
            Request::CreateChat { harness } => self.create_chat(harness),
            Request::CreateThread {
                project_id,
                harness,
                title,
            } => self.create_thread(project_id, harness, title),
            Request::CreateLeadThread {
                project_id,
                harness,
            } => self.create_lead_thread(project_id, harness),
            Request::CreateProjectThread {
                project_id,
                harness,
                ide_binding,
            } => {
                self.create_project_thread(project_id, harness, ide_binding)
                    .await
            }
            Request::CreateWorktreeThread {
                project_id,
                harness,
                ide_binding,
            } => {
                self.create_worktree_thread(project_id, harness, ide_binding)
                    .await
            }
            Request::PrepareThreadWorkspace { thread_id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::PrepareWorkspace { reply })
                    .await
            }
            Request::GetThreadWorkspace { thread_id } => self.get_thread_workspace(&thread_id),
            Request::ListThreadWorktrees { thread_id } => {
                self.list_thread_worktrees(&thread_id).await
            }
            Request::ListThreadBranches { thread_id } => {
                self.list_thread_branches(&thread_id).await
            }
            Request::CountThreadChanges { thread_ids } => {
                self.count_thread_changes(thread_ids).await
            }
            Request::SetThreadBranch { thread_id, branch } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetBranch { branch, expected: 0, reply })
                    .await
            }
            Request::SetThreadBranchAt { thread_id, branch, expected_revision } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetBranch {
                    branch,
                    expected: expected_revision,
                    reply,
                }).await
            }
            Request::SwitchBranchInTurn { thread_id, branch } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SwitchBranchInTurn { branch, reply })
                    .await
            }
            Request::SetThreadWorkspace {
                thread_id,
                worktree,
                base,
                path,
            } => {
                if base.is_some() {
                    return Err(ErrorBody::new(
                        ErrorCode::BadRequest,
                        "a thread's worktree starts where it was pinned when the thread was made",
                    ));
                }
                if path.is_some() && !worktree {
                    return Err(ErrorBody::new(
                        ErrorCode::BadRequest,
                        "a worktree's path is given only to work in a worktree",
                    ));
                }
                let work_in = match (worktree, path) {
                    (false, _) => WorkIn::Local,
                    (true, None) => WorkIn::NewWorktree { branch: None },
                    (true, Some(path)) => WorkIn::Existing { path },
                };
                self.thread_call(&thread_id, |reply| ThreadCmd::ChooseWorkspace {
                    expected_revision: None,
                    work_in,
                    reply,
                })
                .await
            }
            Request::ChooseThreadWorkspace {
                thread_id,
                expected_revision,
                work_in,
            } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::ChooseWorkspace {
                    expected_revision: Some(expected_revision),
                    work_in,
                    reply,
                })
                .await
            }
            Request::DeliverMessage {
                thread_id,
                message_id,
                delivery,
                workspace_revision,
                text,
                attachments,
            } => {
                self.hand_message(thread_id, text, attachments, Some(message_id), |message, reply| ThreadCmd::Deliver {
                    message,
                    delivery,
                    revision: workspace_revision,
                    reply,
                })
                .await
            }
            Request::SendMessage {
                thread_id,
                text,
                attachments,
            } => {
                self.hand_message(thread_id, text, attachments, None, |message, reply| ThreadCmd::SendMessage {
                    message,
                    revision: None,
                    reply,
                })
                .await
            }
            Request::SendMessageAt {
                thread_id,
                text,
                attachments,
                workspace_revision,
            } => {
                self.hand_message(thread_id, text, attachments, None, |message, reply| ThreadCmd::SendMessage {
                    message,
                    revision: Some(workspace_revision),
                    reply,
                })
                .await
            }
            Request::Steer {
                thread_id,
                text,
                attachments,
            } => {
                self.hand_message(thread_id, text, attachments, None, |message, reply| ThreadCmd::Steer { message, reply })
                    .await
            }
            Request::Enqueue {
                thread_id,
                text,
                attachments,
            } => {
                self.hand_message(thread_id, text, attachments, None, |message, reply| ThreadCmd::Enqueue { message, reply })
                    .await
            }
            Request::Dequeue { thread_id, id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::Dequeue { id, reply })
                    .await
            }
            Request::MoveQueued { thread_id, id, to } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::MoveQueued { id, to, reply })
                    .await
            }
            Request::SendQueued { thread_id, id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SendQueued { id, reply })
                    .await
            }
            Request::ResumeAtReset { thread_id, on } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::ResumeAtReset { on, reply })
                    .await
            }
            Request::Interrupt { thread_id, send_held } => self.interrupt(&thread_id, send_held).await,
            Request::ReconnectAgent { thread_id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::ReconnectAgent { reply }).await
            }
            Request::AgentInfo { thread_id, kind } => {
                let _ = self.env_async().await;
                self.thread_call(&thread_id, |reply| ThreadCmd::AgentInfo { kind, reply })
                    .await
            }
            Request::StopSubagent { thread_id, item_id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::StopSubagent {
                    item_id,
                    reply,
                })
                .await
            }
            Request::StopBackgroundTask { thread_id, task_id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::StopBackgroundTask { task_id, reply }).await
            }
            Request::RespondRequest {
                thread_id,
                request_id,
                decision,
                reply: answer,
            } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::Respond {
                    request_id,
                    decision,
                    answer,
                    reply,
                })
                .await
            }
            Request::SetPermissionMode { thread_id, mode } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetPermissionMode {
                    mode,
                    reply,
                })
                .await
            }
            Request::ThreadItems { thread_id, page } => self.thread_items(&thread_id, page),
            Request::ListModels { harness, refresh } => self.list_models(&harness, refresh).await,
            Request::ListCommands { harness, cwd } => self.list_commands(&harness, cwd).await,
            Request::PlanLimits { harness, refresh } => self.plan_limits(&harness, refresh).await,
            Request::ResetLimits { harness, credit, key } => self.reset_limits(&harness, credit, key).await,
            Request::ProbeHarness { harness } => self.probe_harness(&harness).await,
            Request::ReadPath {
                path,
                thread_id,
                offset,
            } => {
                let core = self.clone();
                let file = tokio::task::spawn_blocking(move || {
                    core.read_path(&path, thread_id.as_ref(), offset)
                })
                .await
                .map_err(internal)??;
                Ok(Response::File { file })
            }
            Request::FilesExist { paths, thread_id } => {
                let core = self.clone();
                let files = tokio::task::spawn_blocking(move || {
                    core.files_exist(&paths, thread_id.as_ref())
                })
                .await
                .map_err(internal)?;
                Ok(Response::FilesExist { files })
            }
            Request::RetryTurn { thread_id, turn_id } => {
                let _ = self.env_async().await;
                let (text, attachments) = self.turn_prompt(&thread_id, &turn_id)?;
                self.thread_call(&thread_id, |reply| ThreadCmd::SendMessage {
                    message: Written::now(text, attachments, None),
                    revision: None,
                    reply,
                })
                .await
            }
            Request::FindFiles { root, query, limit } => {
                let dir = self.root_dir(&root)?;
                let files = self.file_index(dir).await?;
                Ok(Response::Paths {
                    paths: workbench::fuzzy_find(&files, &query, limit.min(100) as usize),
                })
            }
            Request::SetModel { thread_id, model } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetModel { model, reply })
                    .await
            }
            Request::SetEffort { thread_id, effort } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetEffort { effort, reply })
                    .await
            }
            Request::SetThreadHarness {
                thread_id,
                harness,
                model,
                effort,
            } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::SetHarness {
                    harness,
                    model,
                    effort,
                    reply,
                })
                .await
            }
            Request::SetDraft { thread_id, text } => {
                let draft = (!text.trim().is_empty()).then_some(text);
                self.thread_call(&thread_id, |reply| ThreadCmd::SetDraft { draft, reply })
                    .await
            }
            Request::ListThreads {
                query, project_id, ..
            } => Ok(Response::Json {
                value: self.list_threads_json(query.as_deref(), project_id.as_ref(), |_| true)?,
            }),
            Request::ListChatThreads { project_id, owner, elsewhere } => Ok(Response::Json {
                value: self.list_threads_json(None, None, |thread| {
                    thread.belongs_to_chat(&project_id, owner.as_deref(), &elsewhere)
                })?,
            }),
            Request::ListProjectThreads {
                project_id,
                owner,
                query,
            } => Ok(Response::Json {
                value: self.list_threads_json(query.as_deref(), Some(&project_id), |t| t.belongs_to_project(&owner))?,
            }),
            Request::ThreadOutcome { thread_id, .. } => Ok(Response::Json {
                value: self.thread_outcome(&thread_id)?,
            }),
            Request::ReadThread {
                thread_id, detail, ..
            } => Ok(Response::Text {
                text: self.read_thread_text(&thread_id, detail)?,
            }),
            Request::SetThreadActive { thread_id, activity, stop } => match activity {
                ThreadActivity::Close => self.close_thread(&thread_id, stop).await,
                ThreadActivity::Open | ThreadActivity::Import => {
                    let import = activity == ThreadActivity::Import;
                    self.thread_call(&thread_id, |reply| ThreadCmd::Open { import, reply }).await
                }
            },
            Request::SetThreadParent { thread_id, parent } => {
                let known = self.with_store(|s| s.thread(&parent))?.is_some();
                if !known || parent == thread_id {
                    return Err(ErrorBody::new(
                        ErrorCode::NotFound,
                        "the thread that started it is not on this machine",
                    ));
                }
                self.thread_call(&thread_id, |reply| ThreadCmd::SetParent { parent, reply })
                    .await
            }
            Request::SetWaitedThreads { .. } => Err(ErrorBody::new(
                ErrorCode::BadRequest,
                "only a connected client says which threads agents wait for",
            )),
            Request::OpenAside { thread_id } => self.open_aside(&thread_id).await,
            Request::OpenTests { thread_id } => self.open_tests(&thread_id).await,
            Request::NoteTestRun { thread_id, run } => self.note_test_run(&thread_id, run).await,
            Request::InterruptTestRun { thread_id, run_id } => self.interrupt_test_run(&thread_id, run_id).await,
            Request::ListSpawnedThreads { thread_id } => Ok(Response::Json {
                value: self.spawned_threads(&thread_id)?,
            }),
            Request::ReportResult { thread_id, result } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::ReportResult { result, reply })
                    .await
            }
            Request::RenameThread { thread_id, title } => {
                let title = title.trim().to_owned();
                if title.is_empty() {
                    return Err(ErrorBody::new(ErrorCode::BadRequest, "empty title"));
                }
                self.thread_call(&thread_id, |reply| ThreadCmd::Rename { title, reply })
                    .await
            }
            Request::DeleteThread { thread_id } => {
                self.thread_call(&thread_id, |reply| ThreadCmd::Delete { reply }).await
            }
            other => Err(ErrorBody::new(
                ErrorCode::Unsupported,
                format!("the chat doesn't serve `{}`", request_op(&other)),
            )),
        }
    }

    fn add_project(&self, path: String, name: Option<String>) -> CoreResult<Response> {
        let path = expand_tilde(&path);
        let canonical = loft_config::canonicalize(&path).map_err(|e| {
            ErrorBody::new(ErrorCode::BadRequest, format!("{}: {e}", path.display()))
        })?;
        if !canonical.is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::BadRequest,
                format!("{} is not a directory", canonical.display()),
            ));
        }
        let root_path = canonical.to_string_lossy().into_owned();
        let _adding = lock(&self.adding);
        if let Some(project) = self.with_store(|s| s.project_by_path(&root_path))? {
            return Ok(Response::Project { project });
        }
        let project = Project {
            id: ProjectId::new(),
            name: name.unwrap_or_else(|| {
                canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root_path.clone())
            }),
            root_path,
            created_at_ms: now_ms(),
            defaults: Default::default(),
            icon: None,
        };
        self.commit(vec![Event::ProjectAdded {
            project: project.clone(),
        }])?;
        Ok(Response::Project { project })
    }

    /// The built-in "Chats" project (created on first use).
    pub(crate) fn chats_project(&self) -> CoreResult<Project> {
        let dir = self.opts().chats_dir.clone();
        std::fs::create_dir_all(&dir).map_err(internal)?;
        match self.add_project(dir.to_string_lossy().into_owned(), Some("Chats".into()))? {
            Response::Project { project } => Ok(project),
            _ => Err(ErrorBody::new(ErrorCode::Internal, "no chats project")),
        }
    }

    fn create_chat(&self, harness: HarnessId) -> CoreResult<Response> {
        let project = self.chats_project()?;
        let Response::Thread { mut thread } = self.create_thread(project.id, harness, None)? else {
            return Err(ErrorBody::new(ErrorCode::Internal, "no thread"));
        };
        let own = std::path::Path::new(&project.root_path).join(thread.id.as_str());
        std::fs::create_dir_all(&own).map_err(internal)?;
        thread.cwd = own.to_string_lossy().into_owned();
        thread.workspace = loft_protocol::ThreadWorkspace::Local;
        self.commit(vec![Event::ThreadUpdated {
            thread: thread.clone(),
        }])?;
        Ok(Response::Thread { thread })
    }

    fn create_thread(
        &self,
        project_id: ProjectId,
        harness: HarnessId,
        title: Option<String>,
    ) -> CoreResult<Response> {
        let thread = self.new_thread(project_id, harness, title)?;
        self.commit(vec![Event::ThreadCreated {
            thread: thread.clone(),
        }])?;
        Ok(Response::Thread { thread })
    }

    /// A new thread of the project `project_id` with its project's and its agent's
    /// defaults, working in the project's folder, not yet stored.
    pub(crate) fn new_thread(
        &self,
        project_id: ProjectId,
        harness: HarnessId,
        title: Option<String>,
    ) -> CoreResult<Thread> {
        let project = self
            .with_store(|s| s.project(&project_id))?
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "project not found"))?;
        // The project's own defaults come first (Settings ▸ Projects).
        let d = project.defaults.clone();
        let harness = d
            .agent
            .clone()
            .filter(|a| self.harness(a).is_some())
            .unwrap_or(harness);
        if self.harness(&harness).is_none() {
            return Err(ErrorBody::new(
                ErrorCode::BadRequest,
                format!("unknown harness `{harness}`"),
            ));
        }
        let now = now_ms();
        // The chat makes no worktrees: every thread works in its project's folder.
        let workspace = loft_protocol::ThreadWorkspace::Local;
        let (model, permission_mode, effort) = thread_defaults(&self.config(), &harness);
        // A model and effort set for the project's agent.
        let own = d.agent.as_ref() == Some(&harness);
        let model = d.model.clone().filter(|_| own).or(model);
        let effort = d.effort.clone().filter(|_| own).or(effort);
        Ok(Thread {
            id: ThreadId::new(),
            project_id,
            title: title.unwrap_or_else(|| "New thread".into()),
            harness,
            cwd: project.root_path,
            model,
            permission_mode,
            effort,
            native_session_id: None,
            status: ThreadStatus::Idle,
            created_at_ms: now,
            updated_at_ms: now,
            workspace,
            parent: None,
            slash_commands: Vec::new(),
            command_info: Vec::new(),
            started_at_ms: None,
            draft: None,
            waiting_on: Vec::new(),
            waits_for_threads: Vec::new(),
            background_tasks: Vec::new(),
            limit: None,
            automation_id: None,
            pull_request: None,
            landed: false,
            suggestion: None,
            handover: None,
            harness_sessions: Default::default(),
            role: None,
            ide_binding: None,
            checkout_origin: None,
            active_at_ms: None,
            closed_with: Vec::new(),
            workspace_revision: 0,
            private_created: false,
            seen_branch: None,
            dropped_messages: Vec::new(),
            tests: None,
        })
    }

    /// Stop a thread's running turn, and the turns of the threads its agent
    /// started (and theirs): stopping an orchestrator stops its workers.
    /// Not the ones it started as threads of their own (`detached`).
    /// `send_held` is about the thread itself (see `Request::Interrupt`).
    pub(crate) async fn interrupt(self: &Arc<Self>, thread_id: &ThreadId, send_held: bool) -> CoreResult<Response> {
        let own = self
            .thread_call(thread_id, |reply| ThreadCmd::Interrupt { send_held, reply })
            .await;
        let threads = self.with_store(|s| s.threads())?;
        let mut stopped = false;
        let mut parents = vec![thread_id.clone()];
        while let Some(parent) = parents.pop() {
            for child in threads.iter().filter(|t| {
                t.parent.as_ref().is_some_and(|p| {
                    p.thread_id == parent
                        && p.kind == loft_protocol::ForkKind::Spawned
                        && !p.detached
                })
            }) {
                parents.push(child.id.clone());
                if matches!(
                    child.status,
                    ThreadStatus::Running | ThreadStatus::WaitingApproval
                ) {
                    stopped |= self
                        .thread_call(&child.id, |reply| ThreadCmd::Interrupt { send_held: false, reply })
                        .await
                        .is_ok();
                }
            }
        }
        // Nothing of its own to stop, but something it started was.
        if stopped { Ok(Response::Ok) } else { own }
    }

    pub(crate) async fn thread_call(
        self: &Arc<Self>,
        thread_id: &ThreadId,
        make: impl FnOnce(oneshot::Sender<CoreResult<Response>>) -> ThreadCmd,
    ) -> CoreResult<Response> {
        let handle = self.thread_handle(thread_id)?;
        let (tx, rx) = oneshot::channel();
        handle
            .send(make(tx))
            .map_err(|_| internal("thread actor stopped"))?;
        rx.await
            .map_err(|_| internal("thread actor dropped request"))?
    }

    pub(crate) fn thread_handle(
        self: &Arc<Self>,
        thread_id: &ThreadId,
    ) -> CoreResult<ThreadHandle> {
        let mut threads = lock(&self.threads);
        if let Some(h) = threads.get(thread_id).filter(|h| !h.is_closed()) {
            return Ok(h.clone());
        }
        let thread = self
            .with_store(|s| s.thread(thread_id))?
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        let handle = thread::spawn(self.clone(), thread);
        threads.insert(thread_id.clone(), handle.clone());
        Ok(handle)
    }

    /// Called by the thread's actor after it has stopped the session. A failed
    /// database write must leave the chat folder and its uploads intact.
    async fn erase_thread(&self, thread: &Thread) -> CoreResult<Response> {
        let id = &thread.id;
        self.commit(vec![Event::ThreadDeleted {
            thread_id: id.clone(),
        }])?;
        lock(&self.threads).remove(id);
        let attachments = self.opts().attachments_dir.join(id.as_str());
        let chats = self.opts().chats_dir.clone();
        let cwd = PathBuf::from(&thread.cwd);
        let own_chat_dir = cwd.file_name().is_some_and(|n| n == id.as_str())
            && cwd.parent().is_some_and(|parent| same_dir(parent, &chats));
        let _ = tokio::task::spawn_blocking(move || {
            let _ = std::fs::remove_dir_all(&attachments);
            if own_chat_dir {
                let _ = std::fs::remove_dir_all(&cwd);
            }
        })
        .await;
        Ok(Response::Ok)
    }

    /// Stop all harness sessions (host shutdown).
    pub async fn shutdown(&self) {
        let handles: Vec<ThreadHandle> = lock(&self.threads).drain().map(|(_, h)| h).collect();
        let mut waits = Vec::new();
        for h in handles {
            let (tx, rx) = oneshot::channel();
            if h.send(ThreadCmd::Shutdown { done: tx }).is_ok() {
                waits.push(rx);
            }
        }
        for w in waits {
            let _ = tokio::time::timeout(Duration::from_secs(10), w).await;
        }
    }

    /// Whether any agent is at work (upgrade gating): a thread has a
    /// running turn, or its agent left work going in the
    /// background (subagents, shells), which would die with the daemon.
    pub fn is_busy(&self) -> bool {
        self.with_store(|s| {
            Ok(!s.running_turns()?.is_empty()
                || s.threads()?.iter().any(|t| !t.in_background().is_empty()))
        })
        .unwrap_or(true)
    }

    pub(crate) fn record_process(&self, pid: u32, kind: &str, thread: &ThreadId) {
        let _ = self.with_store(|s| s.record_process(pid, kind, Some(thread)));
    }

    pub(crate) fn forget_process(&self, pid: u32) {
        let _ = self.with_store(|s| s.forget_process(pid));
    }
}

/// `[harness.<id>]` settings for a harness (defaults when unknown).
impl Core {
    /// A one-off answer from an agent's CLI: no tools, no session, low
    /// effort (Claude `-p`, `codex exec`, `opencode run`, `agy --print`,
    /// `kiro-cli chat`).
    ///
    /// The prompt (the user's conversation) goes on the CLI's stdin when
    /// supported, never its command line: every account on the computer can
    /// read a process's arguments (`/proc/<pid>/cmdline` on Linux, `ps`).
    /// Each of these reads its prompt from stdin when given none as an
    /// argument and stdin isn't a terminal (checked against Claude Code 2.1,
    /// Codex 0.170 and OpenCode 2.3).
    pub(crate) async fn ask_once(
        &self,
        prompt: String,
        harness: HarnessId,
        model: Option<String>,
    ) -> CoreResult<Response> {
        self.ask_once_as(None, prompt, harness, model).await
    }

    /// [`Self::ask_once`] with a fixed role for the model (a constant, never
    /// the user's text: Claude takes it on its command line). Claude's own
    /// system prompt makes it a helpful assistant, which pulls a task like
    /// "write the user's next message" back into the assistant's voice, so
    /// for Claude it replaces that prompt (`--system-prompt`); the other
    /// CLIs have no such flag and get it ahead of the prompt.
    pub(crate) async fn ask_once_as(
        &self,
        system: Option<&'static str>,
        prompt: String,
        harness: HarnessId,
        model: Option<String>,
    ) -> CoreResult<Response> {
        let prompt = match system {
            Some(system) if harness.as_str() != HarnessId::CLAUDE => {
                format!("{system}\n\n{prompt}")
            }
            _ => prompt,
        };
        let base_env = self.env_async().await;
        let hcfg = harness_config(&self.config(), &harness);
        let env = agent_env(&base_env, &hcfg);
        let name = match harness.as_str() {
            HarnessId::CLAUDE => "claude",
            HarnessId::CODEX => "codex",
            HarnessId::OPENCODE => "opencode",
            HarnessId::ANTIGRAVITY => "agy",
            HarnessId::KIRO => "kiro-cli",
            other => {
                return Err(ErrorBody::new(
                    ErrorCode::BadRequest,
                    format!("`{other}` can't answer one-off questions"),
                ));
            }
        };
        let binary = match (hcfg.path != "auto").then(|| PathBuf::from(&hcfg.path)) {
            Some(b) => b,
            None => loft_config::which(name, env.get("PATH").map(String::as_str).unwrap_or(""))
                .ok_or_else(|| {
                    ErrorBody::new(ErrorCode::Harness, format!("`{name}` isn't installed"))
                })?,
        };
        let kind = harness.clone();
        let run = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
            use anyhow::Context as _;
            // An empty folder of the user's own: the CLI reads its project
            // settings (MCP servers, plugins, instructions) from where it
            // runs, and on Linux the temporary folder is shared with every
            // account on the computer.
            let dir = loft_config::private_temp_dir("agentloft-ask")
                .context("a private folder to ask in")?;
            let answer_file = dir.join(format!("agentloft-ask-{}.txt", uuid::Uuid::new_v4()));
            let mut cmd = std::process::Command::new(&binary);
            match kind.as_str() {
                HarnessId::CLAUDE => {
                    cmd.args(["-p", "--output-format", "text"]);
                    if let Some(m) = &model {
                        cmd.args(["--model", m]);
                    }
                    // A user default of high effort would take minutes here.
                    // No session: these don't belong in `claude --resume`.
                    if let Some(system) = system {
                        cmd.args(["--system-prompt", system]);
                    }
                    cmd.args(["--effort", "low"]).args([
                        "--no-session-persistence",
                        "--tools",
                        "",
                        "--settings",
                        r#"{"disableAllHooks":true}"#,
                    ]);
                }
                HarnessId::CODEX => {
                    cmd.args(["exec", "--skip-git-repo-check", "--ephemeral"])
                        .args(["-s", "read-only", "-c", "model_reasoning_effort=low"])
                        // No tools wanted: leave out what would load them
                        // (and the user's hooks, which would run for it).
                        .args(CODEX_ASK_OFF.iter().flat_map(|key| ["-c", key]))
                        .arg("-o")
                        .arg(&answer_file);
                    if let Some(m) = &model {
                        cmd.args(["-m", m]);
                    }
                    // `-`: the prompt is on stdin.
                    cmd.arg("-");
                }
                HarnessId::OPENCODE => {
                    // No message: `opencode run` reads it from stdin.
                    cmd.arg("run");
                    if let Some(m) = &model {
                        cmd.args(["-m", m]);
                    }
                }
                HarnessId::ANTIGRAVITY => {
                    // `--print` wants the prompt as its value; with
                    // stream-json input it is on stdin instead.
                    cmd.args([
                        "--print=",
                        "--input-format",
                        "stream-json",
                        "--output-format",
                        "stream-json",
                        "--disable-slash-commands",
                        "--effort",
                        "low",
                    ]);
                    if let Some(m) = &model {
                        cmd.args(["--model", m]);
                    }
                }
                HarnessId::KIRO => {
                    cmd.args(["chat", "--no-interactive", "--trust-tools="]);
                    if let Some(m) = &model {
                        cmd.args(["--model", m]);
                    }
                }
                other => {
                    anyhow::bail!("`{other}` can't answer one-off questions");
                }
            }
            use std::io::Write as _;
            use std::process::Stdio;
            let antigravity = kind.as_str() == HarnessId::ANTIGRAVITY;
            let prompt = if antigravity {
                antigravity_message(&prompt)
            } else {
                prompt
            };
            let mut child = cmd
                .current_dir(&dir)
                .env_clear()
                .envs(env.iter())
                .env("NO_COLOR", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .with_context(|| format!("run {}", binary.display()))?;
            let mut stdin = child.stdin.take().context("the agent's stdin")?;
            // Written beside reading its output: a long prompt fills the
            // pipe before the CLI has read it all. A CLI that stops reading
            // early (it failed) says why on stderr.
            let writer = std::thread::spawn(move || {
                let _ = stdin.write_all(prompt.as_bytes());
            });
            let out = child
                .wait_with_output()
                .with_context(|| format!("run {}", binary.display()))?;
            let _ = writer.join();
            if antigravity {
                let (conversation, answer) =
                    antigravity_answer(&String::from_utf8_lossy(&out.stdout));
                // It saves every question as a conversation: this one isn't
                // the user's, so it goes again (this one only, by its id).
                if let Some(id) = conversation {
                    let _ = std::process::Command::new(&binary)
                        .args(["conversations", "clean", "--yes", &id])
                        .current_dir(&dir)
                        .env_clear()
                        .envs(env.iter())
                        .stdin(Stdio::null())
                        .output();
                }
                return answer.with_context(|| {
                    format!(
                        "{} gave no answer: {}",
                        binary.display(),
                        String::from_utf8_lossy(&out.stderr).trim()
                    )
                });
            }
            anyhow::ensure!(
                out.status.success(),
                "{} failed: {}",
                binary.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            );
            let text = match std::fs::read_to_string(&answer_file) {
                Ok(text) => {
                    let _ = std::fs::remove_file(&answer_file);
                    text
                }
                Err(_) => String::from_utf8_lossy(&out.stdout).into_owned(),
            };
            Ok(strip_ansi(&text))
        });
        let text = tokio::time::timeout(std::time::Duration::from_secs(240), run)
            .await
            .map_err(|_| ErrorBody::new(ErrorCode::Harness, "The agent took too long"))?
            .map_err(internal)?
            .map_err(|e| ErrorBody::new(ErrorCode::Harness, format!("{e:#}")))?;
        Ok(Response::Text { text })
    }
}

/// `prompt` as a line of `agy --input-format stream-json`.
fn antigravity_message(prompt: &str) -> String {
    let message = serde_json::json!({ "role": "user", "content": prompt });
    format!(
        "{}\n",
        serde_json::json!({ "event": "user", "message": message })
    )
}

/// What `agy --output-format stream-json` said: the conversation it saved,
/// and its answer.
fn antigravity_answer(stdout: &str) -> (Option<String>, anyhow::Result<String>) {
    let mut conversation = None;
    let mut answer = Err(anyhow::anyhow!("it ended without a result"));
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v["event"] == "init"
            && let Some(id) = v["conversation_id"].as_str()
            && uuid::Uuid::parse_str(id).is_ok()
        {
            conversation = Some(id.to_owned());
        }
        if v["event"] == "result" {
            let result = &v["result"];
            answer = match result["response"].as_str() {
                Some(text) if result["status"] == "SUCCESS" => Ok(text.to_owned()),
                _ => Err(anyhow::anyhow!(
                    "{}",
                    result["error"].as_str().unwrap_or("it failed")
                )),
            };
        }
    }
    (conversation, answer)
}

/// `codex exec -c` overrides for a one-off answer: hooks, plugins, apps,
/// memories, subagents and web search off (checked against Codex 0.167;
/// unknown keys only draw a warning).
const CODEX_ASK_OFF: &[&str] = &[
    "features.hooks=false",
    "features.plugins=false",
    "features.apps=false",
    "features.memories=false",
    "features.multi_agent=false",
    "web_search=\"disabled\"",
];

/// Drop terminal colour codes from CLI output.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

pub(crate) fn harness_config(
    config: &loft_config::Config,
    harness: &HarnessId,
) -> loft_config::HarnessConfig {
    match harness.as_str() {
        HarnessId::CODEX => config.harness.codex.clone(),
        HarnessId::CLAUDE => config.harness.claude.clone(),
        HarnessId::OPENCODE => config.harness.opencode.clone(),
        HarnessId::ANTIGRAVITY => config.harness.antigravity.clone(),
        HarnessId::KIRO => config.harness.kiro.clone(),
        other => {
            if let Some(custom) = config.harness.acp.iter().find(|a| a.id == other) {
                loft_config::HarnessConfig {
                    path: if custom.command.trim().is_empty() {
                        "auto".into()
                    } else {
                        custom.command.clone()
                    },
                    env: custom.env.clone(),
                    ..loft_config::HarnessConfig::default()
                }
            } else {
                loft_config::HarnessConfig::default()
            }
        }
    }
}

/// The user's per-harness defaults for a new thread: model and mode.
pub(crate) fn thread_defaults(
    config: &loft_config::Config,
    harness: &HarnessId,
) -> (
    Option<String>,
    Option<loft_protocol::PermissionMode>,
    Option<String>,
) {
    let h = harness_config(config, harness);
    let set = |v: &str| (v != "auto" && !v.is_empty()).then(|| v.to_owned());
    let mode = serde_json::from_value(serde_json::json!(h.default_permission_mode)).ok();
    (set(&h.default_model), mode, set(&h.default_effort))
}

/// The login environment plus the agent's own `env` from its settings.
pub(crate) fn agent_env(
    base: &std::collections::HashMap<String, String>,
    hcfg: &loft_config::HarnessConfig,
) -> std::collections::HashMap<String, String> {
    let mut env = base.clone();
    env.extend(hcfg.env.iter().map(|(k, v)| (k.clone(), v.clone())));
    env
}

/// What an agent's session runs with: [`agent_env`], plus the thread it
/// works for ([`THREAD_ENV`]) and, with the MCP bridge, the commands of
/// [`McpBridge::bin_dir`] first on its `PATH`.
pub(crate) fn session_env(
    base: &std::collections::HashMap<String, String>,
    hcfg: &loft_config::HarnessConfig,
    bridge: Option<&McpBridge>,
    thread: &ThreadId,
) -> std::collections::HashMap<String, String> {
    let mut env = agent_env(base, hcfg);
    env.insert(THREAD_ENV.into(), thread.to_string());
    if let Some(bridge) = bridge {
        // Windows' names aren't case-sensitive: one `PATH`, however spelt.
        let key = env
            .keys()
            .find(|k| k.eq_ignore_ascii_case("PATH"))
            .cloned()
            .unwrap_or_else(|| "PATH".into());
        let path = env.remove(&key).unwrap_or_default();
        let dir = bridge.bin_dir().to_string_lossy().into_owned();
        let path = if path.is_empty() {
            dir
        } else {
            format!("{dir}{}{path}", loft_config::PATH_SEPARATOR)
        };
        env.insert("PATH".into(), path);
    }
    env
}

/// Load a thread's item page without deserializing off-page subagent items.
fn load_item_page(
    s: &Store,
    id: &ThreadId,
    before: Option<u64>,
) -> anyhow::Result<item_pages::Page> {
    if before.is_none() && s.items_count(id)? <= item_pages::WHOLE_UP_TO {
        return Ok(item_pages::page(s.items(id)?, None));
    }
    let top = s.top_level_items(id)?;
    let mut page = item_pages::page_trimmed(top, before);
    let shown: std::collections::HashSet<ItemId> =
        page.items.iter().map(|i| i.id.clone()).collect();
    if !shown.is_empty() {
        let mut added = false;
        for parent in s.subagent_parents(id)? {
            if shown.contains(&parent) {
                let tail = item_pages::subagent_tail(s.subagent_items(id, &parent)?);
                if !tail.is_empty() {
                    page.items.extend(tail);
                    added = true;
                }
            }
        }
        if added {
            page.items.sort_by_key(|i| i.ordinal);
        }
    }
    Ok(page)
}

fn expand_tilde(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    }
}

/// A request's `op`, as it is on the wire.
fn request_op(req: &Request) -> String {
    serde_json::to_value(req)
        .ok()
        .and_then(|v| v["op"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "?".into())
}

/// Whether `a` and `b` are the same folder, links and `..` resolved.
fn same_dir(a: &std::path::Path, b: &std::path::Path) -> bool {
    let canon = |p: &std::path::Path| loft_config::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Best-effort, fast local authentication check for an installed agent CLI.
fn probe_harness_auth(
    id: &str,
    binary: &std::path::Path,
    env: &std::collections::HashMap<String, String>,
) -> Option<loft_protocol::HarnessAuth> {
    let home = env
        .get("HOME")
        .or_else(|| env.get("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(std::env::home_dir);
    let has_env = |key: &str| env.get(key).is_some_and(|v| !v.trim().is_empty());

    match id {
        HarnessId::CLAUDE => {
            if has_env("ANTHROPIC_API_KEY") || has_env("CLAUDE_CODE_OAUTH_TOKEN") {
                return Some(loft_protocol::HarnessAuth {
                    signed_in: true,
                    account: Some("API key / token".into()),
                    login_command: Some("claude auth login".into()),
                    hint: None,
                });
            }
            // Fast local check (~0.1ms) before spawning `claude auth status` (~400ms).
            let claude_json = home.as_ref().map(|h| h.join(".claude.json"));
            let email = claude_json
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| {
                    v.pointer("/oauthAccount/emailAddress")
                        .and_then(|s| s.as_str())
                        .map(str::to_owned)
                });
            let creds = home
                .as_ref()
                .is_some_and(|h| h.join(".claude").join(".credentials.json").is_file());
            if email.is_some() || creds {
                return Some(loft_protocol::HarnessAuth {
                    signed_in: true,
                    account: email,
                    login_command: Some("claude auth login".into()),
                    hint: None,
                });
            }
            if let Some(out) = quick_cli_output(binary, &["auth", "status"], env)
                && out.status.success()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) {
                    let logged_in = v.get("loggedIn").and_then(|b| b.as_bool()).unwrap_or(false);
                    let account = v
                        .get("email")
                        .and_then(|s| s.as_str())
                        .or_else(|| v.get("authMethod").and_then(|s| s.as_str()))
                        .map(str::to_owned);
                    return Some(loft_protocol::HarnessAuth {
                        signed_in: logged_in,
                        account,
                        login_command: Some("claude auth login".into()),
                        hint: (!logged_in).then(|| "Run `claude auth login` to sign in.".into()),
                    });
                }
            }
            Some(loft_protocol::HarnessAuth {
                signed_in: false,
                account: None,
                login_command: Some("claude auth login".into()),
                hint: Some("Run `claude auth login` to sign in.".into()),
            })
        }
        HarnessId::CODEX => {
            if has_env("OPENAI_API_KEY") {
                return Some(loft_protocol::HarnessAuth {
                    signed_in: true,
                    account: Some("OPENAI_API_KEY".into()),
                    login_command: Some("codex login".into()),
                    hint: None,
                });
            }
            let codex_home = env
                .get("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| home.as_ref().map(|h| h.join(".codex")));
            let auth_file = codex_home.map(|d| d.join("auth.json"));
            let signed_in = auth_file
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some_and(|v| {
                    v.get("OPENAI_API_KEY")
                        .and_then(|s| s.as_str())
                        .is_some_and(|s| !s.is_empty())
                        || v.get("tokens").is_some_and(|t| !t.is_null())
                });
            Some(loft_protocol::HarnessAuth {
                signed_in,
                account: signed_in.then(|| "ChatGPT / Codex account".into()),
                login_command: Some("codex login".into()),
                hint: (!signed_in).then(|| "Run `codex login` to sign in.".into()),
            })
        }
        HarnessId::KIRO => {
            if let Some(out) = quick_cli_output(binary, &["whoami"], env) {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                let signed_in = out.status.success() && !text.is_empty();
                let account = signed_in
                    .then(|| text.lines().next().map(|l| l.trim().to_owned()))
                    .flatten();
                return Some(loft_protocol::HarnessAuth {
                    signed_in,
                    account,
                    login_command: Some("kiro-cli login".into()),
                    hint: (!signed_in).then(|| "Run `kiro-cli login` to sign in.".into()),
                });
            }
            Some(loft_protocol::HarnessAuth {
                signed_in: false,
                account: None,
                login_command: Some("kiro-cli login".into()),
                hint: Some("Run `kiro-cli login` to sign in.".into()),
            })
        }
        HarnessId::ANTIGRAVITY => {
            let has_creds = home.as_ref().is_some_and(|h| {
                h.join(".gemini/antigravity-cli").is_dir()
                    || h.join(".gemini/oauth_creds.json").is_file()
                    || h.join(".config/antigravity").is_dir()
            });
            Some(loft_protocol::HarnessAuth {
                signed_in: has_creds,
                account: has_creds.then(|| "Google Antigravity".into()),
                login_command: Some("agy acp --login".into()),
                hint: (!has_creds).then(|| "Run `agy acp --login` to sign in.".into()),
            })
        }
        copilot::ID => Some(copilot::auth(env, home.as_deref())),
        HarnessId::OPENCODE => {
            let has_key = has_env("OPENAI_API_KEY")
                || has_env("ANTHROPIC_API_KEY")
                || has_env("OPENROUTER_API_KEY")
                || has_env("GEMINI_API_KEY");
            let auth_file = home
                .as_ref()
                .is_some_and(|h| h.join(".local/share/opencode/auth.json").is_file());
            let signed_in = has_key || auth_file;
            Some(loft_protocol::HarnessAuth {
                signed_in,
                account: signed_in.then(|| {
                    if auth_file {
                        "OpenCode auth".into()
                    } else {
                        "Provider API key".into()
                    }
                }),
                login_command: Some("opencode auth login".into()),
                hint: (!signed_in)
                    .then(|| "Run `opencode auth login` to configure providers.".into()),
            })
        }
        _ => None,
    }
}

/// Run a fast, non-interactive CLI status command with a short timeout.
fn quick_cli_output(
    binary: &std::path::Path,
    args: &[&str],
    env: &std::collections::HashMap<String, String>,
) -> Option<std::process::Output> {
    let mut cmd = std::process::Command::new(binary);
    cmd.args(args)
        .env_clear()
        .envs(env.iter())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Core, CoreOptions};
    use loft_harness::fake::FakeHarness;
    use loft_protocol::{HarnessId, Request, Response};
    use std::sync::Arc;

    async fn chat() -> (tempfile::TempDir, Arc<Core>, loft_protocol::Thread) {
        let dir = tempfile::tempdir().unwrap();
        let store = loft_store::Store::open_in_memory().unwrap();
        let opts = CoreOptions {
            chats_dir: dir.path().join("chats"),
            attachments_dir: dir.path().join("attachments"),
            ..CoreOptions::default()
        };
        let core = Core::new(store, vec![Arc::new(FakeHarness)], opts);
        let created = core
            .handle(Request::CreateChat {
                harness: HarnessId(HarnessId::FAKE.into()),
            })
            .await;
        let Ok(Response::Thread { thread }) = created else {
            panic!("no chat");
        };
        (dir, core, thread)
    }

    /// A thread whose commands printed megabytes still opens on a phone: clients
    /// get the start of each output, however they ask; the store keeps it all.
    #[tokio::test]
    async fn clients_get_huge_tool_outputs_cut() {
        use loft_protocol::{Event, Item, ItemBody, ItemId, ItemStatus, Snapshot, Topic};
        let (_dir, core, thread) = chat().await;
        let huge = "A".repeat(1 << 20);
        let parent = ItemId::new();
        let call = |id: &ItemId, ordinal, parent_id| Event::ItemUpserted {
            item: Item {
                id: id.clone(),
                thread_id: thread.id.clone(),
                turn_id: None,
                ordinal,
                status: ItemStatus::Completed,
                body: ItemBody::ToolCall {
                    tool: "Bash".into(),
                    tool_kind: loft_protocol::ToolKind::Command,
                    title: "base64 narration.wav".into(),
                    input: serde_json::json!({}),
                    output: Some(huge.clone()),
                    is_error: false,
                    images: Vec::new(),
                },
                updated_at_ms: 10,
                parent_id,
                started_at_ms: None,
            },
        };
        core
            .commit(vec![
                call(&parent, 1, None),
                call(&ItemId::new(), 2, Some(parent.clone())),
            ])
            .unwrap();
        let longest = |items: &[Item]| {
            items
                .iter()
                .filter_map(|i| match &i.body {
                    ItemBody::ToolCall { output, .. } => output.as_ref().map(String::len),
                    _ => None,
                })
                .max()
                .unwrap()
        };

        let Snapshot::Thread { items, .. } =
            core.snapshot(&Topic::Thread(thread.id.clone())).unwrap()
        else {
            panic!("expected Thread snapshot");
        };
        assert_eq!(items.len(), 2);
        assert!(longest(&items) <= loft_protocol::OUTPUT_SENT);
        for page in [
            loft_protocol::ItemsPage::Steps { of: parent },
            loft_protocol::ItemsPage::Before { ordinal: 2 },
        ] {
            let Response::Items { items, .. } = core.thread_items(&thread.id, page).unwrap() else {
                panic!("expected Items");
            };
            assert!(longest(&items) <= loft_protocol::OUTPUT_SENT);
        }

        let stored = core.with_store(|s| s.items(&thread.id)).unwrap();
        assert_eq!(longest(&stored), huge.len());
    }

    #[tokio::test]
    async fn local_path_attachments_are_referenced_without_copying() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("demo.mp4");
        let file = std::fs::File::create(&video).unwrap();
        file.set_len(25 * 1024 * 1024).unwrap();
        drop(file);

        let store = loft_store::Store::open_in_memory().unwrap();
        let opts = crate::CoreOptions {
            attachments_dir: dir.path().join("attachments"),
            ..crate::CoreOptions::default()
        };
        let core = crate::Core::new(store, vec![], opts);
        let thread_id = loft_protocol::ThreadId::new();

        let stored = core
            .store_attachments(
                &thread_id,
                vec![loft_protocol::Attachment {
                    name: "demo.mp4".into(),
                    mime: "video/mp4".into(),
                    data: Default::default(),
                    path: Some(video.to_string_lossy().into_owned()),
                }],
            )
            .await
            .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].path, video.to_string_lossy());
        assert_eq!(stored[0].mime, "video/mp4");
        assert!(!dir.path().join("attachments").exists());

        // Relative paths and missing files are rejected.
        let rel = core
            .store_attachments(
                &thread_id,
                vec![loft_protocol::Attachment {
                    name: "demo.mp4".into(),
                    mime: "video/mp4".into(),
                    data: Default::default(),
                    path: Some("demo.mp4".into()),
                }],
            )
            .await;
        assert!(rel.is_err());

        let missing = core
            .store_attachments(
                &thread_id,
                vec![loft_protocol::Attachment {
                    name: "gone.mp4".into(),
                    mime: "video/mp4".into(),
                    data: Default::default(),
                    path: Some(dir.path().join("gone.mp4").to_string_lossy().into_owned()),
                }],
            )
            .await;
        assert!(missing.is_err());
    }

    #[tokio::test]
    async fn a_folder_two_clients_add_at_once_is_one_project() {
        let (dir, core, _) = chat().await;
        for round in 0..20 {
            let folder = dir.path().join(round.to_string());
            std::fs::create_dir(&folder).unwrap();
            let path = folder.to_string_lossy().into_owned();
            let together = std::sync::Barrier::new(4);
            let added: Vec<_> = std::thread::scope(|scope| {
                let clients: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            together.wait();
                            core.add_project(path.clone(), None)
                        })
                    })
                    .collect();
                clients.into_iter().map(|client| client.join().unwrap()).collect()
            });
            let ids: std::collections::HashSet<_> = added
                .into_iter()
                .map(|added| match added {
                    Ok(Response::Project { project }) => project.id,
                    other => panic!("not added: {other:?}"),
                })
                .collect();
            assert_eq!(ids.len(), 1);
        }
    }

    /// An agent that counts how often it was asked for its plan's limits.
    struct Limited(Arc<std::sync::atomic::AtomicU64>);

    impl loft_harness::Harness for Limited {
        fn id(&self) -> HarnessId {
            HarnessId("limited".into())
        }

        fn capabilities(&self) -> loft_harness::Capabilities {
            Default::default()
        }

        fn open_session(&self, _: loft_harness::SessionConfig) -> anyhow::Result<loft_harness::SessionHandle> {
            anyhow::bail!("asking for the limits starts no session")
        }

        fn plan_limits(
            &self,
            _: &std::collections::HashMap<String, String>,
            _: Option<std::path::PathBuf>,
        ) -> anyhow::Result<Option<serde_json::Value>> {
            let asked = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            Ok(Some(serde_json::json!({ "asked": asked })))
        }
    }

    #[tokio::test]
    async fn plan_limits_are_kept_for_a_while_unless_refreshed() {
        let store = loft_store::Store::open_in_memory().unwrap();
        let core = Core::new(store, vec![Arc::new(FakeHarness), Arc::new(Limited(Default::default()))], CoreOptions::default());
        let ask = async |harness: &str, refresh| {
            match core.handle(Request::PlanLimits { harness: HarnessId(harness.into()), refresh }).await {
                Ok(Response::AgentInfo { info }) => info,
                other => panic!("no limits: {other:?}"),
            }
        };
        assert_eq!(ask("limited", false).await["asked"], 1);
        assert_eq!(ask("limited", false).await["asked"], 1);
        assert_eq!(ask("limited", true).await["asked"], 2);
        assert!(ask(HarnessId::FAKE, false).await.is_null());
    }

    #[tokio::test]
    async fn an_early_reset_makes_the_limits_be_asked_for_again() {
        let store = loft_store::Store::open_in_memory().unwrap();
        let limited = HarnessId("limited".into());
        let reset: crate::ResetLimits = |_, _, credit, key| {
            assert_eq!((credit, key), (Some("c1"), "attempt"));
            Ok(loft_protocol::LimitReset::Reset)
        };
        let opts = CoreOptions { limit_resets: [(limited.clone(), reset)].into(), ..CoreOptions::default() };
        let core = Core::new(store, vec![Arc::new(FakeHarness), Arc::new(Limited(Default::default()))], opts);
        let ask = async || match core.handle(Request::PlanLimits { harness: limited.clone(), refresh: false }).await {
            Ok(Response::AgentInfo { info }) => info["asked"].as_u64(),
            other => panic!("no limits: {other:?}"),
        };
        let reset = async |harness: HarnessId| core.handle(Request::ResetLimits { harness, credit: Some("c1".into()), key: "attempt".into() }).await;
        assert_eq!(ask().await, Some(1));
        assert!(matches!(reset(limited.clone()).await, Ok(Response::LimitReset { outcome: loft_protocol::LimitReset::Reset })));
        assert_eq!(ask().await, Some(2));
        assert!(reset(HarnessId(HarnessId::FAKE.into())).await.is_err());
    }

    #[tokio::test]
    async fn pictures_tools_answer_with_are_kept_with_the_thread() {
        use loft_protocol::ItemBody;
        use std::time::Duration;

        let (dir, core, thread) = chat().await;
        let folder = dir.path().join("attachments").join(thread.id.as_str());
        core.handle(Request::SendMessage {
            thread_id: thread.id.clone(),
            text: "see:2".into(),
            attachments: vec![],
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let turns = core.with_store(|s| s.turns(&thread.id)).unwrap();
                if turns.last().is_some_and(|turn| turn.status.is_terminal()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        let items = core.with_store(|s| s.items(&thread.id)).unwrap();
        let pictures: Vec<_> = items.iter().filter_map(|item| match &item.body {
            ItemBody::ToolCall { images, .. } => Some(images),
            _ => None,
        }).collect();
        assert_eq!(pictures.len(), 2);
        for images in pictures {
            assert_eq!(images.len(), 1);
            assert_eq!(images[0].mime, "image/png");
            let path = std::path::Path::new(&images[0].path);
            assert!(path.starts_with(&folder));
            assert!(std::fs::read(path).unwrap().starts_with(b"\x89PNG"));
        }
        core.handle(Request::DeleteThread { thread_id: thread.id }).await.unwrap();
        assert!(!folder.exists());
    }

    #[tokio::test]
    async fn delete_thread_erases_a_chat_and_its_folder() {
        let (_dir, core, thread) = chat().await;
        assert!(std::path::Path::new(&thread.cwd).is_dir());
        let deleted = core
            .handle(Request::DeleteThread {
                thread_id: thread.id.clone(),
            })
            .await;
        assert!(matches!(deleted, Ok(Response::Ok)));
        assert!(core.with_store(|s| s.thread(&thread.id)).unwrap().is_none());
        assert!(!std::path::Path::new(&thread.cwd).exists());
    }
}
