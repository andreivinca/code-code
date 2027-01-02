//! The run toolbar, at the end of the title bar: one chip for the project plugin's run
//! menu (such as the startup, launch profile and configuration), Run and Debug, and
//! while something runs, stepping, Restart and Stop.
//!
//! The toolbar keeps its buttons in the window: when it does not fit beside the
//! tabs, its chip shrinks to its icon, the menu still under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::command::CommandItem;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use code_code_core::plugin::{RunChoice, RunMenu, RunSection};
use code_code_core::workspace::{Command, RunState, Step};
use code_code_touch_kit::RoomyDropdownMenu as _;

use super::WorkspaceView;
use crate::theme;
use crate::ui::buttons;
use crate::ui::palette::{PaletteDelegate, PaletteRow};

impl WorkspaceView {
    /// The run toolbar of a project its plugin can run: what runs and how in one chip,
    /// then the buttons for what can be done now; of a project whose plugin runs queries,
    /// Run and Stop for the active query. Folder projects have none.
    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        let chip = buttons::bar_button(Button::new("run-target"), cx);
        let chip = match compact {
            // A child rather than the button's icon: a button with only an icon is a small
            // square, too narrow for the icon and the dropdown's caret.
            true => chip.child(icon).tooltip(says.clone()),
            false => chip.icon(icon).label(label).child(div().pl_1p5().border_l_1().border_color(border).text_color(muted).child(detail)),
        };
        let chip = chip.small().dropdown_caret(true).roomy_dropdown_menu(move |menu, _, _| {
            let menu = menu.max_h(px(560.)).scrollable(true);
            sections.iter().enumerate().fold(menu, |menu, (ix, section)| {
                let menu = menu.when(ix > 0, PopupMenu::separator).label(section.title.clone());
                match section.is_long() {
                    true => long_section(menu, section, &weak),
                    false => whole_section(menu, section, &weak),
                }
            })
        });
        let fit = self.toolbar_fit.measure_chip(says, compact);
        div().relative().child(chip).child(fit).into_any_element()
    }

    /// Choose `choice` in `section` of the run menu.
    fn select_run_option(&mut self, section: &str, choice: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::SelectRunOption { section: section.into(), choice: choice.into() }, window, cx);
    }

    /// Run (Ctrl+F5) and Debug (F5), while nothing runs.
    fn render_start_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_0p5()
            .child(
                buttons::icon_button("run", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Start Without Debugging (Ctrl+F5)", cx).on_click(
                    cx.listener(|this, _, window, cx| this.send(Command::Start { debug: false }, window, cx)),
                ),
            )
            .child(
                buttons::icon_button("debug", Icon::new(gpui_kit::assets::IconName::Bug).text_color(rgb(theme::RUNNING)), "Start Debugging (F5)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.send(Command::StartOrContinue, window, cx))),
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
                    .on_click(cx.listener(|this, _, window, cx| this.send(Command::Restart, window, cx))),
            )
            .child(
                buttons::icon_button("stop", Icon::new(IconName::Square).text_color(rgb(theme::ERROR)), "Stop (Shift+F5)", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.send(Command::Stop, window, cx))),
            )
    }

    /// Break All, or Continue while paused, and the steps, while apps run under the debugger.
    fn render_debug_controls(&self, paused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |id: &'static str, icon: gpui_kit::assets::IconName, tooltip: &'static str, step: Step| {
            buttons::icon_button(id, icon, tooltip, cx)
                .disabled(!paused)
                .on_click(cx.listener(move |this, _, window, cx| this.send(Command::ContinueDebugging { step: Some(step) }, window, cx)))
        };
        let pause_or_continue = if paused {
            buttons::icon_button("continue", Icon::new(IconName::Play).text_color(rgb(theme::RUNNING)), "Continue (F5)", cx)
                .on_click(cx.listener(|this, _, window, cx| this.send(Command::StartOrContinue, window, cx)))
        } else {
            buttons::icon_button("break-all", IconName::Pause, "Break All", cx)
                .on_click(cx.listener(|this, _, window, cx| this.send(Command::PauseDebugging, window, cx)))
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
pub(super) struct Measures {
    /// The title bar's content, which ends where the window's buttons begin.
    pub(super) bar: Cell<Bounds<Pixels>>,
    /// The part the document tabs and the toolbar share.
    pub(super) rest: Cell<Bounds<Pixels>>,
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
    pub(super) fn measure(&self, field: fn(&Measures) -> &Cell<Bounds<Pixels>>) -> impl IntoElement {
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

/// All the choices of `section`, its groups divided, on `menu`.
fn whole_section(menu: PopupMenu, section: &RunSection, view: &WeakEntity<WorkspaceView>) -> PopupMenu {
    section.groups.iter().enumerate().fold(menu, |menu, (ix, group)| {
        let menu = menu.when(ix > 0, PopupMenu::separator);
        group.iter().fold(menu, |menu, choice| choice_item(menu, &section.title, choice, view))
    })
}

/// The short list of `section` on `menu`, under an entry that searches all its choices.
fn long_section(menu: PopupMenu, section: &RunSection, view: &WeakEntity<WorkspaceView>) -> PopupMenu {
    let search = PopupMenuItem::new(format!("Search {}s…", section.title)).on_click({
        let (view, title, choices) = (view.clone(), section.title.clone(), section.choices().cloned().collect::<Vec<_>>());
        move |_, window, cx| {
            let (palette, section) = (RunChoices { section: title.clone(), choices: choices.clone() }, title.clone());
            let _ = view.update(cx, |this, cx| {
                this.show_palette(palette, move |this, id, window, cx| this.select_run_option(&section, id, window, cx), window, cx);
            });
        }
    });
    section.short_list().fold(menu.item(search), |menu, choice| choice_item(menu, &section.title, choice, view))
}

/// A checkable entry of the run target menu; choosing it selects it in `section`.
fn choice_item(menu: PopupMenu, section: &str, choice: &RunChoice, view: &WeakEntity<WorkspaceView>) -> PopupMenu {
    let (view, section, id) = (view.clone(), section.to_string(), choice.id.clone());
    menu.item(PopupMenuItem::new(choice.label.clone()).checked(choice.checked).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| this.select_run_option(&section, &id, window, cx));
    }))
}

/// The palette that searches the choices of a section of the run menu.
struct RunChoices {
    section: String,
    choices: Vec<RunChoice>,
}

impl PaletteDelegate for RunChoices {
    type Choice = String;
    const ID: &'static str = "run-choices";

    fn placeholder(&self) -> SharedString {
        format!("Search {}s", self.section).into()
    }

    fn rows(&self, _: &str, _: &App) -> Vec<PaletteRow<String>> {
        self.choices
            .iter()
            .map(|choice| {
                let label = choice.label.clone();
                let item = CommandItem::new().label(label.clone()).child(move |_, _| div().child(label.clone()));
                PaletteRow { item, choice: choice.id.clone() }
            })
            .collect()
    }

    fn empty_text(&self) -> &'static str {
        "Nothing matches"
    }
}
