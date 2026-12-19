// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf:
// crates/loftd/src/lib.rs, and changed: the chat's core, without web access,
// devices, automations, prices, pull requests or archive cleanup; its project
// threads' worktrees are made in the chat home's `worktrees` folder.

//! `agent-chat-host`: owns the store, the agents' sessions and the local
//! socket clients connect to, on the computer where the agents run. A client
//! elsewhere reaches it with `ssh <host> agent-chat-host bridge`.

pub mod bridge;
mod conn;

use agent_chat_core::{Core, CoreOptions};
use anyhow::{Context as _, Result};
use loft_client::local::Listener;
use loft_config::Paths;
use loft_harness::Harness;
use std::fs::File;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;

pub const BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("CARGO_PKG_NAME"));

/// Our executable's mtime at startup (see `Welcome::daemon_exe_mtime_ms`).
pub static EXE_MTIME: std::sync::LazyLock<Option<i64>> = std::sync::LazyLock::new(|| {
    std::env::current_exe()
        .ok()
        .and_then(|exe| loft_protocol::file_mtime_ms(&exe))
});

pub struct HostOptions {
    pub paths: Paths,
    pub harnesses: Vec<Arc<dyn Harness>>,
    pub capture_login_env: bool,
    /// MCP servers every agent session gets.
    pub mcp_servers: Vec<loft_harness::McpServer>,
}

/// A running host. Dropping it does not stop it; call [`Host::shutdown`].
pub struct Host {
    pub core: Arc<Core>,
    shutdown_tx: watch::Sender<bool>,
    /// Accepts clients on the local socket; `None` for a host [`Host::open`]
    /// made, whose clients come through [`Host::serve`].
    task: Option<tokio::task::JoinHandle<()>>,
    limits_task: tokio::task::JoinHandle<()>,
    _lock: File,
}

impl Host {
    /// Acquire the single-instance lock, recover state and start listening.
    pub async fn start(opts: HostOptions) -> Result<Self> {
        let paths = opts.paths.clone();
        let mut host = Self::open(opts)?;
        let socket = paths.socket_file();
        let listener = Listener::bind(&socket)
            .await
            .with_context(|| format!("bind {}", socket.display()))?;
        tracing::info!(socket = %socket.display(), pid = std::process::id(), "agent-chat-host listening");
        let shutdown_rx = host.shutdown_tx.subscribe();
        // Accept clients immediately, without waiting on the login shell.
        host.task = Some(tokio::spawn(accept_loop(listener, host.hub(), shutdown_rx, paths)));
        Ok(host)
    }

    /// Acquire the single-instance lock and recover state, without listening
    /// on the local socket: clients come through [`Host::serve`], from within
    /// this process. Must be called within a tokio runtime.
    pub fn open(opts: HostOptions) -> Result<Self> {
        let paths = opts.paths;
        paths.ensure_dirs()?;
        let lock = acquire_lock(&paths)?;

        let store = loft_store::Store::open(&paths.db_file())?;

        let env_cache = paths.run_dir().join("login-env.json");
        let (initial_env, env_ready_tx, env_ready_rx) = if opts.capture_login_env {
            if let Some(cached) = load_env_cache(&env_cache) {
                (Arc::new(cached), None, None)
            } else {
                let (tx, rx) = watch::channel(false);
                (Arc::new(loft_config::process_env()), Some(tx), Some(rx))
            }
        } else {
            (Arc::new(loft_config::process_env()), None, None)
        };
        let config = loft_config::Config::load(&paths).unwrap_or_else(|err| {
            tracing::warn!(%err, "invalid config.toml; using defaults");
            loft_config::Config::default()
        });
        let core = Core::new(
            store,
            opts.harnesses,
            CoreOptions {
                env: initial_env,
                config,
                chats_dir: paths.chats_dir(),
                config_file: Some(paths.config_file()),
                attachments_dir: paths.attachments_dir(),
                worktrees_dir: paths.worktrees_dir(),
                env_ready: env_ready_rx,
                mcp_servers: opts.mcp_servers,
                ..CoreOptions::default()
            },
        );
        let recovered = core.recover().map_err(|e| anyhow::anyhow!(e))?;
        if recovered > 0 {
            tracing::warn!(recovered, "marked turns interrupted after unclean shutdown");
        }

        let (shutdown_tx, _) = watch::channel(false);
        if opts.capture_login_env {
            let core_env = core.clone();
            tokio::spawn(async move {
                if let Ok(fresh) = tokio::task::spawn_blocking(|| {
                    loft_config::capture_login_env(Duration::from_secs(5))
                })
                .await
                {
                    save_env_cache(&env_cache, &fresh);
                    core_env.update_env(Arc::new(fresh));
                }
                if let Some(tx) = env_ready_tx {
                    let _ = tx.send(true);
                }
            });
        }
        let limits_task = core.spawn_limit_resumes();
        Ok(Self {
            core,
            shutdown_tx,
            task: None,
            limits_task,
            _lock: lock,
        })
    }

    /// Serve a client of this process over `stream`, which carries the same
    /// frames as the local socket. Must be called within a tokio runtime.
    pub fn serve<S>(&self, stream: S)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        tokio::spawn(conn::serve(stream, self.hub()));
    }

    /// What each of the host's connections needs.
    fn hub(&self) -> conn::Hub {
        conn::Hub {
            core: self.core.clone(),
            shutdown: self.shutdown_tx.clone(),
        }
    }

    /// Resolves when a client requested shutdown.
    pub async fn wait_for_shutdown_request(&self) {
        let mut rx = self.shutdown_tx.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        self.limits_task.abort();
        self.core.shutdown().await;
        if let Some(task) = self.task {
            let _ = task.await;
        }
        tracing::info!("agent-chat-host stopped");
    }
}

async fn accept_loop(
    mut listener: Listener,
    hub: conn::Hub,
    mut shutdown_rx: watch::Receiver<bool>,
    paths: Paths,
) {
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(stream) => {
                    if !loft_client::local::peer_allowed(&stream, &paths.run_dir()) {
                        tracing::warn!("rejected connection from another user");
                        continue;
                    }
                    tokio::spawn(conn::serve(stream, hub.clone()));
                }
                Err(err) => {
                    tracing::error!(%err, "accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
        }
    }
    loft_client::local::unbind(&paths.socket_file());
}

/// Wait up to `timeout` for another daemon on this home to release its
/// lock (an outdated daemon still stopping its agents during an update).
pub async fn wait_for_lock(paths: &Paths, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match acquire_lock(paths) {
            // Free: release it again; `Daemon::start` takes it for real.
            Ok(file) => {
                drop(file);
                return;
            }
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(_) => return,
        }
    }
}

fn acquire_lock(paths: &Paths) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.lock_file())
        .context("open lock file")?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            anyhow::bail!(
                "another agent-chat-host is already running for {}",
                paths.home.display()
            )
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e).context("lock file"),
    }
}

fn load_env_cache(path: &std::path::Path) -> Option<std::collections::HashMap<String, String>> {
    let bytes = std::fs::read(path).ok()?;
    let map: std::collections::HashMap<String, String> = serde_json::from_slice(&bytes).ok()?;
    (!map.is_empty()).then_some(map)
}

fn save_env_cache(path: &std::path::Path, env: &std::collections::HashMap<String, String>) {
    let Ok(bytes) = serde_json::to_vec(env) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    let mut opts = File::options();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    if let Ok(mut f) = opts.open(&tmp) {
        use std::io::Write as _;
        if f.write_all(&bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}
