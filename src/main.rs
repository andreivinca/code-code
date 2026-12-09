#![cfg_attr(windows, windows_subsystem = "windows")]

//! The `code-code` command: the desktop app by default, or the engine alone as a
//! service agents drive over MCP (`code-code serve`).

use std::path::{Path, PathBuf};

use code_code_core::events::Event;
use code_code_core::plugin::{Plugins, ProjectPlugin as _};
use code_code_core::{Ide, explorer, runtime, state};
use code_code_dotnet::DotNetPlugin;
use code_code_dotnet::solution::Solution;
use code_code_nodejs::NodePlugin;

/// The kinds of project code-code knows, registered at start.
fn plugins() -> Plugins {
    Plugins::new(vec![Box::new(DotNetPlugin), Box::new(NodePlugin)])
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
        code_code_mcp::serve(&ide, port).map_err(anyhow::Error::msg)?;
        if let Err(error) = ide.update(|ide| ide.restore(open)) {
            eprintln!("{error:#}");
        }
        eprintln!("code-code serves MCP on {}; Ctrl+C stops it", code_code_mcp::local_url(port));

        let (stop, stopped) = smol::channel::bounded::<()>(1);
        ctrlc::set_handler(move || {
            let _ = stop.try_send(());
        })?;
        let events = ide.read().events().subscribe();
        let report = async {
            while let Ok(event) = events.recv().await {
                if let Event::OpenUrl(url) = event {
                    eprintln!("An app is ready at {url}");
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path_arg = |ix: usize| args.get(ix).filter(|a| !a.starts_with('-')).map(PathBuf::from);
    let result = match args.get(1).map(String::as_str) {
        Some("--dump") => dump(args.get(2).map(String::as_str).unwrap_or(".")),
        Some("--mcp-stdio") => code_code_mcp::stdio_bridge(state::AppState::load().mcp_port()),
        Some("serve") => serve(path_arg(2)),
        _ => {
            code_code_gui::run(path_arg(1), plugins());
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("{e:#}");
    }
}
