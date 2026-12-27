//! What waits for the user on all the connected machines, the oldest first: permissions,
//! answered here, and questions and plans, answered in their chats. A request stays until
//! it is answered, on whichever device. Under them, how to hear of them while code-code is
//! closed.

use agent_chat_ui::theme::relative_time;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, FontWeight, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString, Styled as _, Window, div, px};
use gpui_kit_material::components::TileScale;

use super::agents::AgentWatch;
use super::colors::Palette;
use super::notifications::approval_row;
use super::ntfy::Ntfy;
use super::requests::{Requests, Waiting};
use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;

/// The most lines of what a request asks: its chat has it whole.
const PREVIEW_LINES: usize = 3;

pub(super) struct InboxScreen {
    requests: Entity<Requests>,
    agents: Entity<AgentWatch>,
    ntfy: Entity<Ntfy>,
    scroll: ScrollHandle,
}

impl EventEmitter<Ask> for InboxScreen {}

impl PhoneScreen for InboxScreen {}

impl InboxScreen {
    pub fn new(fleet: Entity<Fleet>, requests: Entity<Requests>, agents: Entity<AgentWatch>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&requests, |_, _, cx| cx.notify()).detach();
        cx.observe(&agents, |_, _, cx| cx.notify()).detach();
        let ntfy = cx.new(|cx| Ntfy::new(fleet, agents.clone(), window, cx));
        Self { requests, agents, ntfy, scroll: ScrollHandle::new() }
    }

    /// The card of `waiting`, which opens its thread.
    fn card(&self, waiting: &Waiting, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("inbox-{}", waiting.key);
        let (kind, detail) = (waiting.kind(), waiting.detail());
        let started_by = waiting.started_by.as_ref().map(|title| ui::detail(format!("Started by {title}"), p.muted_foreground).truncate());
        let key = waiting.key.clone();
        let body = TileScale::Compact.button(SharedString::from(id.clone()), [true; 4])
            .accessibility_label(format!("{kind}, {}, {}, {detail}", waiting.source, waiting.title))
            .w_full().px(px(12.)).py(px(10.)).bg(p.elevated)
            .child(v_flex().flex_1().min_w_0().line_height(px(19.))
                .child(h_flex().gap(px(6.)).text_size(px(12.))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(p.warning).child(kind))
                    .child(div().flex_1().min_w_0().truncate().child(waiting.source.clone()))
                    .child(div().flex_none().text_color(p.muted_foreground).child(relative_time(waiting.request.opened_at_ms))))
                .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(waiting.title.clone()))
                .children(started_by)
                .child(div().w_full().whitespace_normal().line_clamp(PREVIEW_LINES).text_size(px(13.)).child(detail)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Ask::Request(key.clone()))));
        let approvals = approval_row(&id, waiting, &self.requests, cx);
        v_flex().flex_none().rounded(px(18.)).bg(p.elevated).child(body).children(approvals).into_any_element()
    }
}

impl Render for InboxScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let open: Vec<_> = self.requests.read(cx).open().cloned().collect();
        let nothing = open.is_empty().then(|| div().text_color(p.muted_foreground).child("Nothing waits for you."));
        let cards: Vec<_> = open.iter().map(|waiting| self.card(waiting, &p, cx)).collect();
        let unheard = self.agents.read(cx).unheard(cx);
        let missing = (!unheard.is_empty()).then(|| ui::detail(format!("Not connected, so not listed here: {}.", unheard.join(", ")), p.muted_foreground));
        let body = v_flex().px(p.gutter).pt_2().pb_6().gap_2().children(nothing).children(cards).children(missing).child(self.ntfy.clone());
        ui::list_screen("inbox", ui::header(Some(ui::back(cx)), "Waiting for you", None, &p), body, &self.scroll)
    }
}
