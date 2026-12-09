//! The title bar: the main menu, the document tabs and the run toolbar (one
//! chip for the startup, launch profile and configuration; Run and Debug, and
//! while something runs, stepping, Restart and Stop).

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::workspace::{RunState, Startup, Step, Workspace};

use super::WorkspaceView;
use super::actions::*;
use crate::theme;
use crate::ui::buttons;

impl WorkspaceView {
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mcp_url = code_code_mcp::local_url(self.mcp_port);
        // The left part is the top of the left column: as wide as the Projects panel and
        // in its color, so the column runs from the top of the window to the bottom.
        // On macOS it leaves room for the traffic lights.
        let left_width = self.projects_panel.read(cx).width();
        let border = cx.theme().border;
        // No bottom border: the left part joins the panel below, the active tab the editor.
        TitleBar::new().pl_0().border_b_0().child(
            h_flex()
                .w_0()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .child(
                    h_flex()
                        .w(left_width)
                        .h_full()
                        .flex_none()
                        .px_2()
                        .when(cfg!(target_os = "macos"), |el| el.pl(px(80.)))
                        .gap_1()
                        .bg(theme::left_column_overlay(cx.theme().sidebar, cx.theme().title_bar))
                        // Continues the Projects panel's divider up to the top edge.
                        .border_r_1()
                        .border_color(border)
                        .child(
                    div().occlude().child(buttons::ghost_button(Button::new("main-menu"))
                        .icon(IconName::Menu)
                        .small()
                        .tooltip("Menu")
                        .dropdown_menu(move |menu, window, cx| {
                            let mcp_url = mcp_url.clone();
                            menu.submenu("File", window, cx, move |menu, _, _| {
                                let mcp_url = mcp_url.clone();
                                menu.menu("Open Solution...", Box::new(OpenSolution))
                                    .menu("Open File...", Box::new(OpenFile))
                                    .menu("Go to File...", Box::new(GoToFile))
                                    .menu("Find in Files...", Box::new(FindInFiles))
                                    .menu("Next Search Result", Box::new(NextSearchResult))
                                    .menu("Previous Search Result", Box::new(PreviousSearchResult))
                                    .separator()
                                    .menu("Save", Box::new(Save))
                                    .menu("Save All", Box::new(SaveAll))
                                    .separator()
                                    .menu("Close Solution", Box::new(CloseSolution))
                                    .separator()
                                    .item(PopupMenuItem::new("Copy MCP Server URL").on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(mcp_url.clone()));
                                    }))
                            })
                            .submenu("View", window, cx, |menu, _, _| {
                                menu.menu("Terminal", Box::new(ToggleTerminal))
                                    .menu("New Terminal", Box::new(NewTerminal))
                                    .menu("Sync with Active Document", Box::new(RevealInExplorer))
                                    .separator()
                                    .menu("Solution Explorer", Box::new(ShowExplorer))
                                    .menu("Search", Box::new(FindInFiles))
                                    .menu("Changes", Box::new(ShowChanges))
                            })
                            .submenu("Build", window, cx, |menu, _, _| {
                                menu.menu("Build Solution", Box::new(BuildSolution))
                                    .menu("Rebuild Solution", Box::new(RebuildSolution))
                                    .menu("Build Startup Projects", Box::new(BuildStartup))
                            })
                            .submenu("Debug", window, cx, |menu, _, _| {
                                menu.menu("Start / Continue", Box::new(Start))
                                    .menu("Start Without Debugging", Box::new(StartWithoutDebugging))
                                    .menu("Stop", Box::new(Stop))
                                    .menu("Restart", Box::new(Restart))
                                    .separator()
                                    .menu("Break All", Box::new(BreakAll))
                                    .menu("Step Over", Box::new(StepOver))
                                    .menu("Step Into", Box::new(StepInto))
                                    .menu("Step Out", Box::new(StepOut))
                                    .separator()
                                    .menu("Toggle Breakpoint", Box::new(ToggleBreakpoint))
                            })
                        })),
                        )
                        .child(div().px_1().font_weight(FontWeight::NORMAL).text_color(rgb(0xffffff)).child("code-code")),
                )
                .child(div().flex_1().min_w_0().h_full().overflow_hidden().children(self.render_doc_tabs(cx)))
                .child(self.render_toolbar(cx)),
        )
    }

    /// The run toolbar of a .NET project: what runs and how in one chip, then the
    /// buttons for what can be done now. Folder projects have none.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Occlude the title bar's drag area: on Windows a press over it otherwise becomes a
        // window move and the buttons never get the click.
        let toolbar = h_flex().occlude().flex_none().h_full().items_center().gap_1().px_2();
        let workspace = self.model.read();
        let Some(target) = self.render_run_target(&workspace, cx) else {
            return toolbar;
        };
        let run_state = workspace.run_state();
        let (debugging, paused) = (workspace.is_debugging(), workspace.is_paused());
        drop(workspace);
        let actions = match run_state {
            RunState::Idle if !debugging => self.render_start_buttons(cx).into_any_element(),
            _ => self.render_run_controls(run_state, debugging, paused, cx).into_any_element(),
        };
        toolbar.child(target).child(div().w_1()).child(actions)
    }

    /// The chip saying what runs (the startup) and how (launch profile, configuration);
    /// its menu chooses all three.
    fn render_run_target(&self, workspace: &Workspace, cx: &mut Context<Self>) -> Option<AnyElement> {
        let solution = workspace.solution()?.clone();
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let startup = workspace.startup().cloned();
        let configuration = workspace.configuration().to_string();
        // Launch profile (http/https) when a single project with several is selected.
        let launch = match &startup {
            Some(Startup::Project(ix)) if solution.projects[*ix].profiles.len() > 1 => {
                let profiles: Vec<String> = solution.projects[*ix].profiles.iter().map(|p| p.name.clone()).collect();
                Some((*ix, profiles, workspace.run_profile_for(*ix).unwrap_or_default()))
            }
            _ => None,
        };
        let how = match &launch {
            Some((_, _, profile)) => format!("{profile} · {configuration}"),
            None => configuration.clone(),
        };
        let weak = cx.weak_entity();
        let chip = buttons::filled_button(Button::new("run-target"), cx)
            .icon(Icon::new(IconName::Frame).text_color(rgb(theme::ACCENT)))
            .label(workspace.startup_label())
            .child(div().pl_1p5().border_l_1().border_color(border).text_color(muted).child(how))
            .small()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.max_h(px(560.)).scrollable(true).label("Startup");
                for profile in &solution.launch_profiles {
                    let value = Startup::Profile(profile.name.clone());
                    let checked = startup.as_ref() == Some(&value);
                    menu = choice(menu, &profile.name, checked, &weak, move |w| w.set_startup(value.clone()));
                }
                if !solution.launch_profiles.is_empty() {
                    menu = menu.separator();
                }
                let mut projects: Vec<_> = solution.startable_projects().collect();
                projects.sort_by_key(|(_, p)| p.name.to_lowercase());
                for (ix, project) in projects {
                    let value = Startup::Project(ix);
                    let checked = startup.as_ref() == Some(&value);
                    menu = choice(menu, &project.name, checked, &weak, move |w| w.set_startup(value.clone()));
                }
                if let Some((ix, profiles, current)) = &launch {
                    menu = menu.separator().label("Launch profile");
                    for profile in profiles {
                        let (ix, value) = (*ix, profile.clone());
                        menu = choice(menu, profile, profile == current, &weak, move |w| w.set_run_profile(ix, value.clone()));
                    }
                }
                menu = menu.separator().label("Configuration");
                for config in &solution.configurations {
                    let value = config.clone();
                    menu = choice(menu, config, *config == configuration, &weak, move |w| w.set_configuration(value.clone()));
                }
                menu
            });
        Some(chip.into_any_element())
    }

    /// Run (Ctrl+F5) and Debug (F5), while nothing runs.
    fn render_start_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_0p5()
            .child(
                buttons::icon_button("run", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Start Without Debugging (Ctrl+F5)").on_click(
                    cx.listener(|this, _, window, cx| {
                        let _ = this.update_model(|w| w.start(false), window, cx);
                    }),
                ),
            )
            .child(
                buttons::icon_button("debug", Icon::new(gpui_kit::assets::IconName::Bug).text_color(rgb(theme::RUNNING)), "Start Debugging (F5)")
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::start_or_continue, window, cx))),
            )
    }

    /// While something builds or runs: stepping under the debugger, then Restart and Stop.
    fn render_run_controls(&self, run_state: RunState, debugging: bool, paused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        h_flex()
            .gap_0p5()
            .items_center()
            .when(debugging, |el| el.child(self.render_debug_controls(paused, cx)).child(div().mx_1().w_px().h(px(16.)).bg(border)))
            .when(run_state == RunState::Building, |el| el.child(div().px_1().text_sm().text_color(rgb(theme::BUSY)).child("Building…")))
            .child(
                buttons::icon_button("restart", IconName::RotateCw, "Restart (Ctrl+Shift+F5)")
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::restart, window, cx))),
            )
            .child(
                buttons::icon_button("stop", Icon::new(IconName::Square).text_color(rgb(theme::ERROR)), "Stop (Shift+F5)")
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::stop, window, cx))),
            )
    }

    /// Break All, or Continue while paused, and the steps, while apps run under the debugger.
    fn render_debug_controls(&self, paused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |id: &'static str, icon: gpui_kit::assets::IconName, tooltip: &'static str, step: Step| {
            buttons::icon_button(id, icon, tooltip)
                .disabled(!paused)
                .on_click(cx.listener(move |this, _, window, cx| this.step(step, window, cx)))
        };
        let pause_or_continue = if paused {
            buttons::icon_button("continue", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Continue (F5)")
                .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::start_or_continue, window, cx)))
        } else {
            buttons::icon_button("break-all", IconName::Pause, "Break All").on_click(cx.listener(|this, _, window, cx| {
                let _ = this.update_model(Workspace::pause_debugging, window, cx);
            }))
        };
        h_flex()
            .gap_0p5()
            .items_center()
            .child(pause_or_continue)
            .child(step("step-over", gpui_kit::assets::IconName::RedoDot, "Step Over (F10)", Step::Over))
            .child(step("step-into", gpui_kit::assets::IconName::ArrowDownToDot, "Step Into (F11)", Step::Into))
            .child(step("step-out", gpui_kit::assets::IconName::ArrowUpFromDot, "Step Out (Shift+F11)", Step::Out))
    }
}


/// A checkable entry of the run target menu; choosing it changes the workspace with `choose`.
fn choice(menu: PopupMenu, label: &str, checked: bool, weak: &WeakEntity<WorkspaceView>, choose: impl Fn(&mut Workspace) + 'static) -> PopupMenu {
    let weak = weak.clone();
    menu.item(PopupMenuItem::new(label.to_string()).checked(checked).on_click(move |_, window, cx| {
        let _ = weak.update(cx, |this, cx| this.update_model(|w| choose(w), window, cx));
    }))
}
