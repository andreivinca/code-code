// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf:
// crates/loftd/src/main.rs, and changed: only running the host and its bridge.

use agent_chat_core::copilot;
use agent_chat_host::{Host, HostOptions};
use anyhow::Result;
use clap::{Parser, Subcommand};
use loft_config::Paths;
use loft_harness::{Harness, McpServer};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "agent-chat-host",
    version,
    about = "Runs coding agents' threads for the chat"
)]
struct Cli {
    /// Data home (defaults to $AGENT_CHAT_HOME or ~/.agent-chat).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    /// Also log to stderr.
    #[arg(long, global = true)]
    foreground: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the host (default).
    Run,
    /// Print build info as JSON.
    Version,
    /// Carry the host's connection over stdin and stdout, starting the
    /// host if it isn't running. A client on another computer runs this
    /// over SSH to reach this one: SSH has already said who it is.
    Bridge,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(Cmd::Version) = cli.cmd {
        println!(
            "{}",
            serde_json::json!({ "build": agent_chat_host::BUILD, "protocol": loft_protocol::PROTOCOL_VERSION })
        );
        return Ok(());
    }
    let paths = Paths::new(match cli.home {
        Some(home) => home,
        None => default_home()?,
    });
    if let Some(Cmd::Bridge) = cli.cmd {
        // stdout carries the connection: log to a file only.
        paths.ensure_dirs()?;
        init_file_tracing(&paths, "bridge.log");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        return runtime.block_on(agent_chat_host::bridge::run(paths));
    }
    paths.ensure_dirs()?;
    init_tracing(&paths, cli.foreground)?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("agent-chat-host")
        .build()?;
    runtime.block_on(run(paths))
}

/// `$AGENT_CHAT_HOME`, else `~/.agent-chat`: never Agentloft's own home, so
/// the two never share a store or a socket.
fn default_home() -> Result<PathBuf> {
    if let Some(home) = std::env::var_os("AGENT_CHAT_HOME") {
        return Ok(PathBuf::from(home));
    }
    let home = std::env::home_dir().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    Ok(home.join(".agent-chat"))
}

/// code-code's MCP server, for agents to work in the IDE: `code-code --mcp-stdio` of
/// the code-code installed beside the host, which each thread's agent starts with
/// `--thread <id>`; `None` when there is none.
fn code_code_server() -> Option<McpServer> {
    let exe = std::env::current_exe().ok()?;
    let code_code = exe.parent()?.join(format!("code-code{}", std::env::consts::EXE_SUFFIX));
    code_code.is_file().then(|| McpServer {
        name: "code-code".into(),
        command: code_code.to_string_lossy().into_owned(),
        args: vec!["--mcp-stdio".into()],
    })
}

async fn run(paths: Paths) -> Result<()> {
    let mut harnesses: Vec<Arc<dyn Harness>> = vec![
        Arc::new(loft_harness_claude::ClaudeHarness),
        Arc::new(loft_harness_codex::CodexHarness),
        Arc::new(agent_chat_harness_acp::AcpHarness::opencode()),
        Arc::new(agent_chat_harness_acp::AcpHarness::antigravity()),
        Arc::new(agent_chat_harness_acp::AcpHarness::kiro()),
        Arc::new(agent_chat_harness_acp::AcpHarness::new(
            copilot::ID,
            "GitHub Copilot",
            copilot::BINARY,
            copilot::ACP_ARGS.iter().map(|arg| (*arg).to_owned()).collect(),
        )),
        Arc::new(loft_harness::fake::FakeHarness),
    ];
    if let Ok(cfg) = loft_config::Config::load(&paths) {
        for custom in cfg.harness.acp {
            let id = custom.id.trim().to_owned();
            let cmd = custom.command.trim().to_owned();
            if id.is_empty() || cmd.is_empty() || harnesses.iter().any(|h| h.id().as_str() == id) {
                continue;
            }
            let name = if custom.name.trim().is_empty() {
                id.clone()
            } else {
                custom.name.trim().to_owned()
            };
            tracing::info!(%id, %name, %cmd, "registering custom ACP harness");
            harnesses.push(Arc::new(agent_chat_harness_acp::AcpHarness::new(
                id,
                name,
                cmd,
                custom.args,
            )));
        }
    }
    // A host updated meanwhile may start while the old one is still
    // shutting down; give it a moment to let go of the home.
    agent_chat_host::wait_for_lock(&paths, std::time::Duration::from_secs(15)).await;
    let host = match Host::start(HostOptions {
        paths,
        harnesses,
        capture_login_env: true,
        mcp_servers: code_code_server().into_iter().collect(),
    })
    .await
    {
        Ok(h) => h,
        Err(err) => {
            tracing::error!("{err:#}");
            eprintln!("agent-chat-host: {err:#}");
            std::process::exit(2);
        }
    };

    let terminated = terminated()?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => tracing::info!("SIGINT"),
        what = terminated => tracing::info!("{what}"),
        _ = host.wait_for_shutdown_request() => {}
    }
    host.shutdown().await;
    Ok(())
}

/// Resolves when the system asks the host to stop: SIGTERM, or on
/// Windows the console closing or the user signing out / shutting down.
#[cfg(unix)]
fn terminated() -> std::io::Result<impl std::future::Future<Output = &'static str>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut sigterm = signal(SignalKind::terminate())?;
    Ok(async move {
        sigterm.recv().await;
        "SIGTERM"
    })
}

#[cfg(windows)]
fn terminated() -> std::io::Result<impl std::future::Future<Output = &'static str>> {
    use tokio::signal::windows::{ctrl_close, ctrl_logoff, ctrl_shutdown};
    let (mut close, mut logoff, mut shutdown) = (ctrl_close()?, ctrl_logoff()?, ctrl_shutdown()?);
    Ok(async move {
        tokio::select! {
            _ = close.recv() => "console closed",
            _ = logoff.recv() => "signing out",
            _ = shutdown.recv() => "shutting down",
        }
    })
}

fn init_file_tracing(paths: &Paths, file: &str) {
    use tracing_subscriber::{EnvFilter, fmt};
    let filter =
        EnvFilter::try_from_env("AGENT_CHAT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = std::fs::create_dir_all(paths.logs_dir());
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.logs_dir().join(file))
    {
        fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
            .init();
    }
}

fn init_tracing(paths: &Paths, foreground: bool) -> Result<()> {
    use tracing_subscriber::{EnvFilter, fmt, prelude::*};
    let filter =
        EnvFilter::try_from_env("AGENT_CHAT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths.logs_dir().join("agent-chat-host.log"))?;
    let file_layer = fmt::layer()
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file));
    let stderr_layer = foreground.then(|| fmt::layer().with_writer(std::io::stderr));
    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .init();
    Ok(())
}
