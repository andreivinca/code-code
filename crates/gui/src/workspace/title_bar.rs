//! The title bar: the main menu, the switch for all active project threads
//! (which chooses the workspace below as well), the document tabs and the run toolbar
//! (one chip for the project plugin's run menu, such as the startup, launch profile and
//! configuration; Run and Debug, and while something runs, stepping, Restart and Stop).
//!
//! The toolbar keeps its buttons in the window: when it does not fit beside the
//! tabs, its chip shrinks to its icon, the menu still under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::plugin::{RunChoice, RunMenu, make};
use crate::ui::palette::{PaletteDelegate, PaletteRow};
use gpui_kit::component::command::CommandItem;
use code_code_core::workspace::{Command, RunState, Step};

use super::{ColumnWidth, WorkspaceView};
use super::actions::*;
use crate::theme;
use crate::updates;
use crate::ui::buttons;

/// The room the first part of the title bar leaves for the window's traffic lights on macOS.
const TRAFFIC_LIGHTS: Pixels = px(80.);

impl WorkspaceView {
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // The left column has one part at the top, as wide as it is, so it runs from the
        // top of the window to the bottom. The main menu and the thread switch are in it;
        // with every panel of the column hidden, the menu before the document tabs and the
        // switch before the run toolbar.
        let menu = self.render_main_menu(cx);
        let switch = self.render_title_switch(cx);
        let column_width = self.column_width(self.panels.widths(cx));
        let (column, menu, switch) = match column_width {
            Some(width) => (Some(self.render_left_part(width, menu, switch)), None, None),
            None => (None, Some(menu), switch),
        };
        let doc_tabs = (self.notice.is_none() && self.editor_area_visible()).then(|| self.render_doc_tabs(cx)).flatten();
        let rest = self
            .size_beside_column(column_width, h_flex())
            .relative()
            .h_full()
            .items_center()
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().children(doc_tabs))
            .children(switch.map(|switch| switch.flex_shrink_0().px_2()))
            .children(self.notice.is_none().then(|| self.render_toolbar(cx)))
            .child(self.toolbar_fit.measure(|fit| &fit.rest));
        // No bottom border: the left part joins the panels below, the active tab the editor.
        TitleBar::new().pl_0().border_b_0().child(
            h_flex()
                // Laid over the bar rather than in it: the bar grows to hold all its content,
                // so in it, tabs that don't fit would push the toolbar and the window's buttons
                // out of the window.
                .absolute()
                .inset_0()
                .items_center()
                // Never over the window's buttons, after it.
                .overflow_hidden()
                .child(self.toolbar_fit.measure(|fit| &fit.bar))
                .children(column)
                .children(menu.map(|menu| {
                    h_flex().h_full().flex_none().px_2().when(cfg!(target_os = "macos"), |el| el.pl(TRAFFIC_LIGHTS)).child(menu)
                }))
                .child(rest),
        )
    }

    /// The part of the title bar above the left column, as wide as it, holding the main
    /// menu, leaving room for the traffic lights on macOS, and the thread switch at its
    /// right end.
    fn render_left_part(&self, width: ColumnWidth, menu: AnyElement, switch: Option<Div>) -> Div {
        width
            .apply(h_flex())
            .h_full()
            .px_2()
            .gap_2()
            .when(cfg!(target_os = "macos"), |el| el.pl(TRAFFIC_LIGHTS))
            .child(div().flex_none().child(menu))
            .child(div().flex_1())
            .children(switch)
    }

    /// Keep the count beside the thread buttons in both title bar layouts.
    fn render_title_switch(&self, cx: &mut Context<Self>) -> Option<Div> {
        let agents = self.panels.projects.read(cx).working_agents(cx);
        let switch = self.panels.projects.update(cx, |panel, cx| panel.title_switch(cx));
        if agents == 0 && switch.is_none() {
            return None;
        }
        Some(h_flex().occlude().min_w_0().gap_2()
            .children((agents > 0).then(|| {
                h_flex()
                    .id("working-agents")
                    .test_support()
                    .flex_none()
                    .gap_1()
                    .text_sm()
                    .text_color(rgb(theme::BADGE_TEXT))
                    .child(Icon::new(gpui_kit::assets::IconName::Bot).xsmall())
                    .child(agents.to_string())
            }))
            .children(switch))
    }

    /// The main menu and app name.
    fn render_main_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mcp_url = code_code_mcp::local_url(self.mcp_port());
        let open_commands = self.open_commands.clone();
        let remote_commands = self.remote_commands.clone();
        let weak = cx.weak_entity();
        // What the project is called in the menus (Close Solution), and its explorer.
        let noun = self.model.read().project_info().map_or_else(|| SharedString::from("Project"), |project| SharedString::from(project.noun.clone()));
        let explorer_title = SharedString::from(self.explorer_title());
        let has_terminals = self.model.read().has_terminals();
        h_flex()
            .h_full()
            .items_center()
            .gap_1()
            .child(div().occlude().child(buttons::ghost_button(Button::new("main-menu"), cx)
                        .icon(IconName::Menu)
                        .small()
                        .tooltip("Menu")
                        .dropdown_menu(move |menu, window, cx| {
                            let (mcp_url, open_commands, weak) = (mcp_url.clone(), open_commands.clone(), weak.clone());
                            let remote_commands = remote_commands.clone();
                            let (file_noun, build_noun, explorer_title) = (noun.clone(), noun.clone(), explorer_title.clone());
                            menu.submenu("File", window, cx, move |mut menu, _, _| {
                                let mcp_url = mcp_url.clone();
                                for (ix, opening) in open_commands.iter().enumerate() {
                                    let label = opening.label().to_string();
                                    // The first one has the key (Ctrl+Shift+O); the menu shows it.
                                    menu = match ix {
                                        0 => menu.menu(label, Box::new(OpenProjectFile)),
                                        _ => {
                                            let (weak, opening) = (weak.clone(), opening.clone());
                                            menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                                let _ = weak.update(cx, |this, cx| this.prompt_open_project_file(&opening, window, cx));
                                            }))
                                        }
                                    };
                                }
                                for remote in remote_commands.iter() {
                                    let weak = weak.clone();
                                    let kind = remote.kind;
                                    menu = menu.item(PopupMenuItem::new(remote.label).on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| this.start_remote_flow(kind, cx));
                                    }));
                                }
                                menu.menu("Open File...", Box::new(OpenFile))
                                    .menu("Go to File...", Box::new(GoToFile))
                                    .menu("Find in Files...", Box::new(FindInFiles))
                                    .menu("Next Search Result", Box::new(NextSearchResult))
                                    .menu("Previous Search Result", Box::new(PreviousSearchResult))
                                    .separator()
                                    .menu("Save", Box::new(Save))
                                    .menu("Save All", Box::new(SaveAll))
                                    .separator()
                                    .menu(format!("Close {file_noun}"), Box::new(CloseProject))
                                    .separator()
                                    .item(PopupMenuItem::new("Copy MCP Server URL").on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(mcp_url.clone()));
                                    }))
                                    .menu("Open Agent Instructions", Box::new(OpenAgentInstructions))
                            })
                            .submenu("View", window, cx, move |menu, _, _| {
                                menu.when(has_terminals, |menu| menu.menu("Terminal", Box::new(ToggleTerminal)).menu("New Terminal", Box::new(NewTerminal)))
                                    .menu("Lead", Box::new(ToggleLead))
                                    .menu("Projects", Box::new(ToggleProjects))
                                    .menu("Chat", Box::new(ToggleChat))
                                    .menu("Right Panel", Box::new(ToggleRightPanel))
                                    .menu("Editor Area", Box::new(ToggleEditorArea))
                                    .menu("Sync with Active Document", Box::new(RevealInExplorer))
                                    .separator()
                                    .menu(explorer_title.clone(), Box::new(ShowExplorer))
                                    .menu("Search", Box::new(FindInFiles))
                                    .menu("Changes", Box::new(ShowChanges))
                            })
                            .submenu("Build", window, cx, move |menu, _, _| {
                                menu.menu(format!("Build {build_noun}"), Box::new(BuildAll))
                                    .menu(format!("Rebuild {build_noun}"), Box::new(RebuildAll))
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
                            .separator()
                            .item(PopupMenuItem::new("Check for Updates").on_click(|_, _, cx| updates::check_now(cx)))
                        })))
            .child(div().px_1().font_weight(FontWeight::NORMAL).text_color(rgb(theme::BRIGHT)).child("code-code"))
            .into_any_element()
    }

    /// The run toolbar of a project its plugin can run: what runs and how in one chip,
    /// then the buttons for what can be done now; of a project whose plugin runs queries,
    /// Run and Stop for the active query. Folder projects have none.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Occlude the title bar's drag area: on Windows a press over it otherwise becomes a
        // window move and the buttons never get the click.
        let toolbar = h_flex().occlude().relative().flex_none().h_full().items_center().gap_1().px_2().child(self.toolbar_fit.measure(|fit| &fit.toolbar));
        let workspace = self.model.read();
        let Some(menu) = workspace.run_menu() else {
            drop(workspace);
            return toolbar.children(self.render_query_run_buttons(cx));
        };
        let target = self.render_run_target(menu, cx);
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
    /// its menu, the plugin's run menu, chooses them. Only its icon shows, with the rest
    /// in its tooltip, while the toolbar does not fit.
    fn render_run_target(&self, menu: RunMenu, cx: &mut Context<Self>) -> AnyElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let weak = cx.weak_entity();
        let RunMenu { label, detail, sections } = menu;
        let says = format!("{label} · {detail}");
        let compact = self.toolbar_fit.compact(&says);
        let icon = Icon::new(IconName::Frame).text_color(rgb(theme::ACCENT));
        let chip = buttons::filled_button(Button::new("run-target"), cx);
        let chip = match compact {
            // A child rather than the button's icon: a button with only an icon is a small
            // square, too narrow for the icon and the dropdown's caret.
            true => chip.child(icon).tooltip(says.clone()),
            false => chip.icon(icon).label(label).child(div().pl_1p5().border_l_1().border_color(border).text_color(muted).child(detail)),
        };
        let chip = chip
            .small()
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.max_h(px(560.)).scrollable(true);
                for (ix, section) in sections.iter().enumerate() {
                    if ix > 0 {
                        menu = menu.separator();
                    }
                    menu = menu.label(section.title.clone());
                    if section.title == make::TASK && section.choices().count() > 8 {
                        let choices: Vec<_> = section.choices().cloned().collect();
                        let owner = weak.clone();
                        menu = menu.item(PopupMenuItem::new("Search Make tasks…").on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.show_palette(MakeTasks(choices.clone()), |this, id, window, cx| {
                                    this.send(Command::SelectRunOption { section: make::TASK.into(), choice: id.clone() }, window, cx);
                                }, window, cx);
                            });
                        }));
                        for choice in section.choices().filter(|c| c.checked || matches!(c.id.as_str(), "" | "dev" | "run" | "start" | "up" | "build" | "test" | "lint")) {
                            menu = choice_item(menu, &section.title, choice, &weak);
                        }
                        continue;
                    }
                    for (group_ix, group) in section.groups.iter().enumerate() {
                        if group_ix > 0 {
                            menu = menu.separator();
                        }
                        for choice in group {
                            menu = choice_item(menu, &section.title, choice, &weak);
                        }
                    }
                }
                menu
            });
        let fit = self.toolbar_fit.measure_chip(says, compact);
        div().relative().child(chip).child(fit).into_any_element()
    }

    /// Run (Ctrl+F5) and Debug (F5), while nothing runs.
    fn render_start_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_0p5()
            .child(
                buttons::icon_button("run", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Start Without Debugging (Ctrl+F5)", cx).on_click(
                    cx.listener(|this, _, window, cx| this.on_start_without_debugging(&StartWithoutDebugging, window, cx)),
                ),
            )
            .child(
                buttons::icon_button("debug", Icon::new(gpui_kit::assets::IconName::Bug).text_color(rgb(theme::RUNNING)), "Start Debugging (F5)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.on_start(&Start, window, cx))),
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
                buttons::icon_button("restart", IconName::RotateCw, "Restart (Ctrl+Shift+F5)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.on_restart(&Restart, window, cx))),
            )
            .child(
                buttons::icon_button("stop", Icon::new(IconName::Square).text_color(rgb(theme::ERROR)), "Stop (Shift+F5)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.on_stop(&Stop, window, cx))),
            )
    }

    /// Break All, or Continue while paused, and the steps, while apps run under the debugger.
    fn render_debug_controls(&self, paused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |id: &'static str, icon: gpui_kit::assets::IconName, tooltip: &'static str, step: Step| {
            buttons::icon_button(id, icon, tooltip, cx)
                .disabled(!paused)
                .on_click(cx.listener(move |this, _, window, cx| this.step(step, window, cx)))
        };
        let pause_or_continue = if paused {
            buttons::icon_button("continue", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Continue (F5)", cx)
                .on_click(cx.listener(|this, _, window, cx| this.on_start(&Start, window, cx)))
        } else {
            buttons::icon_button("break-all", IconName::Pause, "Break All", cx)
                .on_click(cx.listener(|this, _, window, cx| this.on_break_all(&BreakAll, window, cx)))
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

/// What the title bar measured last, to tell whether the run toolbar fits beside the
/// document tabs with its chip whole.
#[derive(Default)]
pub(super) struct ToolbarFit(Rc<Measures>);

#[derive(Default)]
struct Measures {
    /// The title bar's content, which ends where the window's buttons begin.
    bar: Cell<Bounds<Pixels>>,
    /// The part the document tabs and the toolbar share.
    rest: Cell<Bounds<Pixels>>,
    toolbar: Cell<Bounds<Pixels>>,
    chip: Cell<Bounds<Pixels>>,
    /// The width of the whole chip and what it said, measured while it showed whole.
    whole_chip: RefCell<Option<(String, Pixels)>>,
}

impl Measures {
    /// The width the document tabs and the toolbar have: of their part, what the bar shows.
    fn room(&self) -> Pixels {
        let (bar, rest) = (self.bar.get(), self.rest.get());
        rest.right().min(bar.right()) - rest.left()
    }
}

impl ToolbarFit {
    /// Whether the chip saying `says` is to show only its icon: the toolbar, with the
    /// chip whole, is wider than its room. Until the whole chip has been measured, it shows whole.
    fn compact(&self, says: &str) -> bool {
        let measures = &self.0;
        match &*measures.whole_chip.borrow() {
            Some((said, whole)) if said == says => measures.toolbar.get().size.width - measures.chip.get().size.width + *whole > measures.room(),
            _ => false,
        }
    }

    /// An element over its parent that measures the parent into `field`; the title bar
    /// is drawn again when it changed.
    fn measure(&self, field: fn(&Measures) -> &Cell<Bounds<Pixels>>) -> impl IntoElement {
        let measures = self.0.clone();
        canvas(
            move |bounds, window, _| {
                if field(&measures).replace(bounds) != bounds {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// An element over the chip saying `says` that measures it, and remembers its whole
    /// width while it is not `compact`.
    fn measure_chip(&self, says: String, compact: bool) -> impl IntoElement {
        let measures = self.0.clone();
        canvas(
            move |bounds, window, _| {
                if measures.chip.replace(bounds) != bounds {
                    window.request_animation_frame();
                }
                if !compact {
                    *measures.whole_chip.borrow_mut() = Some((says, bounds.size.width));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

/// A checkable entry of the run target menu; choosing it selects it in `section`.
fn choice_item(menu: PopupMenu, section: &str, choice: &RunChoice, weak: &WeakEntity<WorkspaceView>) -> PopupMenu {
    let (weak, section, id) = (weak.clone(), section.to_string(), choice.id.clone());
    menu.item(PopupMenuItem::new(choice.label.clone()).checked(choice.checked).on_click(move |_, window, cx| {
        let _ = weak.update(cx, |this, cx| this.send(Command::SelectRunOption { section: section.clone(), choice: id.clone() }, window, cx));
    }))
}

struct MakeTasks(Vec<RunChoice>);

impl PaletteDelegate for MakeTasks {
    type Choice = String;
    const ID: &'static str = "make-tasks";

    fn placeholder(&self) -> SharedString {
        "Search Make tasks".into()
    }

    fn rows(&self, _: &str, _: &App) -> Vec<PaletteRow<String>> {
        self.0.iter().map(|choice| {
            let label = choice.label.clone();
            let item = CommandItem::new().label(label.clone()).child(move |_, _| div().child(label.clone()));
            PaletteRow { item, choice: choice.id.clone() }
        }).collect()
    }

    fn empty_text(&self) -> &'static str {
        "No matching Make tasks"
    }
}
