//! The top of the Tests panel: where the tests run, what finds them, and how the search for them
//! stands.

use agent_chat_model::items::human_duration;
use agent_chat_model::reports::local_time_ms;
use agent_chat_ui::theme::Palette;
use code_code_chat::test_runs::TestRunState as Standing;
use code_code_core::workspace::{CommandProgress, FoundSummary, TestSearchStage, TestSearchStatus};
use code_code_touch_kit::{RoomyDropdownMenu as _, menu_entry};
use code_code_view_ui::test_runs::{ALL_TESTS, counted, find_label, finding, mark, nothing_known, place, place_to_choose, search_failed};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::*;

use super::{ALL_HEIGHT, TestsEvent, TestsPanel, note};
use crate::ui::{buttons, panel_header, tree_row};

impl TestsPanel {
    /// Where the tests run and what runs them, in the panel's header.
    pub(super) fn render_controls(&self, cx: &mut Context<Self>) -> Div {
        panel_header::header(cx)
            .px_1()
            .gap_1()
            .text_sm()
            .child(div().min_w_0().overflow_hidden().child(self.render_machine(cx)))
            .child(div().flex_1())
            .child(self.render_run(cx))
    }

    /// What finds the tests, under the header until they were found.
    pub(super) fn render_first_find(&self, cx: &mut Context<Self>) -> Option<Div> {
        let find = self.list.known().found().is_none().then(|| self.render_find(cx)).flatten()?;
        Some(h_flex().px_3().py_2().child(find))
    }

    /// What `machine`, a test machine by its name from the project's (the project's own for
    /// `None`), is called, and its icon.
    pub(super) fn place(&self, machine: Option<&str>) -> (AssetIcon, String) {
        let location = self.workspace.upgrade().and_then(|workspace| workspace.location());
        let machines = self.ide.read().test_machines_of(location.as_deref());
        place(machine, location.as_deref(), &machines)
    }

    /// The machine the tests run on, and the menu of those they can.
    fn render_machine(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let location = self.workspace.upgrade().and_then(|workspace| workspace.location());
        let machines = self.ide.read().test_machines_of(location.as_deref());
        let (icon, place) = place_to_choose(self.list.known().machine.as_deref(), location.as_deref(), &machines);
        let (own_icon, own) = place_to_choose(None, location.as_deref(), &machines);
        let choices: Vec<(Option<String>, AssetIcon, String)> = std::iter::once((None, own_icon, own))
            .chain(machines.iter().map(|(name, label)| (Some(name.clone()), AssetIcon::FlaskConical, label.clone())))
            .collect();
        let (panel, chosen) = (cx.weak_entity(), self.list.known().machine.clone());
        buttons::ghost_button(Button::new("tests-machine"), cx).small().h(buttons::BUTTON_SIZE).icon(icon).label(place).tooltip("Where the Tests Run").dropdown_caret(true).roomy_dropdown_menu(move |menu, _, _| {
            let menu = choices.iter().fold(menu, |menu, (machine, icon, label)| {
                let (panel, picked) = (panel.clone(), machine.clone());
                let item = menu_entry(label.clone(), *icon).checked(*machine == chosen);
                menu.item(item.on_click(move |_, _, cx| {
                    let _ = panel.update(cx, |_, cx| cx.emit(TestsEvent::ChooseMachine(picked.clone())));
                }))
            });
            match choices.len() {
                1 => menu.separator().item(PopupMenuItem::new("No test machine is connected").disabled(true)),
                _ => menu,
            }
        })
    }

    /// The button that finds the tests, or stops that; only an icon once they were found.
    fn render_find(&self, cx: &mut Context<Self>) -> Option<Button> {
        let search = self.list.known().search.as_ref()?;
        if search.stage.is_some() {
            let icon = Icon::new(AssetIcon::Square).text_color(Palette::of(cx).danger);
            let stop = match search.found {
                Some(_) => buttons::icon_button("stop-finding-tests", icon, "Stop", cx),
                None => buttons::filled_button(Button::new("stop-finding-tests"), cx).icon(icon).label("Stop"),
            };
            return Some(stop.on_click(cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(TestsEvent::StopFinding);
            })));
        }
        let label = find_label(search.needs);
        let find = match &search.found {
            Some(found) => {
                let found_at = local_time_ms(found.at_ms).map(|time| format!("{label} Again, Found at {time}"));
                buttons::icon_button("find-tests", AssetIcon::RotateCw, found_at.unwrap_or_else(|| label.to_string()), cx)
            }
            None => buttons::filled_button(Button::new("find-tests"), cx).icon(AssetIcon::Search).label(label),
        };
        Some(find.on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.find(cx);
        })))
    }

    /// How the search for the tests stands while it goes on, or why it did not find them all.
    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> Option<Div> {
        let search = self.list.known().search.as_ref()?;
        Some(match (&search.stage, &search.failure) {
            (Some(TestSearchStage::Waiting(before)), _) => {
                let waits = format!("Waiting for its turn · {before} before it");
                h_flex().px_3().py_2().gap_2().text_sm().child(mark(Standing::Queued, cx)).child(waits)
            }
            (Some(TestSearchStage::Searching(progress)), _) => {
                self.render_command_progress(finding(search.needs), progress, cx)
            }
            (None, Some(failure)) => self.render_failure(search, failure, cx),
            (None, None) => return None,
        })
    }

    /// That the last search did not find all the tests, with what shows why.
    fn render_failure(&self, search: &TestSearchStatus, failure: &str, cx: &mut Context<Self>) -> Div {
        let reason = failure.lines().next().unwrap_or_default().to_string();
        h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .text_sm()
            .child(mark(Standing::Stopped, cx))
            .child(
                v_flex()
                    .id("find-tests-failure")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(search_failed(search)))
                    .child(div().truncate().text_xs().text_color(cx.theme().muted_foreground).child(reason)),
            )
            .children(search.output.map(|output| self.render_show_output(output, cx)))
    }

    /// What a command does before it tells of a test: `doing`, for how long, over its last line.
    pub(super) fn render_command_progress(&self, doing: &str, progress: &CommandProgress, cx: &App) -> Div {
        let ran = self.list.ran(progress);
        v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(mark(Standing::Running, cx))
                    .child(format!("{doing} {}", human_duration(ran.as_secs() as i64 * 1000))),
            )
            .child(
                div().truncate().font_family(cx.theme().mono_font_family.clone()).text_xs().text_color(cx.theme().muted_foreground).child(progress.last_line.trim().to_string()),
            )
    }

    /// The bar over the tests, which opens all those found in place of those of the run, or
    /// closes them; what finds them again is at its end.
    pub(super) fn render_all(&self, found: &FoundSummary, cx: &mut Context<Self>) -> Div {
        let open = self.list.all_are_open();
        let (muted, hover, border) = (cx.theme().muted_foreground, cx.theme().list_hover, cx.theme().border);
        let bar = h_flex()
            .id("all-tests")
            .test_support()
            .h(ALL_HEIGHT)
            .pl_3()
            .pr_2()
            .gap_1p5()
            .border_b_1()
            .border_color(border)
            .cursor_pointer()
            .hover(|style| style.bg(hover))
            .child(tree_row::disclosure(Some(open), muted))
            .child(div().flex_none().text_sm().font_medium().child(ALL_TESTS))
            .child(div().flex_1().min_w_0().truncate().text_right().text_xs().text_color(muted).child(counted(found)))
            .children(self.render_find(cx));
        div().child(bar.on_click(cx.listener(move |this, _, _, cx| this.open_all(!open, cx))))
    }

    /// What stands in place of the tests before any is known.
    pub(super) fn render_nothing_known(&self, cx: &App) -> Option<Div> {
        nothing_known(self.list.known().search.as_ref()).map(|text| note(text, cx))
    }
}
