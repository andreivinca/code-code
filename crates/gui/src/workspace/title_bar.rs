//! The title bar: the main menu, the document tabs and the run toolbar
//! (configuration, startup, launch profile, start / stop / restart).

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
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

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.model.read();
        let has_solution = workspace.solution().is_some();
        let run_state = workspace.run_state();
        let idle = run_state == RunState::Idle;

        let weak = cx.weak_entity();
        let configs = workspace.solution().map(|s| s.configurations.clone()).unwrap_or_default();
        let current_config = workspace.configuration().to_string();
        let config_button = buttons::filled_button(Button::new("configuration"), cx)
            .label(current_config.clone())
            .small()
            .dropdown_caret(true)
            .disabled(!has_solution)
            .dropdown_menu(move |menu, _, _| {
                configs.iter().fold(menu, |menu, config| {
                    let weak = weak.clone();
                    let value = config.clone();
                    menu.item(PopupMenuItem::new(config.clone()).checked(*config == current_config).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.update_model(|w| w.set_configuration(value.clone()), window, cx));
                    }))
                })
            });

        let weak = cx.weak_entity();
        let solution = workspace.solution().cloned();
        let current = workspace.startup().cloned();
        let startup_button = buttons::filled_button(Button::new("startup"), cx)
            .label(workspace.startup_label())
            .small()
            .dropdown_caret(true)
            .disabled(!has_solution)
            .dropdown_menu(move |menu, _, _| {
                let Some(solution) = &solution else { return menu };
                let mut menu = menu.max_h(px(560.)).scrollable(true);
                for profile in &solution.launch_profiles {
                    let weak = weak.clone();
                    let value = Startup::Profile(profile.name.clone());
                    let checked = current.as_ref() == Some(&value);
                    menu = menu.item(PopupMenuItem::new(profile.name.clone()).checked(checked).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.update_model(|w| w.set_startup(value.clone()), window, cx));
                    }));
                }
                if !solution.launch_profiles.is_empty() {
                    menu = menu.separator();
                }
                let mut projects: Vec<_> = solution.startable_projects().collect();
                projects.sort_by_key(|(_, p)| p.name.to_lowercase());
                for (ix, project) in projects {
                    let weak = weak.clone();
                    let value = Startup::Project(ix);
                    let checked = current.as_ref() == Some(&value);
                    menu = menu.item(PopupMenuItem::new(project.name.clone()).checked(checked).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.update_model(|w| w.set_startup(value.clone()), window, cx));
                    }));
                }
                menu
            });

        // Launch profile (http/https) when a single project is selected.
        let profile_button = match (workspace.solution(), workspace.startup()) {
            (Some(solution), Some(Startup::Project(ix))) if solution.projects[*ix].profiles.len() > 1 => {
                let ix = *ix;
                let profiles: Vec<String> = solution.projects[ix].profiles.iter().map(|p| p.name.clone()).collect();
                let current = workspace.run_profile_for(ix).unwrap_or_default();
                let weak = cx.weak_entity();
                Some(
                    buttons::ghost_button(Button::new("run-profile"))
                        .label(current.clone())
                        .small()
                        .dropdown_caret(true)
                        .tooltip("Launch profile")
                        .dropdown_menu(move |menu, _, _| {
                            profiles.iter().fold(menu, |menu, name| {
                                let weak = weak.clone();
                                let value = name.clone();
                                menu.item(PopupMenuItem::new(name.clone()).checked(*name == current).on_click(move |_, window, cx| {
                                    let _ = weak.update(cx, |this, cx| this.update_model(|w| w.set_run_profile(ix, value.clone()), window, cx));
                                }))
                            })
                        }),
                )
            }
            _ => None,
        };

        let running = !idle;
        let paused = workspace.is_paused();
        let debugging = workspace.is_debugging();
        drop(workspace);
        let start_tooltip = if paused {
            "Continue (F5)"
        } else {
            "Start (F5)"
        };
        // What runs on the left, how it runs on the right, split by a little space.
        // Occlude the title bar's drag area: on Windows a press over it otherwise becomes a
        // window move and the buttons never get the click.
        let run_controls = h_flex()
            .gap_0p5()
            .items_center()
            .child(
                buttons::ghost_button(Button::new("start"))
                    // Color only when enabled; disabled, the button dims every icon alike.
                    .icon(Icon::new(IconName::Play).when(has_solution && (idle || paused), |i| i.text_color(rgb(theme::RUNNING))))
                    .label(match run_state {
                        RunState::Building => "Building...",
                        _ if paused => "Continue",
                        _ => "Start",
                    })
                    .small()
                    .disabled(!has_solution || !(idle || paused))
                    .tooltip(start_tooltip)
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::start_or_continue, window, cx))),
            )
            .child(
                buttons::ghost_button(Button::new("stop"))
                    .icon(Icon::new(IconName::Square).when(running, |i| i.text_color(rgb(theme::ERROR))))
                    .small()
                    .disabled(!running)
                    .tooltip("Stop (Shift+F5)")
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::stop, window, cx))),
            )
            .child(
                buttons::ghost_button(Button::new("restart"))
                    .icon(IconName::RotateCw)
                    .small()
                    .disabled(!running)
                    .tooltip("Restart (Ctrl+Shift+F5)")
                    .on_click(cx.listener(|this, _, window, cx| this.update_model(Workspace::restart, window, cx))),
            )
            .when(debugging, |el| el.child(div().w_2()).child(self.render_debug_controls(paused, cx)));
        h_flex()
            .occlude()
            .flex_none()
            .h_full()
            .items_center()
            .gap_1()
            .pl_2()
            .pr_2()
            .child(config_button)
            .child(startup_button)
            .children(profile_button)
            .child(div().w_2())
            .child(run_controls)
    }

    /// Break All and the steps, while apps run under the debugger.
    fn render_debug_controls(&self, paused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |id: &'static str, icon: gpui_kit::assets::IconName, tooltip: &'static str, step: Step| {
            buttons::ghost_button(Button::new(id))
                .icon(Icon::new(icon))
                .small()
                .disabled(!paused)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, window, cx| this.step(step, window, cx)))
        };
        h_flex()
            .gap_0p5()
            .items_center()
            .child(
                buttons::ghost_button(Button::new("break-all"))
                    .icon(IconName::Pause)
                    .small()
                    .disabled(paused)
                    .tooltip("Break All")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let _ = this.update_model(Workspace::pause_debugging, window, cx);
                    })),
            )
            .child(step("step-over", gpui_kit::assets::IconName::RedoDot, "Step Over (F10)", Step::Over))
            .child(step("step-into", gpui_kit::assets::IconName::ArrowDownToDot, "Step Into (F11)", Step::Into))
            .child(step("step-out", gpui_kit::assets::IconName::ArrowUpFromDot, "Step Out (Shift+F11)", Step::Out))
    }
}
