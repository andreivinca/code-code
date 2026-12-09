#![cfg_attr(windows, windows_subsystem = "windows")]

use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::*;

mod debugger;
mod document;
mod dotnet;
mod explorer;
mod framing;
mod git;
mod language_server;
mod mcp;
mod panels;
mod paths;
mod process;
mod project;
mod shell;
mod state;
mod terminal;
mod theme;
mod ui;
mod workspace;

/// `code-code --dump <solution>` prints what the parser sees (a quick diagnostic).
fn dump(path: &str) -> anyhow::Result<()> {
    let s = dotnet::Solution::open(std::path::Path::new(path))?;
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
    let root = explorer::scan(&s);
    fn count(n: &explorer::Node) -> usize {
        1 + n.children.iter().map(count).sum::<usize>()
    }
    println!("  explorer items: {}", count(&root));
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--dump") {
        if let Err(e) = dump(args.get(2).map(String::as_str).unwrap_or(".")) {
            eprintln!("{e:#}");
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("--mcp-stdio") {
        if let Err(e) = mcp::stdio_bridge(state::AppState::load().mcp_port()) {
            eprintln!("{e:#}");
        }
        return;
    }
    let open = args.get(1).filter(|a| !a.starts_with('-')).map(std::path::PathBuf::from);

    gpui_kit::application()
        .with_assets(ui::icons::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            theme::apply(cx);
            workspace::bind_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1400.), px(900.)), cx)),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| shell::Shell::new(open, window, cx)))
                .detach_and_log_err(cx);
        });
}
