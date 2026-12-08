use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::*;

mod branch_picker;
mod changes;
mod document;
mod explorer;
mod git;
mod icons;
mod mcp;
mod quick_open;
mod runner;
mod search;
mod shell;
mod solution;
mod state;
mod tabs;
mod terminal;
mod workspace;

/// `code-code --dump <solution>` prints what the parser sees (a quick diagnostic).
fn dump(path: &str) -> anyhow::Result<()> {
    let s = solution::Solution::open(std::path::Path::new(path))?;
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

/// Visual Studio dark palette and density.
fn apply_vs_theme(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    theme.font_size = px(13.);
    theme.mono_font_size = px(13.);
    if cfg!(windows) {
        theme.mono_font_family = "Cascadia Mono".into();
    }
    // The editor paints its own background (by default a darker input color); match the
    // app's, so the active document tab runs into the editor seamlessly.
    let mut highlight = (*theme.highlight_theme).clone();
    highlight.style.editor_background = Some(c(0x1e1e1e));
    theme.highlight_theme = std::sync::Arc::new(highlight);
    let colors = &mut theme.colors;
    colors.background = c(0x1e1e1e);
    colors.foreground = c(0xdcdcdc);
    // A lighter strip with no bottom line, so the active tab joins the editor below.
    colors.title_bar = c(0x2b2b2e);
    // The bar's bottom border takes the content color, so no line runs under the active tab.
    colors.title_bar_border = c(0x1e1e1e);
    colors.sidebar = c(0x1f1f1f);
    colors.sidebar_foreground = c(0xdcdcdc);
    colors.border = c(0x3f3f46);
    colors.list = c(0x1f1f1f);
    colors.list_hover = c(0x2a2d2e);
    colors.list_active = c(0x37373d);
    colors.list_active_border = c(0x8f7fe5);
    colors.tab_bar = c(0x1f1f1f);
    colors.tab = c(0x1f1f1f);
    colors.tab_active = c(0x1e1e1e);
    colors.tab_foreground = c(0xb4b4b4);
    colors.tab_active_foreground = c(0xffffff);
    colors.popover = c(0x252526);
    colors.input = c(0x3f3f46);
    colors.muted_foreground = c(0x9d9d9d);
    colors.secondary = c(0x2d2d30);
    colors.secondary_hover = c(0x3e3e40);
    colors.primary = c(0x8f7fe5);
    colors.primary_hover = c(0xa193ec);
    colors.primary_active = c(0x7a6ad6);
    colors.primary_foreground = c(0xffffff);
    colors.status_bar = c(0x1f1f1f);
    colors.selection = c(0x264f78);
    colors.caret = c(0xdcdcdc);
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
        .with_assets(icons::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            apply_vs_theme(cx);
            workspace::bind_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1400.), px(900.)), cx)),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| shell::Shell::new(open, window, cx)))
                .detach_and_log_err(cx);
        });
}
