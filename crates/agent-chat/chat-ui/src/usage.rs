//! What a thread has used, behind the ring beside the composer's model: how full its agent's
//! context is, the limits of the account's plan, and the thread's tokens and cost. In a
//! popover on a desktop and in a sheet on a phone.

use agent_chat_model::limits::{CLAUDE_USAGE_PAGE, EarlyReset, Limit, PlanLimits, reset_outcome};
use agent_chat_model::names::harness_name;
use agent_chat_model::reports::{arr, num, text, tokens};
use agent_chat_model::stats::ThreadStats;
use code_code_touch_kit::{SheetHeader, sheet_body, sheet_group, sheet_heading};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, EventEmitter, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
    canvas, div, point, prelude::FluentBuilder as _, px, relative,
};
use loft_protocol::{AgentInfoKind, HarnessId, Request, Response, ThreadId, ThreadStatus};
use serde_json::Value;

use crate::chat::{format_cost, short_tokens, thread_stats};
use crate::info_cards::category_color;
use crate::press::ClaimsPress as _;
use crate::spinner::Spinner;
use crate::store::AppStore;
use crate::theme::Palette;

/// The popover's width, and the height past which it scrolls.
const WIDTH: Pixels = px(340.);
const MAX_HEIGHT: Pixels = px(520.);

/// The lines a whole ring is drawn with.
const RING_STEPS: f32 = 64.;

/// How thick the ring is, as a part of its size.
const RING_WIDTH: f32 = 0.16;

/// The least of the ring that is colored once anything is used, so it can be seen.
const LEAST_ARC: f32 = 0.03;

/// The panel has nothing more to show: what was tapped is done.
pub(crate) struct Close;

/// A row whose details unfold under it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    /// What fills the context.
    Context,
    /// What used the week, by product.
    Week,
}

impl Fold {
    fn id(self) -> &'static str {
        match self {
            Fold::Context => "usage-context",
            Fold::Week => "usage-week",
        }
    }
}

/// An early reset the user is asked to confirm, or that is being used.
struct ResetAttempt {
    reset: EarlyReset,
    /// The attempt's own, kept while it is tried again so it uses one reset at most.
    key: String,
    running: bool,
}

/// An agent's answer: not here yet, or what it said, or why it said nothing.
type Answer<T> = Option<Result<T, String>>;

pub(crate) struct UsagePanel {
    store: Entity<AppStore>,
    thread_id: ThreadId,
    harness: HarnessId,
    /// The last the agent reported. The panel leaves the plan out until there are any.
    limits: Option<PlanLimits>,
    limits_loading: bool,
    /// What fills the context, asked for when it is unfolded.
    context: Answer<Value>,
    unfolded: Vec<Fold>,
    resetting: Option<ResetAttempt>,
    /// What came of the last early reset.
    reset_note: Option<String>,
    _thread_changes: Option<Subscription>,
}

impl EventEmitter<Close> for UsagePanel {}

/// A bar with its name and how much of it is used.
struct Gauge {
    label: String,
    value: String,
    fraction: Option<f32>,
    color: Hsla,
    note: Option<String>,
    fold: Option<(Fold, Vec<AnyElement>)>,
}

/// Rows under a heading.
struct Section {
    title: &'static str,
    rows: Vec<AnyElement>,
    /// Whether the heading has the button that asks the agent again.
    refreshes: bool,
}

impl UsagePanel {
    pub fn new(store: Entity<AppStore>, thread_id: ThreadId, harness: HarnessId, cx: &mut Context<Self>) -> Self {
        let thread = store.read(cx).threads.get(&thread_id).cloned();
        let thread_changes = thread.map(|thread| cx.observe(&thread, |_, _, cx| cx.notify()));
        let mut panel = Self {
            store,
            thread_id,
            harness,
            limits: None,
            limits_loading: false,
            context: None,
            unfolded: Vec::new(),
            resetting: None,
            reset_note: None,
            _thread_changes: thread_changes,
        };
        panel.load_limits(false, cx);
        panel
    }

    pub fn thread_id(&self) -> &ThreadId {
        &self.thread_id
    }

    pub fn sheet_title(&self) -> SheetHeader {
        SheetHeader::new("Usage", IconName::ChartPie).subtitle(None, self.account())
    }

    /// The agent, with the account's plan when it is known.
    fn account(&self) -> String {
        let agent = harness_name(&self.harness);
        match &self.limits {
            Some(PlanLimits { plan: Some(plan), .. }) => format!("{agent} · {plan}"),
            _ => agent.to_owned(),
        }
    }

    /// Whether the agent can say what fills its context, once it has any.
    fn itemizes_context(&self, stats: &ThreadStats) -> bool {
        stats.context.is_some() && matches!(self.harness.as_str(), HarnessId::CLAUDE | HarnessId::KIRO)
    }

    /// Ask the agent for the plan's limits, past the host's short memory of them if `refresh`.
    fn load_limits(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.limits_loading = true;
        let request = Request::PlanLimits { harness: self.harness.clone(), refresh };
        self.ask(request, report, cx, |panel, answer, _| {
            panel.limits_loading = false;
            if let Ok(info) = answer {
                panel.limits = Some(PlanLimits::read(&info)).filter(|limits| !limits.is_empty());
            }
        });
    }

    fn load_context(&mut self, cx: &mut Context<Self>) {
        let request = Request::AgentInfo { thread_id: self.thread_id.clone(), kind: AgentInfoKind::Context };
        self.ask(request, report, cx, |panel, answer, _| panel.context = Some(answer));
    }

    /// Send `request`, and do `then` with what `read` finds in its answer.
    fn ask<T: 'static>(
        &self,
        request: Request,
        read: fn(Response) -> Option<T>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        let client = self.store.read(cx).client();
        cx.spawn(async move |this, cx| {
            let answer = match client {
                Some(client) => match client.request(request).await {
                    Ok(answer) => read(answer).ok_or_else(|| "unexpected answer".to_owned()),
                    Err(error) => Err(error.message),
                },
                None => Err("not connected".to_owned()),
            };
            let _ = this.update(cx, |panel, cx| {
                then(panel, answer, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask the user whether `reset` is to be used.
    fn offer_reset(&mut self, reset: EarlyReset, cx: &mut Context<Self>) {
        self.resetting = Some(ResetAttempt { reset, key: uuid::Uuid::new_v4().to_string(), running: false });
        self.reset_note = None;
        cx.notify();
    }

    fn cancel_reset(&mut self, cx: &mut Context<Self>) {
        self.resetting = None;
        self.reset_note = None;
        cx.notify();
    }

    /// Use the reset the user confirmed.
    fn use_reset(&mut self, cx: &mut Context<Self>) {
        let Some(attempt) = self.resetting.as_mut().filter(|attempt| !attempt.running) else {
            return;
        };
        attempt.running = true;
        let request = Request::ResetLimits { harness: self.harness.clone(), credit: attempt.reset.id.clone(), key: attempt.key.clone() };
        let outcome = |answer| match answer {
            Response::LimitReset { outcome } => Some(outcome),
            _ => None,
        };
        self.ask(request, outcome, cx, |panel, answer, cx| match answer {
            Ok(outcome) => {
                panel.resetting = None;
                panel.reset_note = Some(reset_outcome(outcome).to_owned());
                panel.load_limits(true, cx);
            }
            Err(error) => {
                if let Some(attempt) = &mut panel.resetting {
                    attempt.running = false;
                }
                panel.reset_note = Some(format!("Couldn't reset the limits: {error}"));
            }
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_limits(true, cx);
        if self.unfolded.contains(&Fold::Context) {
            self.load_context(cx);
        }
    }

    fn toggle(&mut self, fold: Fold, cx: &mut Context<Self>) {
        if self.unfolded.contains(&fold) {
            self.unfolded.retain(|unfolded| *unfolded != fold);
        } else {
            self.unfolded.push(fold);
            if fold == Fold::Context {
                self.load_context(cx);
            }
        }
        cx.notify();
    }

    fn compact(&mut self, cx: &mut Context<Self>) {
        let id = self.thread_id.clone();
        self.store.update(cx, |store, cx| store.send_message(id, "/compact".into(), Vec::new(), cx));
        cx.emit(Close);
    }

    fn sections(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Section> {
        let mut stats = thread_stats(&self.store, &self.thread_id, cx).unwrap_or_default();
        if let (Some(context), Some(window)) = (&mut stats.context, self.itemized_window()) {
            context.window = Some(window);
        }
        let mut sections = vec![self.context_section(&stats, p, cx)];
        sections.extend(self.plan_sections(p, cx));
        sections.extend(thread_section(&stats, p));
        sections
    }

    /// The window the items of the context are parts of, once they are here: the total above
    /// them is told of the same one.
    fn itemized_window(&self) -> Option<u64> {
        let info = self.context.as_ref()?.as_ref().ok()?;
        info.get("maxTokens")?.as_u64().filter(|window| *window > 0)
    }

    fn context_section(&self, stats: &ThreadStats, p: &Palette, cx: &mut Context<Self>) -> Section {
        let fraction = stats.fraction();
        let gauge = Gauge {
            label: "Context window".to_owned(),
            value: fraction.map(|fraction| used(fraction * 100.)).unwrap_or_default(),
            fraction,
            color: context_color(fraction, p),
            note: Some(match stats.context {
                Some(context) => match context.window {
                    Some(window) => format!("{} of {} tokens", tokens(context.tokens as f64), tokens(window as f64)),
                    None => format!("{} tokens", tokens(context.tokens as f64)),
                },
                None => "Not reported yet".to_owned(),
            }),
            fold: self.itemizes_context(stats).then(|| (Fold::Context, self.context_items(p))),
        };
        let mut rows = vec![self.gauge(gauge, p, cx)];
        if stats.context.is_some() && crate::model_picker::can_compact(&self.harness) {
            rows.push(self.compact_row(p, cx));
        }
        Section { title: "Context", rows, refreshes: false }
    }

    /// What fills the context, as the agent sorts it, and under it what is left.
    fn context_items(&self, p: &Palette) -> Vec<AnyElement> {
        let info = match &self.context {
            None => return vec![waiting(&self.harness, p)],
            Some(Err(error)) => return vec![note(error.clone(), p)],
            Some(Ok(info)) => info,
        };
        let window = num(info, "maxTokens").max(1.);
        let share = |count: f64| format!("{} · {:.1}%", tokens(count), count / window * 100.);
        let categories = arr(info, "/categories");
        let mut items: Vec<AnyElement> = categories
            .iter()
            .filter(|category| num(category, "tokens") > 0. && kind_of(category) == "used")
            .map(|category| {
                let id = text(category, "id").unwrap_or("");
                let mark = div().flex_none().size(px(10.)).rounded(px(3.)).bg(category_color(id, "used", p));
                let name = text(category, "name").unwrap_or(id).to_owned();
                let value = share(num(category, "tokens"));
                h_flex().gap_2().items_center().child(mark).child(fact(name, value, p).flex_1().min_w_0()).into_any_element()
            })
            .collect();
        let left = left_of(&categories);
        if !left.is_empty() {
            let rows = left.into_iter().map(|(name, count)| small(p).child(h_flex().gap_2().child(div().flex_1().min_w_0().child(name)).child(share(count))));
            items.push(v_flex().pt_2().gap(px(6.)).border_t_1().border_color(p.border).children(rows).into_any_element());
        }
        items
    }

    fn compact_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let thread = self.store.read(cx).threads.get(&self.thread_id);
        let busy = thread.and_then(|thread| thread.read(cx).model.as_ref()).is_some_and(|model| model.thread.status != ThreadStatus::Idle);
        let about = format!("{} also compacts by itself when the context fills up.", harness_name(&self.harness));
        let button = action("usage-compact", "Compact now", p)
            .icon(IconName::FoldVertical)
            .disabled(busy)
            .tooltip(match busy {
                true => "Waits for the running turn to end",
                false => "Summarize the conversation so far (/compact)",
            })
            .on_click(cx.listener(|this, _, _, cx| this.compact(cx)));
        row(p).child(h_flex().gap_3().items_center().child(small(p).flex_1().min_w_0().child(about)).child(button)).into_any_element()
    }

    fn plan_sections(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Section> {
        let Some(limits) = &self.limits else {
            return Vec::new();
        };
        let gauges = |limits: &[Limit], cx: &mut Context<Self>| limits.iter().map(|limit| self.limit(limit, p, cx)).collect::<Vec<_>>();
        let fact_row = |name: &str, value: String| row(p).child(fact(name.to_owned(), value, p)).into_any_element();
        let mut plan = gauges(&limits.current, cx);
        plan.extend(limits.credits.clone().map(|credits| fact_row("Credits", credits)));
        let weekly = gauges(&limits.weekly, cx);
        let resets = self.reset_rows(&limits.resets, p, cx);
        let mut sections: Vec<Section> = [("Plan usage", plan), ("Weekly limits", weekly), ("Limit resets", resets)]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| Section { title, rows, refreshes: false })
            .collect();
        if let Some(first) = sections.first_mut() {
            first.refreshes = true;
        }
        sections
    }

    /// The early resets the account has, the one to be used with its confirmation. Claude's are
    /// on its own page.
    fn reset_rows(&self, resets: &[EarlyReset], p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = match &self.resetting {
            Some(attempt) => vec![self.confirm_reset(attempt, p, cx)],
            None => resets.iter().enumerate().map(|(ix, reset)| {
                let chosen = reset.clone();
                let button = action(SharedString::from(format!("usage-reset-{ix}")), "Reset", p)
                    .on_click(cx.listener(move |this, _, _, cx| this.offer_reset(chosen.clone(), cx)));
                offer(reset.title.clone(), reset.note.clone(), button, p)
            }).collect(),
        };
        if self.harness.as_str() == HarnessId::CLAUDE {
            let button = action("usage-claude-page", "Open claude.ai", p).on_click(|_, _, cx| cx.open_url(CLAUDE_USAGE_PAGE));
            rows.push(offer("Resets and offers".to_owned(), Some("Claude shows them only on its own page.".to_owned()), button, p));
        }
        rows.extend(self.reset_note.clone().map(|text| row(p).child(note(text, p)).into_any_element()));
        rows
    }

    fn confirm_reset(&self, attempt: &ResetAttempt, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let cancel = action("usage-reset-cancel", "Cancel", p).disabled(attempt.running).on_click(cx.listener(|this, _, _, cx| this.cancel_reset(cx)));
        let confirm = action("usage-reset-confirm", "Reset now", p).loading(attempt.running).on_click(cx.listener(|this, _, _, cx| this.use_reset(cx)));
        row(p)
            .child(div().text_color(p.foreground).child(format!("Use “{}”?", attempt.reset.title)))
            .child(note("Your limits start again now. A used reset can't be taken back.".to_owned(), p))
            .child(h_flex().gap_2().justify_end().child(cancel).child(confirm))
            .into_any_element()
    }

    fn limit(&self, limit: &Limit, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let shares = limit.shares.iter().map(|(name, share)| fact(name.clone(), percent(*share), p).into_any_element()).collect();
        let gauge = Gauge {
            label: limit.label.clone(),
            value: used(limit.used),
            fraction: Some(limit.used / 100.),
            color: if limit.warn { p.warning } else { p.accent },
            note: limit.note.clone(),
            fold: (!limit.shares.is_empty()).then_some((Fold::Week, shares)),
        };
        self.gauge(gauge, p, cx)
    }

    fn gauge(&self, gauge: Gauge, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let fold = gauge.fold.as_ref().map(|(fold, _)| *fold);
        let unfolded = fold.is_some_and(|fold| self.unfolded.contains(&fold));
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().truncate().text_color(p.foreground).child(gauge.label))
            .child(div().flex_none().text_color(p.muted_foreground).child(gauge.value))
            .when(fold.is_some(), |head| {
                let arrow = if unfolded { IconName::ChevronUp } else { IconName::ChevronDown };
                head.child(Icon::new(arrow).size(icon_size(p)).text_color(p.muted_foreground))
            });
        let content = row(p)
            .child(head)
            .children(gauge.fraction.map(|fraction| meter(fraction, gauge.color, p)))
            .children(gauge.note.map(|text| note(text, p)));
        let Some((fold, details)) = gauge.fold else {
            return content.into_any_element();
        };
        content
            .when(unfolded, |content| content.child(v_flex().pt_1().gap(px(6.)).children(details)))
            .id(fold.id())
            .cursor_pointer()
            .claims_press()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, cx)))
            .test_support()
            .into_any_element()
    }

    /// The button that asks the agent for the limits again, turning while it is asked.
    fn refresh_button(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        if self.limits_loading {
            return Spinner::new().with_size(icon_size(p)).color(p.muted_foreground).into_any_element();
        }
        Button::new("usage-refresh")
            .cursor_pointer()
            .custom(p.ghost)
            .xsmall()
            .when(p.phone, |button| button.size(p.touch))
            .child(Icon::new(IconName::RotateCw).size(icon_size(p)))
            .tooltip("Refresh")
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .into_any_element()
    }

    fn render_sheet(&self, sections: Vec<Section>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        sheet_body()
            .children(sections.into_iter().flat_map(|section| {
                let refresh = section.refreshes.then(|| self.refresh_button(p, cx));
                let heading = sheet_heading(section.title, None, cx).child(div().flex_1()).children(refresh);
                [heading.into_any_element(), sheet_group(section.rows, cx).into_any_element()]
            }))
            .into_any_element()
    }

    fn render_popover(&self, sections: Vec<Section>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let title = h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child("Usage"))
            .child(small(p).child(self.account()));
        v_flex()
            .id("usage-panel").test_support()
            .w(WIDTH)
            .max_h(MAX_HEIGHT)
            .overflow_y_scroll()
            .text_sm()
            .child(title)
            .children(sections.into_iter().map(|section| {
                let refresh = section.refreshes.then(|| self.refresh_button(p, cx));
                let heading = h_flex().h(px(24.)).px_3().items_center().child(small(p).flex_1().child(section.title)).children(refresh);
                v_flex().py_1().border_t_1().border_color(p.border).child(heading).children(section.rows)
            }))
            .into_any_element()
    }
}

impl Render for UsagePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let sections = self.sections(&p, cx);
        match p.phone {
            true => self.render_sheet(sections, &p, cx),
            false => self.render_popover(sections, &p, cx),
        }
    }
}

/// What the thread has cost so far, once it has.
fn thread_section(stats: &ThreadStats, p: &Palette) -> Option<Section> {
    let total = stats.total();
    let mut rows = Vec::new();
    if total > 0 {
        let split = [(stats.input, "input"), (stats.cache_read, "cached"), (stats.cache_write, "cache write"), (stats.output, "output")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| format!("{} {what}", short_tokens(count)))
            .collect::<Vec<_>>()
            .join(" · ");
        rows.push(row(p).child(fact("Tokens used".to_owned(), short_tokens(total), p)).child(note(split, p)).into_any_element());
    }
    if let Some(cost) = stats.cost {
        let label = if stats.estimated { "Cost (API estimate)" } else { "Cost" };
        rows.push(row(p).child(fact(label.to_owned(), format_cost(cost), p)).into_any_element());
    }
    (!rows.is_empty()).then_some(Section { title: "This thread", rows, refreshes: false })
}

/// What an agent answers when asked for a report.
fn report(answer: Response) -> Option<Value> {
    match answer {
        Response::AgentInfo { info } => Some(info),
        _ => None,
    }
}

fn action(id: impl Into<ElementId>, label: &'static str, p: &Palette) -> Button {
    Button::new(id).flex_none().cursor_pointer().outline().label(label).map(|button| match p.phone {
        true => button.h(p.touch).rounded_full(),
        false => button.xsmall(),
    })
}

/// Something the user may do, with what there is to know of it and its button.
fn offer(title: String, about: Option<String>, button: Button, p: &Palette) -> AnyElement {
    let words = v_flex().flex_1().min_w_0().child(div().text_color(p.foreground).child(title)).children(about.map(|text| note(text, p)));
    row(p).child(h_flex().gap_3().items_center().child(words).child(button)).into_any_element()
}

/// What a category of the context's report is: `used`, `free`, `buffer` or `deferred`.
fn kind_of(category: &Value) -> &str {
    text(category, "kind").unwrap_or("used")
}

/// The parts of the context nothing fills, with their tokens: what is free, and what is kept
/// for compacting when the agent compacts by itself.
fn left_of(categories: &[&Value]) -> Vec<(&'static str, f64)> {
    let count = |kind: &str| categories.iter().filter(|category| kind_of(category) == kind).map(|category| num(category, "tokens")).sum::<f64>();
    let (free, kept) = (count("free"), count("buffer"));
    let free_name = if kept > 0. { "Free until it compacts" } else { "Free" };
    [(free_name, free), ("Kept for compacting", kept)].into_iter().filter(|(_, count)| *count > 0.).collect()
}

fn row(p: &Palette) -> gpui_kit::Div {
    v_flex().w_full().map(|row| match p.phone {
        true => row.px(px(16.)).py(px(12.)).gap(px(8.)),
        false => row.px_3().py(px(6.)).gap(px(6.)),
    })
}

/// The side of the arrows and of the refresh button's icon.
fn icon_size(p: &Palette) -> Pixels {
    if p.phone { px(18.) } else { px(12.) }
}

/// Text that explains, smaller than the rows' own.
fn small(p: &Palette) -> gpui_kit::Div {
    div().text_color(p.muted_foreground).map(|text| match p.phone {
        true => code_code_touch_kit::sheet_detail(text),
        false => text.text_xs(),
    })
}

fn note(text: String, p: &Palette) -> AnyElement {
    small(p).child(text).into_any_element()
}

fn waiting(harness: &HarnessId, p: &Palette) -> AnyElement {
    let asking = small(p).child(format!("Asking {}…", harness_name(harness)));
    h_flex().gap_2().items_center().child(Spinner::new().xsmall().color(p.muted_foreground)).child(asking).into_any_element()
}

/// A name with its value at the other end.
fn fact(name: String, value: String, p: &Palette) -> gpui_kit::Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(div().flex_1().min_w_0().truncate().text_color(p.foreground).child(name))
        .child(div().flex_none().text_color(p.muted_foreground).child(value))
}

/// The part of a bar that isn't filled.
fn track(p: &Palette) -> Hsla {
    p.foreground.opacity(0.12)
}

fn meter(fraction: f32, color: Hsla, p: &Palette) -> AnyElement {
    let fill = div().h_full().rounded_full().w(relative(fraction.clamp(0., 1.))).bg(color);
    div().h(px(6.)).w_full().rounded_full().overflow_hidden().bg(track(p)).child(fill).into_any_element()
}

fn percent(value: f32) -> String {
    match value {
        value if value > 0. && value < 1. => "<1%".to_owned(),
        value => format!("{}%", value.round() as i64),
    }
}

fn used(value: f32) -> String {
    format!("{} used", percent(value))
}

/// The accent, amber past 75%, red past 90% (as when the agent is about
/// to compact by itself).
fn context_color(fraction: Option<f32>, p: &Palette) -> Hsla {
    match fraction {
        Some(fraction) if fraction >= 0.9 => p.danger,
        Some(fraction) if fraction >= 0.75 => p.warning,
        _ => p.accent,
    }
}

/// How full the context of the thread `id` is, in words.
pub(crate) fn context_summary(store: &Entity<AppStore>, id: &ThreadId, cx: &App) -> SharedString {
    let stats = thread_stats(store, id, cx).unwrap_or_default();
    match (stats.fraction(), stats.context) {
        (Some(fraction), _) => format!("Context {} full", percent(fraction * 100.)).into(),
        (None, Some(context)) => format!("Context {} tokens", short_tokens(context.tokens)).into(),
        (None, None) => "Usage".into(),
    }
}

/// A ring whose border is colored clockwise from the top, as far as the context of the thread
/// `id` is full.
pub(crate) fn context_ring(store: &Entity<AppStore>, id: &ThreadId, size: Pixels, p: &Palette, cx: &App) -> AnyElement {
    let fraction = thread_stats(store, id, cx).and_then(|stats| stats.fraction());
    let (color, track) = (context_color(fraction, p), p.foreground.opacity(0.25));
    let filled = fraction.filter(|fraction| *fraction > 0.).map(|fraction| fraction.clamp(LEAST_ARC, 1.));
    let width = size * RING_WIDTH;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = (bounds.size.width.min(bounds.size.height) - width) / 2.;
            let on_ring = |turn: f32| {
                let angle = turn * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                point(center.x + radius * angle.cos(), center.y + radius * angle.sin())
            };
            let mut arc = |end: f32, color: Hsla| {
                let steps = (end * RING_STEPS).ceil().max(1.) as usize;
                let mut path = PathBuilder::stroke(width);
                path.move_to(on_ring(0.));
                for step in 1..=steps {
                    path.line_to(on_ring(end * step as f32 / steps as f32));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            arc(1., track);
            if let Some(end) = filled {
                arc(end, color);
            }
        },
    )
    .size(size)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_is_left_of_the_context_is_told_apart_from_what_fills_it() {
        let used = json!({ "id": "messages", "tokens": 145_700, "kind": "used" });
        let later = json!({ "id": "mcp_tools_deferred", "tokens": 223, "kind": "deferred" });
        let kept = json!({ "id": "autocompact_buffer", "tokens": 33_000, "kind": "buffer" });
        let free = json!({ "id": "free_space", "tokens": 195_400, "kind": "free" });
        assert_eq!(left_of(&[&used, &later, &kept, &free]), [("Free until it compacts", 195_400.), ("Kept for compacting", 33_000.)]);
        assert_eq!(left_of(&[&used, &free]), [("Free", 195_400.)]);
        assert!(left_of(&[&used]).is_empty());
    }
}
