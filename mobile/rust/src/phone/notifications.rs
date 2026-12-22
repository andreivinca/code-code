//! In-app requests across all connected machines. The host owns the request.
//! Dismissing a banner only hides it here and never sends an answer.

use std::path::Path;
use std::time::Duration;

use agent_chat_ui::store::request_in;
use code_code_core::paths::same_path;
use code_code_touch_kit::swipe_up_to_dismiss;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, Window, deferred, div, px,
};
use gpui_kit_material::components::{ButtonSize, ButtonVariant, MaterialButton, TileScale};
use gpui_material_symbols::Symbol;
use loft_protocol::{DecisionKind, Request, RequestKind, RuntimeRequest};

use super::{Phone, colors::Palette, lead_folder, project::ProjectScreen, ui};
use crate::machine::Connection;
use crate::profiles::Place;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Sending,
    Failed,
    Dismissed,
}

#[derive(PartialEq)]
pub(super) struct Notice {
    key: SharedString,
    place: Place,
    source: SharedString,
    title: SharedString,
    preview: SharedString,
    request: RuntimeRequest,
    state: State,
}

fn approvals(request: &RuntimeRequest) -> impl Iterator<Item = DecisionKind> + '_ {
    let permission = matches!(request.kind, RequestKind::ToolApproval | RequestKind::FileChangeApproval);
    [DecisionKind::AllowOnce, DecisionKind::AllowSession].into_iter()
        .filter(move |option| permission && request.options.contains(option))
}

fn summary(request: &RuntimeRequest) -> SharedString {
    let input = &request.detail["input"];
    let text = match request.kind {
        RequestKind::Question => request.detail["questions"][0]["question"].as_str(),
        RequestKind::Plan => None,
        RequestKind::FileChangeApproval => input["file_path"].as_str(),
        RequestKind::ToolApproval => input["command"].as_str(),
    };
    // The full command or question stays in chat. Don't lay out an entire
    // multi-line script for a single line of preview.
    let text = text.filter(|s| !s.trim().is_empty()).unwrap_or(&request.title);
    let mut chars = text.trim().chars();
    let mut line: String = chars.by_ref().take(160).map(|c| if c.is_control() {
        ' '
    } else {
        c
    }).collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line.into()
}

impl Phone {
    /// Keep a stable order even if the hosts deliver snapshots in different orders.
    pub(super) fn refresh_notices(&mut self, cx: &mut Context<Self>) {
        let fleet = self.fleet.read(cx);
        let chats = fleet.chats().borrow();
        let agents = &self.home.read(cx).agents;
        let mut notices = Vec::new();
        for profile in fleet.profiles().machines() {
            let id = &profile.id;
            let Some(machine) = fleet.connected(id) else {
                continue;
            };
            let Connection::Connected { session, projects } = machine.read(cx).connection() else {
                continue;
            };
            let Some(store) = agents.store(id) else {
                continue;
            };
            let store = store.read(cx);
            for request in store.pending_requests() {
                if chats.dismissed(id, request.id.as_str()) {
                    continue;
                }
                let Some(thread) = store.workspace.thread(&request.thread_id) else {
                    continue;
                };
                let Some(folder) = store.workspace.projects.iter().find(|p| p.id == thread.project_id) else {
                    continue;
                };
                let root = Path::new(&folder.root_path);
                let project = projects.iter().find(|p| {
                    same_path(root, &p.dir) && thread.belongs_to_project(&p.path.to_string_lossy(), Some(&p.kind))
                });
                let (name, place) = if let Some(project) = project {
                    (project.name.as_str(), Place::Project { machine: id.clone(), project: project.clone() })
                } else if let Some(home) = lead_folder(session)
                    && thread.belongs_to_lead() && same_path(root, Path::new(&home))
                {
                    ("Lead", Place::Lead { machine: id.clone(), home })
                } else {
                    continue;
                };
                let key = SharedString::from(format!("{id}/{}/{}", thread.id, request.id));
                let state = self.notices.iter().find(|n| n.key == key && n.request == *request).map_or(State::Ready, |n| n.state);
                notices.push(Notice {
                    key, place, source: format!("{name} · {}", profile.name).into(),
                    title: thread.title.clone().into(), preview: summary(request), request: request.clone(), state,
                });
            }
        }
        drop(chats);
        notices.sort_by(|a, b| a.request.opened_at_ms.cmp(&b.request.opened_at_ms).then(a.key.cmp(&b.key)));
        if notices != self.notices {
            self.notices = notices;
            cx.notify();
        }
    }

    fn open_notice(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notice) = self.notices.iter().find(|n| n.key == *key && n.state != State::Dismissed) else {
            return;
        };
        let (place, thread) = (notice.place.clone(), notice.request.thread_id.clone());
        self.dismiss_notice(key, cx);
        if window.has_active_dialog(cx) {
            window.close_all_dialogs(cx);
        }
        if code_code_touch_kit::has_bottom_sheet(window, cx) {
            code_code_touch_kit::close_bottom_sheet(window, cx);
        }
        self.show_thread(place, thread, window, cx);
    }

    fn approve_notice(&mut self, key: &SharedString, decision: DecisionKind, cx: &mut Context<Self>) {
        let Some(n) = self.notices.iter_mut().find(|n| n.key == *key && n.state == State::Ready) else {
            return;
        };
        let Some(store) = self.home.read(cx).agents.store(n.place.machine()).cloned() else {
            return;
        };
        // Recheck the live host and the exact options of the displayed request.
        if !approvals(&n.request).any(|d| d == decision) || !store.read(cx).pending_requests().any(|r| r == &n.request) {
            return;
        }
        let body = Request::RespondRequest {
            thread_id: n.request.thread_id.clone(), request_id: n.request.id.clone(), decision, reply: None,
        };
        n.state = State::Sending;
        let key = key.clone();
        cx.notify();
        request_in(&store, body, cx, move |phone, result, cx| {
            if let Some(n) = phone.notices.iter_mut().find(|n| n.key == key && n.state == State::Sending) {
                n.state = if result.is_ok() {
                    State::Dismissed
                } else {
                    State::Failed
                };
                cx.notify();
            }
        });
    }

    fn dismiss_notice(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        if let Some(n) = self.notices.iter_mut().find(|n| n.key == *key) {
            n.state = State::Dismissed;
            if let Err(err) = self.fleet.read(cx).chats().borrow_mut().dismiss(n.place.machine(), n.request.id.as_str()) {
                tracing::warn!("couldn't save dismissed notification: {err:#}");
            }
            cx.notify();
        }
    }

    /// Overlay the current screen without moving its content.
    pub(super) fn notification(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> (Pixels, Option<AnyElement>) {
        // Filter at render time so navigating away can reveal a still-open
        // request without waiting for another event from the host.
        let shown = self.screens.last().and_then(|screen| {
            let machine = screen.place.as_ref()?.machine();
            let project = screen.view.clone().downcast::<ProjectScreen>().ok()?;
            Some((machine, project.read(cx).shown_thread(cx)?))
        });
        let mut pending = self.notices.iter().filter(|n| {
            n.state != State::Dismissed && !shown.as_ref().is_some_and(|(machine, thread)| {
                *machine == n.place.machine() && *thread == n.request.thread_id
            })
        });
        let Some(n) = pending.next() else {
            self.notice_timer = None;
            return (px(0.), None);
        };
        // Start only when visible. Dropping the task cancels the previous timer.
        if self.notice_timer.as_ref().is_none_or(|(key, _)| key != &n.key) {
            let key = n.key.clone();
            self.notice_timer = Some((key.clone(), cx.spawn(async move |phone, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = phone.update(cx, |phone, cx| phone.dismiss_notice(&key, cx));
            })));
        }
        let count = pending.count() + 1;
        let kind = match n.request.kind {
            RequestKind::Question => "Question",
            RequestKind::Plan => "Review plan",
            _ => "Permission",
        };
        let heading = if count > 1 {
            format!("{kind} (1/{count})")
        } else {
            kind.to_owned()
        };
        let detail = match n.state {
            State::Failed => "Approval failed. Tap to review in chat.".into(),
            State::Sending => "Sending approval…".into(),
            _ => n.preview.clone(),
        };
        let open = n.key.clone();
        let body = TileScale::Compact.button("request-open", [true; 4])
            .accessibility_label(format!("{heading}, {}, {}, {detail}", n.source, n.title))
            .flex_1().min_w_0().min_h(px(68.)).h(px(68.)).px(px(12.)).py_0().bg(p.elevated)
            .child(v_flex().flex_1().min_w_0().line_height(px(19.))
                .child(h_flex().gap(px(6.)).text_size(px(12.))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(p.warning).child(heading))
                    .child(div().flex_1().min_w_0().truncate().child(n.source.clone())))
                .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(n.title.clone()))
                .child(div().truncate().text_size(px(13.)).child(detail)))
            .on_click(cx.listener(move |phone, _, window, cx| phone.open_notice(&open, window, cx)));
        let dismiss = n.key.clone();
        let close = ui::round_button("request-dismiss", Symbol::CLOSE, "Dismiss notification", p.elevated)
            .size(p.touch).button_size(ButtonSize::ExtraSmall)
            .on_click(cx.listener(move |phone, _, _, cx| phone.dismiss_notice(&dismiss, cx)));
        let mut card = v_flex().id(n.key.clone()).rounded(px(18.)).bg(p.elevated)
            .child(h_flex().items_center().pr(px(4.)).child(body).child(close));
        let mut height = px(68.);
        if n.state != State::Failed && approvals(&n.request).next().is_some() {
            let buttons = approvals(&n.request).map(|decision| {
                let (id, label, variant) = match decision {
                    DecisionKind::AllowOnce => ("request-allow", "Allow once", ButtonVariant::Filled),
                    _ => ("request-session", "Allow for session", ButtonVariant::Tonal),
                };
                let key = n.key.clone();
                MaterialButton::new(id).variant(variant).button_size(ButtonSize::ExtraSmall)
                    .disabled(n.state == State::Sending).accessibility_label(label).child(label)
                    .on_click(cx.listener(move |phone, _, _, cx| phone.approve_notice(&key, decision, cx)))
            });
            card = card.child(h_flex().h(px(48.)).items_center().justify_end().px(px(8.)).gap(px(6.)).children(buttons));
            height += px(48.);
        }
        let key = n.key.clone();
        let surface = swipe_up_to_dismiss(
            key.clone(), height, card.size_full(),
            cx.listener(move |phone, _, _, cx| phone.dismiss_notice(&key, cx)),
            window, cx,
        );
        let banner = div().absolute().top(px(6.)).left(px(8.)).right(px(8.)).h(height)
            .child(deferred(surface).with_priority(100));
        (height + px(12.), Some(banner.into_any_element()))
    }
}
