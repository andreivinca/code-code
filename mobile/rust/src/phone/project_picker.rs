//! Change the machine and project of a draft, before its first message.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use agent_chat_ui::chat::{ChatView, DraftMoved};
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_touch_kit::{SheetHeader, bottom_sheet, close_bottom_sheet, sheet_body, sheet_group, sheet_row};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, TextInputAction, WeakEntity, Window, div, px, relative, rgb,
};
use gpui_kit_material::components::Ripple;
use loft_protocol::{HarnessId, ThreadId};

use super::{Phone, colors::Palette, project::ProjectScreen};
use crate::fleet::Fleet;
use crate::machine::Machine;
use crate::profiles::Place;

fn button(id: impl Into<gpui_kit::ElementId>, content: Div, label: String) -> Stateful<Div> {
    content.id(id).role(Role::Button).aria_label(label).min_h(code_code_touch_kit::TOUCH_TARGET).cursor_pointer()
}

fn pressable(row: Stateful<Div>, p: &Palette, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let id = gpui_kit::Element::id(&row).expect("a picker button always has an id");
    Ripple::new((id, "ripple"), row.on_click(click).test_support()).ink(p.foreground.into()).into_any_element()
}

fn trigger(machine: &str, project: &str, cx: &App, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let p = Palette::of(cx);
    let button = button("thread-project", h_flex(), format!("Change machine and project, {machine}, {project}"))
        .w_full().gap(px(8.)).px(px(12.)).rounded(px(12.)).bg(p.elevated)
        .text_size(px(15.)).text_color(p.foreground)
        .child(Icon::new(IconName::Monitor).with_size(px(18.)).flex_none())
        .child(div().min_w_0().max_w(relative(0.35)).truncate().child(machine.to_owned()))
        .child(div().w_px().h(px(18.)).flex_none().bg(p.muted_foreground.opacity(0.5)))
        .child(Icon::new(IconName::Folder).with_size(px(18.)).flex_none())
        .child(div().flex_1().min_w_0().truncate().child(project.to_owned()))
        .child(Icon::new(IconName::ChevronDown).with_size(px(18.)).flex_none());
    div().w_full().max_w(px(400.)).child(pressable(button, &p, click)).into_any_element()
}

pub(super) struct Draft {
    pub view: WeakEntity<ChatView>,
    pub thread: ThreadId,
    pub agent: HarnessId,
}

impl Phone {
    /// An unfinished destination has no conversation to return to.
    pub(super) fn cancel_project_switch(&mut self, cx: &mut Context<Self>) {
        if let Some((_, view)) = self.shown_chat(cx)
            && view.read(cx).awaiting_draft()
        {
            view.update(cx, |chat, _| chat.cancel_draft_move());
            self.pop(cx);
        }
    }

    /// A draft switch must not resume the destination's last conversation.
    pub(super) fn open_project(&mut self, machine: Entity<Machine>, project: RemoteProjectInfo, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        let (id, name) = (machine.read(cx).id().to_owned(), machine.read(cx).name().to_owned());
        let place = Place::Project { machine: id, project: project.clone() };
        let chats = self.fleet.read(cx).chats().clone();
        let project_name = project.name.clone();
        let source = draft.as_ref().and_then(|_| self.screens.last()).map(|screen| screen.view.entity_id());
        let screen = cx.new(|cx| ProjectScreen::project(machine, project, chats, draft, window, cx));
        let Some(view) = screen.read(cx).chat_view().cloned() else {
            self.push(screen, Some(place), window, cx);
            return;
        };
        let phone = cx.weak_entity();
        let origin = screen.downgrade();
        view.update(cx, |view, _| {
            view.set_project_picker(move |thread, cx| {
                let (phone, origin, thread) = (phone.clone(), origin.clone(), thread.clone());
                trigger(&name, &project_name, cx, move |_, window, cx| {
                    let _ = phone.update(cx, |phone, cx| phone.pick_project(&origin, &thread, window, cx));
                })
            });
        });
        if let Some(id) = source {
            // Keep the source on the stack until setup succeeds so Back can
            // return to it. Drop it after the chat has moved the composer.
            cx.subscribe(&view, move |phone, _, _: &DraftMoved, _| {
                phone.screens.retain(|screen| screen.view.entity_id() != id);
            }).detach();
        }
        self.push(screen, Some(place), window, cx);
    }

    fn draft(&self, origin: &WeakEntity<ProjectScreen>, thread: &ThreadId, cx: &App) -> Option<Draft> {
        let screen = origin.upgrade()?;
        if self.screens.last()?.view.entity_id() != screen.entity_id() {
            return None;
        }
        let project = screen.read(cx);
        if project.shown_thread(cx).as_ref() != Some(thread) {
            return None;
        }
        let entry = project.chat_store()?.read(cx).listed_threads().find(|entry| &entry.id == thread && !entry.is_started())?;
        Some(Draft { view: project.chat_view()?.downgrade(), thread: thread.clone(), agent: entry.harness.clone() })
    }

    fn pick_project(&self, origin: &WeakEntity<ProjectScreen>, thread: &ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Place::Project { machine, project }) = self.place() else {
            return;
        };
        if self.draft(origin, thread, cx).is_none() {
            return;
        }
        let fleet = self.fleet.clone();
        let phone = cx.weak_entity();
        let title = format!("{} · {}", fleet.read(cx).connected(&machine).map_or("", |machine| machine.read(cx).name()), project.name);
        let picker = cx.new(|cx| {
            let input = cx.new(|cx| InputState::new(window, cx).input_action(TextInputAction::Search).placeholder("Search machines or projects…"));
            let changes = cx.subscribe(&input, |picker: &mut Picker, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    picker.filtered.clear();
                    cx.notify();
                }
            });
            cx.observe(&fleet, |_, _, cx| cx.notify()).detach();
            Picker {
                phone, fleet, origin: origin.clone(), thread: thread.clone(), machine, path: project.path,
                input, _changes: changes, folded: HashSet::new(), filtered: HashSet::new(),
            }
        });
        // Size for the initial list so typing or folding a group keeps the search field still.
        let height = picker.read(cx).initial_height(cx);
        bottom_sheet(window, cx, |_| {}, move |_, _| {
            let header = SheetHeader::new("Choose project", IconName::Folder).subtitle(Some(IconName::Monitor), title.clone());
            (header, height, picker.clone())
        });
    }
}

/// The projects of `machine` a thread can be in: all but the copies tests run on.
fn with_a_chat(machine: &Machine) -> impl Iterator<Item = &RemoteProjectInfo> {
    machine.connection().projects().iter().filter(|project| project.tests_of.is_none())
}

struct Picker {
    phone: WeakEntity<Phone>,
    fleet: Entity<Fleet>,
    origin: WeakEntity<ProjectScreen>,
    thread: ThreadId,
    machine: String,
    path: PathBuf,
    input: Entity<InputState>,
    _changes: Subscription,
    folded: HashSet<String>,
    filtered: HashSet<String>,
}

impl Picker {
    fn initial_height(&self, cx: &App) -> gpui_kit::Pixels {
        let fleet = self.fleet.read(cx);
        let mut height = px(80.);
        for machine in fleet.online(cx) {
            let projects = with_a_chat(machine).count();
            if projects > 0 {
                height += px(76. + 52. * projects as f32);
            }
        }
        height.clamp(px(220.), px(490.))
    }

    fn choose(&self, id: &str, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.fleet.read(cx).connected(id).cloned() else {
            return;
        };
        let Some(project) = machine.read(cx).connection().projects().iter().find(|project| project.path == path).cloned() else {
            return;
        };
        close_bottom_sheet(window, cx);
        if id == self.machine && self.path == path {
            return;
        }
        let _ = self.phone.update(cx, |phone, cx| {
            if let Some(draft) = phone.draft(&self.origin, &self.thread, cx) {
                phone.open_project(machine, project, Some(draft), window, cx);
            }
        });
    }

    fn project_row(&self, id: &str, project: &RemoteProjectInfo, duplicate: bool, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let selected = id == self.machine && project.path == self.path;
        let (id, path) = (id.to_owned(), project.path.clone());
        let accent = gpui_kit::Hsla::from(rgb(0x23dce3));
        let text = v_flex().flex_1().min_w_0()
            .child(div().truncate().child(project.name.clone()))
            .when(duplicate, |column| column.child(div().truncate().text_size(px(12.)).text_color(p.muted_foreground).child(path.display().to_string())));
        let row = button(format!("pick-project-{id}-{}", path.display()), sheet_row(), project.name.clone())
            .pl(px(32.)).gap(px(10.)).aria_selected(selected)
            .when(selected, |row| row.bg(accent.opacity(0.12)).font_weight(FontWeight::SEMIBOLD))
            .child(Icon::new(IconName::Folder).with_size(px(18.)).flex_none().when(selected, |icon| icon.text_color(accent)))
            .child(text)
            .when(selected, |row| row.child(Icon::new(IconName::Check).with_size(px(20.)).text_color(accent)));
        pressable(row, p, cx.listener(move |this, _, window, cx| {
            this.choose(&id, &path, window, cx);
        }))
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let query = self.input.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let fleet = self.fleet.read(cx);
        let mut machines = fleet.online(cx).collect::<Vec<_>>();
        machines.sort_by_key(|machine| machine.id() != self.machine);
        let mut groups = Vec::new();
        for machine in machines {
            let name = machine.name();
            let account = machine.profile().map_or_else(|| machine.address(cx), |profile| format!("{}@{}", profile.user, profile.host));
            let all = !searching || name.to_lowercase().contains(&query) || account.to_lowercase().contains(&query);
            let matching = with_a_chat(machine).filter(|project| all || project.name.to_lowercase().contains(&query)).collect::<Vec<_>>();
            if matching.is_empty() {
                continue;
            }
            let id = machine.id().to_owned();
            let folded = match searching {
                true => self.filtered.contains(&id),
                false => self.folded.contains(&id),
            };
            let arrow = match folded {
                true => IconName::ChevronRight,
                false => IconName::ChevronDown,
            };
            let heading = button(format!("pick-machine-{id}"), sheet_row(), name.to_owned()).gap(px(10.)).aria_expanded(!folded)
                .child(Icon::new(arrow).with_size(px(16.)).flex_none())
                .child(Icon::new(IconName::Monitor).with_size(px(20.)).flex_none())
                .child(v_flex().min_w_0().flex_1()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()))
                    .when(name != account, |column| column.child(div().truncate().text_size(px(13.)).text_color(p.muted_foreground).child(account))));
            let toggle = pressable(heading, &p, cx.listener(move |this, _, _, cx| {
                let folded = match searching {
                    true => &mut this.filtered,
                    false => &mut this.folded,
                };
                if !folded.remove(&id) {
                    folded.insert(id.clone());
                }
                cx.notify();
            }));
            let mut rows = vec![toggle];
            if !folded {
                let mut counts = HashMap::new();
                for project in &matching {
                    *counts.entry(&project.name).or_insert(0) += 1;
                }
                rows.extend(matching.into_iter().map(|project| self.project_row(machine.id(), project, counts[&project.name] > 1, &p, cx)));
            }
            groups.push(sheet_group(rows, cx));
        }
        sheet_body().text_color(p.foreground)
            .child(div().id("project-picker-search").test_support().child(Input::new(&self.input).large().cleanable(true)
                .prefix(Icon::new(IconName::Search).with_size(px(18.)))))
            .when(groups.is_empty(), |body| body.child(div().id("project-picker-empty").test_support().p_3().text_center()
                .text_color(p.muted_foreground).child("No projects found")))
            .children(groups)
    }
}
