//! Material controls for the phone's agent and model sheet. The shared
//! bottom sheet handles scrolling and dragging on every page.

use super::{MODES, ModelPicker, PickerEvent, Snapshot, effort_index, effort_label, is_current, mode_icon};
use crate::chat::{format_cost, short_tokens, thread_stats};
use crate::theme::Palette;
use crate::workspace::{harness_name, mode_label};
use code_code_touch_kit::{SheetHeader, sheet_body, sheet_detail, sheet_heading, sheet_list};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, IntoElement, ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_kit_material::components::{InputChip, ListItem, ListLeading, ListTrailing, Tint, spinner};
use gpui_kit_material::icons::{Icon, IconName as MaterialIcon};
use loft_protocol::PermissionMode;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SheetPage {
    #[default]
    Main,
    Effort,
    Permissions,
}

impl ModelPicker {
    pub fn sheet_title(&self, cx: &mut Context<Self>) -> SheetHeader {
        let snap = self.snapshot(cx);
        let agent = harness_name(&snap.harness);
        let (title, icon) = match self.sheet_page {
            SheetPage::Main => {
                let model = snap
                    .models
                    .iter()
                    .find(|m| is_current(m, snap.current_model.as_deref()))
                    .map(|m| m.display_name.clone())
                    .or_else(|| snap.current_model.as_deref().map(crate::workspace::pretty_model));
                let subtitle = model.map_or_else(|| agent.to_owned(), |model| format!("{agent} · {model}"));
                return SheetHeader::new("Agent & model", IconName::Bot).subtitle(None, subtitle);
            }
            SheetPage::Effort => ("Effort", IconName::Brain),
            SheetPage::Permissions => ("Permissions", IconName::ShieldCheck),
        };
        SheetHeader::new(title, icon)
            .subtitle(None, agent)
            .back("sheet-back", cx.listener(|this, _, _, cx| this.show_page(SheetPage::Main, cx)))
    }

    pub(super) fn render_sheet(&mut self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let groups = match self.sheet_page {
            SheetPage::Main => self.sheet_main(snap, p, cx),
            SheetPage::Effort => vec![self.sheet_efforts(snap, cx)],
            SheetPage::Permissions => vec![self.sheet_permissions(snap, cx)],
        };
        sheet_body().children(groups).into_any_element()
    }

    fn show_page(&mut self, page: SheetPage, cx: &mut Context<Self>) {
        self.sheet_page = page;
        cx.notify();
    }

    fn sheet_main(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = vec![self.sheet_agents(snap, p, cx)];
        groups.push(sheet_heading("Models", Some(IconName::Brain), cx).into_any_element());
        if snap.models.is_empty() {
            let note = self.store.read(cx).models_note(&snap.harness);
            groups.push(
                h_flex()
                    .gap_2()
                    .px_1()
                    .items_center()
                    .when(snap.models_loading, |row| row.child(spinner("sheet-loading", "Loading models", cx)))
                    .child(sheet_detail(div()).flex_1().text_color(p.muted_foreground).child(note))
                    .into_any_element(),
            );
        } else {
            groups.push(
                sheet_list(
                    snap.models.iter().enumerate().map(|(ix, model)| {
                        let chosen = is_current(model, snap.current_model.as_deref());
                        choice(SharedString::from(format!("sheet-model-{ix}")), model.display_name.clone(), chosen)
                            .when_some(model.description.clone(), |row, text| row.supporting(text).three_line(true))
                            .on_click(cx.listener(move |this, _, _, cx| this.pick_model(ix, cx)))
                    }),
                    cx,
                )
                .into_any_element(),
            );
        }

        let mut settings = Vec::new();
        if let Some(model) = self.effort_model(snap).filter(|model| !model.efforts.is_empty()) {
            let effort = match effort_index(model, snap) {
                0 => "Auto",
                level => effort_label(&model.efforts[level - 1]),
            };
            settings.push(
                ListItem::new("sheet-effort", "Effort")
                    .leading(ListLeading::Icon(Icon::new(IconName::Brain.path())))
                    .supporting(effort.to_owned())
                    .trailing(ListTrailing::Icon(MaterialIcon::ChevronRight.into()))
                    .on_click(cx.listener(|this, _, _, cx| this.show_page(SheetPage::Effort, cx))),
            );
        }
        settings.push(
            ListItem::new("sheet-permissions", snap.permissions_label())
                .leading(permission_icon(snap.current_mode))
                .supporting(mode_label(snap.current_mode))
                .trailing(ListTrailing::Icon(MaterialIcon::ChevronRight.into()))
                .on_click(cx.listener(|this, _, _, cx| this.show_page(SheetPage::Permissions, cx))),
        );
        groups.push(sheet_heading("Settings", Some(IconName::Settings), cx).into_any_element());
        groups.push(sheet_list(settings, cx).into_any_element());
        groups.extend(self.sheet_numbers(snap, cx));
        groups
    }

    fn sheet_numbers(&self, snap: &Snapshot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stats = thread_stats(&self.store, &self.thread_id, cx)?;
        let mut rows = Vec::new();
        let context = match (stats.context, stats.fraction()) {
            (Some(c), Some(f)) => Some(format!(
                "{}% · {} / {}",
                (f * 100.).round() as i64,
                short_tokens(c.tokens),
                short_tokens(c.window.unwrap_or_default())
            )),
            (Some(c), None) => Some(format!("{} tokens", short_tokens(c.tokens))),
            (None, _) => None,
        };
        if let Some(context) = context {
            rows.push(ListItem::new("sheet-context", "Context").trailing_text(context));
        }
        if let Some(cost) = stats.cost {
            let cost = if stats.estimated {
                format!("~{}", format_cost(cost))
            } else {
                format_cost(cost)
            };
            rows.push(ListItem::new("sheet-cost", "Cost").trailing_text(cost));
        }
        if super::can_compact(&snap.harness) && !snap.running {
            rows.push(
                ListItem::new("sheet-compact", "Compact now")
                    .leading(ListLeading::Icon(Icon::new(IconName::ChevronsDownUp.path())))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let id = this.thread_id.clone();
                        this.store.update(cx, |s, cx| s.send_message(id, "/compact".into(), Vec::new(), cx));
                        cx.emit(PickerEvent::Close);
                    })),
            );
        }
        (!rows.is_empty()).then(|| sheet_list(rows, cx).into_any_element())
    }

    fn sheet_efforts(&self, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let Some(model) = self.effort_model(snap) else {
            return div().into_any_element();
        };
        let at = effort_index(model, snap);
        let levels = std::iter::once("Auto").chain(model.efforts.iter().map(|effort| effort_label(effort)));
        sheet_list(
            levels.enumerate().map(|(level, label)| {
                choice(SharedString::from(format!("sheet-effort-{level}")), label.to_owned(), level == at)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_effort(level, cx)))
            }),
            cx,
        )
        .into_any_element()
    }

    fn sheet_permissions(&self, snap: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        sheet_list(
            MODES.into_iter().map(|mode| {
                choice(SharedString::from(format!("sheet-mode-{}", super::mode_short(mode))), mode_label(mode), mode == snap.current_mode)
                    .leading(permission_icon(mode))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = this.thread_id.clone();
                        this.store.update(cx, |s, cx| s.set_permission_mode(id, mode, cx));
                        this.show_page(SheetPage::Main, cx);
                    }))
            }),
            cx,
        )
        .into_any_element()
    }

    fn sheet_agents(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chips = snap.agents.iter().map(|(id, name)| {
            let chosen = snap.harness.as_str() == id.as_str();
            let picked = id.clone();
            InputChip::new(SharedString::from(format!("sheet-agent-{id}")), name.clone())
                .when_some(crate::brand::agent_logo(id, px(18.), p), |chip, logo| chip.avatar(logo))
                .selected(chosen)
                .disabled(snap.running && !chosen)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let snap = this.snapshot(cx);
                    this.pick_agent(&picked, &snap, cx);
                    cx.notify();
                }))
        });
        let locked = snap.running.then(|| {
            sheet_detail(div())
                .px_1()
                .text_color(p.muted_foreground)
                .child(format!("You can switch agents when {} finishes this turn.", harness_name(&snap.harness)))
        });
        v_flex().gap_2().child(h_flex().flex_wrap().gap_2().children(chips)).children(locked).into_any_element()
    }
}

fn choice(id: impl Into<ElementId>, title: impl Into<SharedString>, selected: bool) -> ListItem {
    ListItem::new(id, title).selected(selected).when(selected, |row| row.trailing(ListTrailing::Icon(MaterialIcon::Check.into())))
}

fn permission_icon(mode: Option<PermissionMode>) -> ListLeading {
    let icon = Icon::new(mode_icon(mode).path());
    if mode == Some(PermissionMode::FullAccess) {
        ListLeading::Tinted(icon, Tint::Amber, 32.)
    } else {
        ListLeading::Icon(icon)
    }
}
