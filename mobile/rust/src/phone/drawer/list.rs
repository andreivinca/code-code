//! The threads of the drawer, active then closed, as the search narrows them. An active
//! thread another one started is on a branch under it.

use std::collections::HashMap;

use agent_chat_ui::active::{DOT_SIZE, dot};
use agent_chat_ui::brand::agent_logo;
use agent_chat_ui::chat::{Family, ThreadSearch, families};
use agent_chat_ui::renaming::ThreadMenu as _;
use agent_chat_ui::spinner::Spinner;
use agent_chat_ui::theme::Palette;
use code_code_touch_kit::{BRANCH_LINE, Branch, TOUCH_TARGET, tree};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit_material::color::ColorRole;
use gpui_kit_material::components::{ButtonSize, IconButton, TileScale};
use gpui_kit_material::theme::color;
use gpui_material_symbols::Symbol;

use super::Row;
use super::git::GitWatch;
use crate::phone::{Phone, colors, ui};

/// The height of a thread's row, and the space before its dot.
const ROW_HEIGHT: Pixels = px(60.);
const ROW_INSET: Pixels = px(12.);

/// The space between a thread's dot and the line to the threads it started.
const DOT_CLEARANCE: Pixels = px(4.);

/// The agent's logo before a thread's title.
const LOGO_SIZE: Pixels = px(16.);

/// The list stays mounted during a drag and its settling animation.
#[derive(IntoElement)]
pub(super) struct ThreadList(pub Entity<Phone>);

impl RenderOnce for ThreadList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let drawer = &self.0.read(cx).drawer;
        let p = Palette::of(cx);
        let search = drawer.search.as_ref().expect("mounted drawer has search");
        let query = search.query(cx);
        let found = |row: &&Row| ThreadSearch::matches(&query, &row.thread.title, &row.chat.title);
        let mut items: Vec<_> = drawer.loading.iter().enumerate().map(|(ix, machine)| loading_row(ix, machine, &p)).collect();
        for (ix, section) in drawer.active.iter().enumerate() {
            let rows: Vec<_> = section.rows.iter().filter(found).collect();
            if rows.is_empty() {
                continue;
            }
            items.extend(section.heading.clone().map(|title| heading(ix, title, &p)));
            let families = families(rows, |row| (&row.thread.id, row.thread.started_by.as_ref()));
            items.extend(families.iter().map(|family| self.family(family, &drawer.git, &p, cx)));
        }
        let closed: Vec<_> = drawer.closed.iter().filter(found).collect();
        if !closed.is_empty() {
            items.push(ui::section("Closed threads", &colors::Palette::of(cx)).flex_none().into_any_element());
            items.extend(closed.iter().take(search.limit()).map(|row| self.closed_row(row, &p)));
        }
        if closed.len() > search.limit() {
            items.push(self.load_more());
        }
        if items.is_empty() {
            items.push(ui::note("No threads found", p.muted_foreground, &colors::Palette::of(cx)).into_any_element());
        }
        v_flex()
            .id(("active-thread-list", drawer.grouping as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(search.scroll())
            .restrict_scroll_to_axis()
            .px(px(8.))
            .pb(px(12.))
            .children(items)
    }
}

impl ThreadList {
    /// Has the phone do `action` when clicked.
    fn on_click(&self, action: impl Fn(&mut Phone, &mut Window, &mut Context<Phone>) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let phone = self.0.downgrade();
        move |_, window, cx| {
            let _ = phone.update(cx, |phone, cx| action(phone, window, cx));
        }
    }

    /// The row of an active thread, with those of the threads it started on branches under it.
    fn family(&self, family: &Family<&Row>, git: &HashMap<String, GitWatch>, p: &Palette, cx: &App) -> AnyElement {
        let row = self.active_row(family.row, git.get(family.row.machine()), p, cx);
        if family.children.is_empty() {
            return row;
        }
        let branches = family.children.iter().map(|child| Branch { content: self.family(child, git, p, cx), row_height: ROW_HEIGHT }).collect();
        let line_inset = ROW_INSET + (px(DOT_SIZE) - BRANCH_LINE) / 2.;
        let rise = (ROW_HEIGHT - px(DOT_SIZE)) / 2. - DOT_CLEARANCE;
        v_flex().flex_none().child(row).child(tree(branches, rise, color(ColorRole::SURFACE_CONTAINER_LOW).into(), p.muted_foreground).ml(line_inset)).into_any_element()
    }

    /// The row of an active thread: how it stands, its branch and how many files it
    /// changed, as `git` read them, and the button that closes it.
    fn active_row(&self, row: &Row, git: Option<&GitWatch>, p: &Palette, cx: &App) -> AnyElement {
        let state = row.thread.state;
        let title = SharedString::from(&row.thread.title);
        let branch = git.and_then(|git| git.branch(&row.chat.place, &row.thread.id, cx)).unwrap_or("—").to_owned();
        let count = git.and_then(|git| git.changed_files(&row.thread.id));
        let changes = match count {
            Some(1) => "1 file changed".to_owned(),
            Some(n) => format!("{n} files changed"),
            None => "—".to_owned(),
        };
        let details = format!("{branch}, {changes}");
        let description = match row.thread.says() {
            Some(status) => format!("{status}, {details}"),
            None => details,
        };
        let (opened, closed) = (row.key.clone(), row.key.clone());
        let open = TileScale::Compact
            .button(part(row, "active-threads"), [true; 4])
            .accessibility_label(title.clone())
            .aria_description(description)
            .aria_selected(state.shown)
            .min_h(ROW_HEIGHT).h(ROW_HEIGHT).flex_1().min_w_0()
            .py_0().pl(ROW_INSET).pr(px(4.)).gap(px(12.))
            .rounded_full()
            .bg(gpui_kit::transparent_black())
            .child(dot(state, p))
            .children(agent_logo(&row.thread.harness, LOGO_SIZE, p))
            .child(v_flex().min_w_0().flex_1().gap(px(2.))
                .child(div().id(part(row, "drawer-title")).test_support().truncate().text_size(px(14.)).when_some(row.thread.state.lead, |title, of| title.text_color(p.lead_color(of))).child(title.clone()))
                .child(h_flex().gap(px(8.)).text_size(px(12.)).text_color(p.muted_foreground)
                    .child(div().id(part(row, "drawer-branch")).test_support().min_w_0().flex_1().truncate().child(branch))
                    .child(h_flex().id(part(row, "drawer-changes")).test_support().flex_none().items_center().gap(px(4.))
                        .child(Icon::new(IconName::GitCompare).xsmall())
                        .child(count.map_or_else(|| "—".to_owned(), |count| count.to_string())))))
            .on_click(self.on_click(move |phone, window, cx| phone.select_thread(&opened, window, cx)));
        let close = IconButton::new(part(row, "drawer-close-thread"), Symbol::CLOSE, format!("Close thread {title}"))
            .button_size(ButtonSize::ExtraSmall).size(TOUCH_TARGET).min_h(TOUCH_TARGET).flex_none()
            .on_click(self.on_click(move |phone, window, cx| phone.close_drawer_thread(&closed, window, cx)));
        let background = if state.shown {
            p.selected
        } else {
            gpui_kit::transparent_black()
        };
        let content = h_flex().flex_none().items_center().rounded_full().bg(background).child(open).child(close);
        self.with_menu(row, content)
    }

    /// The row of a thread active no longer, and the chat it is of.
    fn closed_row(&self, row: &Row, p: &Palette) -> AnyElement {
        let (title, chat, key) = (SharedString::from(&row.thread.title), SharedString::from(&row.chat.title), row.key.clone());
        let content = TileScale::Compact.button(part(row, "closed-threads"), [true; 4])
            .accessibility_label(title.clone()).aria_description(chat.clone())
            .h(ROW_HEIGHT).flex_none().py_0().px(ROW_INSET).gap(px(12.)).rounded_full()
            .bg(gpui_kit::transparent_black())
            .child(Icon::new(IconName::Clock).small().text_color(p.muted_foreground))
            .children(agent_logo(&row.thread.harness, LOGO_SIZE, p))
            .child(v_flex().min_w_0().flex_1().gap(px(2.))
                .child(div().truncate().text_size(px(14.)).when_some(row.thread.state.lead, |title, of| title.text_color(p.lead_color(of))).child(title))
                .child(div().truncate().text_size(px(12.)).text_color(p.muted_foreground).child(chat)))
            .on_click(self.on_click(move |phone, window, cx| phone.select_thread(&key, window, cx)));
        self.with_menu(row, content)
    }

    /// `content`, all that `row` shows, which a long press opens the thread's menu on.
    fn with_menu(&self, row: &Row, content: impl IntoElement) -> AnyElement {
        let (phone, key) = (self.0.downgrade(), row.key.clone());
        div().id(part(row, "drawer-thread-menu")).flex_none().child(content).thread_menu(row.thread.title.clone(), true, move |window, cx| {
            let _ = phone.update(cx, |phone, cx| phone.rename_drawer_thread(&key, window, cx));
        })
    }

    /// The button that lists more of the threads active no longer.
    fn load_more(&self) -> AnyElement {
        TileScale::Compact.button("drawer-load-more", [true; 4])
            .accessibility_label("Load more").flex_none().h(px(48.)).justify_center().rounded_full()
            .child("Load more")
            .on_click(self.on_click(|phone, _, cx| {
                if let Some(search) = &mut phone.drawer.search {
                    search.load_more();
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}

/// The id of the part `name` of `row`.
fn part(row: &Row, name: &'static str) -> ElementId {
    ElementId::NamedChild(ElementId::from(name).into(), row.key.clone())
}

/// The row of `machine`, the `ix`th of those whose threads are to come.
fn loading_row(ix: usize, machine: &SharedString, p: &Palette) -> AnyElement {
    let label = SharedString::from(format!("Connecting to {machine}…"));
    h_flex()
        .id(("drawer-loading", ix))
        .role(Role::Status)
        .aria_label(label.clone())
        .test_support()
        .flex_none().items_center().h(px(48.)).px(px(12.)).gap(px(12.))
        .text_size(px(14.)).text_color(p.muted_foreground)
        .child(Spinner::new().small().color(p.muted_foreground))
        .child(div().min_w_0().truncate().child(label))
        .into_any_element()
}

/// The heading of the section `ix` of the active threads.
fn heading(ix: usize, title: SharedString, p: &Palette) -> AnyElement {
    div()
        .id(("thread-section", ix))
        .role(Role::Heading)
        .aria_label(title.clone())
        .test_support()
        .flex_none()
        .px(px(12.)).pt(px(12.)).pb(px(4.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted_foreground)
        .truncate()
        .child(title)
        .into_any_element()
}
