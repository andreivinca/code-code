#![cfg_attr(windows, windows_subsystem = "windows")]

//! The `code-code` command: the desktop app by default, or the engine alone as a
//! service agents drive over MCP (`code-code serve`). Either one serves its
//! projects to the code-codes of other machines, which reach it through `ssh` and
//! the remote plugin's relay (`--remote-stdio`, run by `ssh`, never by a person).
//! `ssh` also runs it as its askpass helper, to ask for a password in the window.
//! `code-code update` installs the latest release, as the status bar's update does.

use std::path::{Path, PathBuf};

use code_code_core::events::Event;
use code_code_core::plugin::{Plugins, ProjectPlugin};
use code_code_core::{Ide, explorer, runtime, state, update};
use code_code_dotnet::DotNetPlugin;
use code_code_dotnet::solution::Solution;
use code_code_go::GoPlugin;
use code_code_nodejs::NodePlugin;
use code_code_remote::RemoteCodeCodePlugin;
use code_code_rust::RustPlugin;

/// The kinds of project code-code knows, and of remote project, registered at start.
fn plugins() -> Plugins {
    let mut projects: Vec<Box<dyn ProjectPlugin>> = vec![Box::new(DotNetPlugin), Box::new(NodePlugin), Box::new(GoPlugin), Box::new(RustPlugin)];
    projects.extend(optional_plugins());
    Plugins::new(projects, vec![Box::new(RemoteCodeCodePlugin::default())])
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
fn dump(path: &str) -> anyhow::Result<()> {
    let s = Solution::open(Path::new(path))?;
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
    let root = (DotNetPlugin.open(Path::new(path))?.scanner())().root;
    fn count(n: &explorer::Node) -> usize {
        1 + n.children.iter().map(count).sum::<usize>()
    }
    println!("  explorer items: {}", count(&root));
    Ok(())
}

/// `code-code serve [path]`: the engine with no window, driven over MCP until Ctrl+C.
/// It opens the same projects the desktop app would, and saves them the same way.
fn serve(open: Option<PathBuf>) -> anyhow::Result<()> {
    runtime::block_on(async move {
        let ide = Ide::new(plugins());
        let port = ide.read().state().borrow().mcp_port();
        code_code_mcp::serve(&ide, port, None).map_err(anyhow::Error::msg)?;
        if let Err(error) = Ide::serve_remotes(&ide, code_code_mcp::agent_tools(&ide)) {
            eprintln!("Other machines cannot reach this code-code's projects: {error:#}");
        }
        let events = ide.read().events().subscribe();
        if let Err(error) = ide.update(|ide| ide.restore(open)) {
            eprintln!("{error:#}");
        }
        eprintln!("code-code serves MCP on {}; Ctrl+C stops it", code_code_mcp::local_url(port));

        let (stop, stopped) = smol::channel::bounded::<()>(1);
        ctrlc::set_handler(move || {
            let _ = stop.try_send(());
        })?;
        let report = async {
            while let Ok(event) = events.recv().await {
                match event {
                    Event::OpenUrl(url) => eprintln!("An app is ready at {url}"),
                    Event::Error { title, message, .. } => eprintln!("{title}: {message}"),
                    Event::Ask(question) => {
                        eprintln!("{} asks \"{}\", which needs a window to answer", question.title, question.prompt.trim());
                        question.answer(None);
                    }
                    _ => {}
                }
            }
        };
        smol::future::or(async {
            let _ = stopped.recv().await;
        }, report)
        .await;
        ide.update(Ide::shutdown);
        Ok(())
    })
}

/// `code-code update`: download the latest release when it is newer than this code-code
/// and start its installer, which replaces this code-code once this command has ended.
/// Where there is no installer, it says where the release is.
fn update() -> anyhow::Result<()> {
    attach_console();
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
    update::start_installer(&installer, false)?;
    println!("The installer of code-code {} is running", release.tag);
    Ok(())
}

/// Print to the terminal that ran this command. code-code.exe is a windowed program, so
/// Windows gives it no console of its own.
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

/// The port the app serves MCP on, as its settings have it; the usual one when the
/// settings cannot be read.
fn mcp_port() -> u16 {
    state::AppState::load().unwrap_or_else(|_| state::AppState::first()).mcp_port()
}

/// The value after option `name` in `args`, if it is there.
fn option_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == name)?;
    args.get(at + 1).map(String::as_str)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if code_code_remote::askpass_requested() {
        std::process::exit(code_code_remote::askpass(args.get(1).map_or("", String::as_str)));
    }
    let path_arg = |ix: usize| args.get(ix).filter(|a| !a.starts_with('-')).map(PathBuf::from);
    let result = match args.get(1).map(String::as_str) {
        Some("--dump") => dump(args.get(2).map(String::as_str).unwrap_or(".")),
        Some("--mcp-stdio") => code_code_mcp::stdio_bridge(mcp_port(), option_value(&args, "--thread")),
        Some("context") => code_code_mcp::print_context(mcp_port(), args.get(2).map(String::as_str)),
        Some("hook") => match args.get(2).map(String::as_str) {
            Some("post-edit") => code_code_mcp::post_edit_hook(mcp_port()),
            _ => Err(anyhow::anyhow!("Usage: code-code hook post-edit")),
        },
        Some(code_code_remote::RELAY_ARG) => code_code_remote::attach_stdio(),
        Some("serve") => serve(path_arg(2)),
        Some("update") => update(),
        _ => {
            code_code_gui::run(path_arg(1), plugins());
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
