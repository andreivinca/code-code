//! The model picker on a phone, in a sheet as Claude's app shows it: the
//! agents first, then the chosen agent's models on a group, each with what
//! it is for, then the other settings (effort, permissions) as rows that
//! open their choices, and the thread's context and cost.

use super::{MODES, ModelPicker, PickerEvent, Snapshot, effort_index, effort_label, is_current, mode_icon};
use crate::chat::{format_cost, short_tokens, thread_stats};
use crate::theme::Palette;
use crate::workspace::{harness_name, mode_label};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::PermissionMode;

/// The rounding of a group of rows.
const GROUP_RADIUS: Pixels = px(20.);

/// The room between groups.
const GROUP_GAP: Pixels = px(16.);

/// The size of a row's title, and of what is under or beside it.
const TITLE_SIZE: Pixels = px(16.);
const DETAIL_SIZE: Pixels = px(13.);

/// The height of an agent's chip.
const CHIP_HEIGHT: Pixels = px(40.);

/// The side of a row's check, and of its chevron.
const CHECK_SIZE: Pixels = px(20.);

/// What the sheet shows: its first page, or the choices of one setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SheetPage {
    #[default]
    Main,
    Effort,
    Permissions,
}

impl ModelPicker {
    /// The sheet's title: "Model" on its first page, else a way back to it
    /// and the setting the page chooses.
    pub fn sheet_title(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let name = match self.sheet_page {
            SheetPage::Main => return div().child("Model").into_any_element(),
            SheetPage::Effort => "Effort",
            SheetPage::Permissions => "Permissions",
        };
        h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .id("sheet-back")
                    .cursor_pointer()
                    .child(Icon::new(IconName::ArrowLeft))
                    .on_click(cx.listener(|this, _, _, cx| this.show_page(SheetPage::Main, cx))),
            )
            .child(name)
            .into_any_element()
    }

    /// What the sheet shows on its page.
    pub(super) fn render_sheet(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let groups = match self.sheet_page {
            SheetPage::Main => self.sheet_main(snap, p, cx),
            SheetPage::Effort => vec![self.sheet_efforts(snap, p, cx)],
            SheetPage::Permissions => vec![self.sheet_permissions(snap, p, cx)],
        };
        v_flex().w_full().gap(GROUP_GAP).pb(GROUP_GAP).children(groups).into_any_element()
    }

    fn show_page(&mut self, page: SheetPage, cx: &mut Context<Self>) {
        self.sheet_page = page;
        cx.notify();
    }

    /// The agents, the chosen one's models, the settings, and the thread's numbers.
    fn sheet_main(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = vec![self.sheet_agents(snap, p, cx)];
        if snap.models.is_empty() {
            let said = if snap.models_loading { "Loading models…" } else { "No models" };
            groups.push(div().px_1().text_size(DETAIL_SIZE).text_color(p.muted_foreground).child(said).into_any_element());
        } else {
            let models = snap.models.iter().enumerate().map(|(ix, model)| {
                let chosen = is_current(model, snap.current_model.as_deref());
                choice(
                    SharedString::from(format!("sheet-model-{ix}")),
                    model.display_name.clone(),
                    model.description.clone(),
                    chosen,
                    p,
                    cx.listener(move |this, _, _, cx| this.pick_model(ix, cx)),
                )
            });
            groups.push(group(models.collect(), p));
        }
        let mut settings = Vec::new();
        if let Some(model) = self.effort_model(snap).filter(|model| !model.efforts.is_empty()) {
            let effort = match effort_index(model, snap) {
                0 => "Auto",
                level => effort_label(&model.efforts[level - 1]),
            };
            settings.push(setting("sheet-effort", "Effort", effort, p, cx.listener(|this, _, _, cx| this.show_page(SheetPage::Effort, cx))));
        }
        settings.push(setting("sheet-permissions", "Permissions", mode_label(snap.current_mode), p, cx.listener(|this, _, _, cx| this.show_page(SheetPage::Permissions, cx))));
        groups.push(group(settings, p));
        groups.extend(self.sheet_numbers(snap, p, cx));
        groups
    }

    /// How full the thread's context is, what it has cost, and a way to
    /// compact it; nothing while the agent hasn't said.
    fn sheet_numbers(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stats = thread_stats(&self.store, &self.thread_id, cx)?;
        let mut rows = Vec::new();
        let context = match (stats.context, stats.fraction()) {
            (Some(c), Some(f)) => Some(format!("{}% · {} / {}", (f * 100.).round() as i64, short_tokens(c.tokens), short_tokens(c.window.unwrap_or_default()))),
            (Some(c), None) => Some(format!("{} tokens", short_tokens(c.tokens))),
            (None, _) => None,
        };
        if let Some(context) = context {
            rows.push(value_row("Context", context, p));
        }
        if let Some(cost) = stats.cost {
            let cost = if stats.estimated { format!("~{}", format_cost(cost)) } else { format_cost(cost) };
            rows.push(value_row("Cost", cost, p));
        }
        if super::can_compact(&snap.harness) && !snap.running {
            rows.push(action(
                "sheet-compact",
                "Compact now",
                p,
                cx.listener(|this, _, _, cx| {
                    let id = this.thread_id.clone();
                    this.store.update(cx, |s, cx| s.send_message(id, "/compact".into(), Vec::new(), cx));
                    cx.emit(PickerEvent::Close);
                }),
            ));
        }
        (!rows.is_empty()).then(|| group(rows, p))
    }

    /// Auto, then the levels the model in use offers.
    fn sheet_efforts(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(model) = self.effort_model(snap) else {
            return group(Vec::new(), p);
        };
        let at = effort_index(model, snap);
        let levels = std::iter::once("Auto").chain(model.efforts.iter().map(|effort| effort_label(effort)));
        let rows = levels.enumerate().map(|(level, label)| {
            choice(
                SharedString::from(format!("sheet-effort-{level}")),
                label.to_owned(),
                None,
                level == at,
                p,
                cx.listener(move |this, _, _, cx| this.pick_effort(level, cx)),
            )
        });
        group(rows.collect(), p)
    }

    /// Every permission mode, each with its icon.
    fn sheet_permissions(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = MODES.into_iter().map(|mode| {
            let row = choice(
                SharedString::from(format!("sheet-mode-{}", super::mode_short(mode))),
                mode_label(mode).to_owned(),
                None,
                mode == snap.current_mode,
                p,
                cx.listener(move |this, _, _, cx| {
                    let id = this.thread_id.clone();
                    this.store.update(cx, |s, cx| s.set_permission_mode(id, mode, cx));
                    this.show_page(SheetPage::Main, cx);
                }),
            );
            let color = if mode == Some(PermissionMode::FullAccess) { p.warning } else { p.muted_foreground };
            h_flex().pl_4().items_center().child(Icon::new(mode_icon(mode)).text_color(color)).child(div().flex_1().min_w_0().child(row)).into_any_element()
        });
        group(rows.collect(), p)
    }

    /// The agents, as chips with their logos, the chosen one lit; while one
    /// is at work the others can't be chosen, and a note says why.
    fn sheet_agents(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chips = snap.agents.iter().map(|(id, name)| {
            let chosen = snap.harness.as_str() == id.as_str();
            let locked = snap.running && !chosen;
            let picked = id.clone();
            h_flex()
                .id(SharedString::from(format!("sheet-agent-{id}")))
                .h(CHIP_HEIGHT)
                .px_4()
                .gap_2()
                .items_center()
                .rounded_full()
                .bg(if chosen { p.selected } else { p.elevated })
                .when(chosen, |d| d.border_1().border_color(p.accent))
                .text_size(TITLE_SIZE)
                .text_color(if chosen { p.foreground } else { p.muted_foreground })
                .when(locked, |d| d.opacity(0.5))
                .child(crate::brand::agent_logo(id, px(18.), p))
                .child(name.clone())
                .when(!locked && !chosen, |d| {
                    d.cursor_pointer().active(|d| d.bg(p.hover)).on_click(cx.listener(move |this, _, _, cx| {
                        let snap = this.snapshot(cx);
                        this.pick_agent(&picked, &snap, cx);
                        cx.notify();
                    }))
                })
                .test_support()
        });
        let locked = snap.running.then(|| div().px_1().text_size(DETAIL_SIZE).text_color(p.muted_foreground).child(format!("{} is at work: the agent changes once its turn ends.", harness_name(&snap.harness))));
        v_flex().gap_2().child(h_flex().flex_wrap().gap_2().children(chips)).children(locked).into_any_element()
    }
}

/// `rows` on one rounded surface, a line between each two.
fn group(rows: Vec<AnyElement>, p: &Palette) -> AnyElement {
    let mut lined = Vec::new();
    for row in rows {
        if !lined.is_empty() {
            lined.push(div().h_px().bg(p.border).into_any_element());
        }
        lined.push(row);
    }
    v_flex().rounded(GROUP_RADIUS).bg(p.elevated).overflow_hidden().children(lined).into_any_element()
}

/// A choice, `id`, saying `title` over `detail`, in the accent and checked
/// when `chosen`, doing `on_click` when tapped.
fn choice(
    id: SharedString,
    title: String,
    detail: Option<String>,
    chosen: bool,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let color = if chosen { p.accent } else { p.foreground };
    let detail_color = if chosen { p.accent } else { p.muted_foreground };
    h_flex()
        .id(id)
        .px_4()
        .py_3()
        .gap_3()
        .items_center()
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(TITLE_SIZE).font_weight(FontWeight::MEDIUM).text_color(color).child(title))
                .children(detail.map(|detail| div().text_size(DETAIL_SIZE).text_color(detail_color).child(detail))),
        )
        .when(chosen, |d| d.child(Icon::new(IconName::Check).size(CHECK_SIZE).text_color(p.accent)))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// A setting, `id`, saying `label` with its `value` and a chevron to its
/// choices, doing `on_click` when tapped.
fn setting(id: &'static str, label: &'static str, value: &str, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    h_flex()
        .id(id)
        .px_4()
        .py_4()
        .gap_2()
        .items_center()
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(div().flex_1().text_size(TITLE_SIZE).child(label))
        .child(div().text_size(TITLE_SIZE).text_color(p.muted_foreground).child(value.to_owned()))
        .child(Icon::new(IconName::ChevronRight).size(CHECK_SIZE).text_color(p.muted_foreground))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}

/// A number of the thread's, `label` with its `value`.
fn value_row(label: &'static str, value: String, p: &Palette) -> AnyElement {
    h_flex()
        .px_4()
        .py_4()
        .gap_2()
        .items_center()
        .child(div().flex_1().text_size(TITLE_SIZE).child(label))
        .child(div().text_size(TITLE_SIZE).text_color(p.muted_foreground).child(value))
        .into_any_element()
}

/// An action, `id`, saying `label` in the accent, doing `on_click` when tapped.
fn action(id: &'static str, label: &'static str, p: &Palette, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    h_flex()
        .id(id)
        .px_4()
        .py_4()
        .items_center()
        .cursor_pointer()
        .active(|d| d.bg(p.hover))
        .child(div().text_size(TITLE_SIZE).text_color(p.accent).child(label))
        .on_click(on_click)
        .test_support()
        .into_any_element()
}
