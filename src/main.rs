#![cfg_attr(windows, windows_subsystem = "windows")]

//! The `code-code` command ([`command_line`]): the desktop app, the same in a terminal
//! (`code-code tui`), or the engine alone as a service agents drive over MCP
//! (`code-code serve`). Each one serves its
//! projects to the code-codes of other machines, which reach it through `ssh` and
//! the remote plugin's relay (`--remote-stdio`, run by `ssh`, never by a person).
//! `ssh` also runs it as its askpass helper, to ask for a password in the window.
//! `code-code update` installs the latest release, as the status bar's update does.

mod command_line;
mod service;

use std::path::{Path, PathBuf};

use clap::Parser as _;
use code_code_core::core_seat::CoreAddress;
use code_code_core::identity::own_identity;
use code_code_core::plugin::remote::Caller;
use code_code_core::plugin::{Plugins, ProjectPlugin};
use code_code_core::{explorer, state, update};
use code_code_dotnet::DotNetPlugin;
use code_code_dotnet::solution::Solution;
use code_code_go::GoPlugin;
use code_code_nodejs::NodePlugin;
use code_code_remote::{RemoteCodeCodePlugin, Running};
use code_code_rust::RustPlugin;

use command_line::{CommandLine, Request, TerminalUse};

/// The kinds of project code-code knows, and of remote project, registered at start.
fn plugins() -> Plugins {
    let mut projects: Vec<Box<dyn ProjectPlugin>> = vec![Box::new(DotNetPlugin), Box::new(NodePlugin), Box::new(GoPlugin), Box::new(RustPlugin)];
    projects.extend(optional_plugins());
    Plugins::new(projects, vec![Box::new(RemoteCodeCodePlugin::of(own_caller()))])
}

/// This code-code, as it says it is to the machines it connects to. Without an identity of its
/// own, its computer's name tells it from others.
fn own_caller() -> Caller {
    Caller::this(own_identity().inspect_err(|error| eprintln!("{error:#}")).ok())
}

/// The plugins of the optional features this build has: SQL servers with `sql`.
#[cfg(feature = "sql")]
fn optional_plugins() -> Vec<Box<dyn ProjectPlugin>> {
    vec![Box::new(code_code_sql_plugin::SqlPlugin)]
}

/// The plugins of the optional features this build has: none.
#[cfg(not(feature = "sql"))]
fn optional_plugins() -> Vec<Box<dyn ProjectPlugin>> {
    Vec::new()
}

/// `code-code --dump <solution>` prints what the .NET plugin's parser sees (a quick diagnostic).
fn dump(path: &Path) -> anyhow::Result<()> {
    let s = Solution::open(path)?;
    println!("Solution '{}' ({} projects) configs={:?}", s.name, s.projects.len(), s.configurations);
    for lp in &s.launch_profiles {
        let names: Vec<_> = lp
            .projects
            .iter()
            .map(|p| s.project_by_path(p).map(|i| s.projects[i].name.clone()).unwrap_or_else(|| format!("?{}", p.display())))
            .collect();
        println!("  profile {}: {}", lp.name, names.join(", "));
    }
    for (_, p) in s.startable_projects() {
        let profiles: Vec<_> = p.profiles.iter().map(|r| r.name.as_str()).collect();
        println!("  startable {} [{}] active={:?} test={}", p.name, profiles.join(","), p.active_profile, p.is_test);
    }
    let root = (DotNetPlugin.open(path)?.scanner())().root;
    fn count(n: &explorer::Node) -> usize {
        1 + n.children.iter().map(count).sum::<usize>()
    }
    println!("  explorer items: {}", count(&root));
    Ok(())
}

/// `code-code update`: download the latest release when it is newer than this code-code
/// and start its installer, ending the one that runs here; it replaces this code-code once this command has ended.
/// Where there is no installer, it says where the release is.
fn update() -> anyhow::Result<()> {
    let Some(release) = update::newer_release()? else {
        println!("code-code {} is up to date", update::CURRENT);
        return Ok(());
    };
    if !update::CAN_INSTALL {
        println!("code-code {} is out (this is {}): {}", release.tag, update::CURRENT, release.url);
        return Ok(());
    }
    println!("Downloading code-code {}...", release.tag);
    let installer = update::download_installer(&release)?;
    if let Some(running) = Running::find()? {
        running.stop(false)?;
    }
    update::start_installer(&installer, false)?;
    println!("The installer of code-code {} is running", release.tag);
    Ok(())
}

/// Work in the terminal that ran this command. code-code.exe is a windowed program, so
/// Windows gives it no console of its own. A shell waits for it only when it was asked for
/// code-code.com (`console.rs`).
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole takes no pointers; when there is no parent console it fails and nothing changes.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}

/// The port the code-code running here serves MCP on, as it says; as the settings have it
/// when none runs, and the usual one when they cannot be read.
fn mcp_port() -> u16 {
    if let Some(core) = CoreAddress::read() {
        return core.mcp_port;
    }
    state::AppState::load().unwrap_or_else(|_| state::AppState::first()).mcp_port()
}

/// Open the desktop app, showing `open`.
#[cfg(feature = "desktop")]
fn desktop(open: Option<PathBuf>) -> anyhow::Result<()> {
    code_code_gui::run(open, plugins())
}

/// The headless install has no desktop app.
#[cfg(not(feature = "desktop"))]
fn desktop(_open: Option<PathBuf>) -> anyhow::Result<()> {
    anyhow::bail!("This is the headless install of code-code, without the desktop app: run `code-code tui`, or install the full one")
}

/// Do what the command line asks.
fn run(request: Request) -> anyhow::Result<()> {
    match request {
        Request::Desktop(open) => desktop(open),
        Request::Tui(open) => code_code_tui::run(open, plugins()),
        Request::Serve { open, for_ui } => service::serve(open, for_ui, plugins()),
        Request::Status => service::status(mcp_port()),
        Request::Stop { discard } => service::stop(discard),
        Request::Update => update(),
        Request::Context(project) => code_code_mcp::print_context(mcp_port(), project.as_deref()),
        Request::PostEditHook => code_code_mcp::post_edit_hook(mcp_port()),
        Request::McpStdio { thread } => code_code_mcp::stdio_bridge(mcp_port, thread.as_deref()),
        Request::RemoteStdio => code_code_remote::attach_stdio(),
        Request::Dump(path) => dump(&path),
    }
}

fn main() {
    if code_code_remote::askpass_requested() {
        std::process::exit(code_code_remote::askpass(&std::env::args().nth(1).unwrap_or_default()));
    }
    let line = CommandLine::try_parse().unwrap_or_else(|said| {
        attach_console();
        said.exit()
    });
    let request = line.request();
    if request.as_ref().map_or(true, |request| request.terminal_use() == TerminalUse::Shows) {
        attach_console();
    }
    if let Err(e) = request.and_then(run) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
