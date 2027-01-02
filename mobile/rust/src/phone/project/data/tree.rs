//! The Data page: the project's tree (a server's databases, their tables, a table's
//! columns), a level at a time as the Explorer shows folders. A long press on an item, or
//! the button over its level, offers what can be done with it.

use code_code_remote_client::Session;
use code_code_touch_kit::{ContextSheetExt as _, SheetHeader, open_menu, page_scroll_guard};
use code_code_view_ui::icons::{action_icon, tree_icon};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div,
};

use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, ui};
use crate::tools::Target;
use crate::tools::data::{self, Action, Item, Level};

/// The project's tree.
pub(in crate::phone::project) struct TreeView {
    machine: Entity<Machine>,
    target: Target,
    /// What narrows the level shown to the items holding it.
    filter: Entity<InputState>,
    _filtered: Subscription,
    /// The levels opened, from the tree's top down: the last one shows.
    trail: Vec<Opened>,
    /// The connection the level shown was read through, which its actions go through.
    seen: Option<Session>,
    /// Why the last level asked for couldn't be listed, or the last action failed.
    error: Option<String>,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
    /// What is being done with an item, one thing at a time.
    doing: Option<Doing>,
}

/// A level opened.
struct Opened {
    /// The item it is in; `None` at the tree's top.
    item: Option<Item>,
    level: Level,
}

/// An action on its way.
struct Doing {
    what: String,
    _task: Task<()>,
}

/// The user did what opened the document of this id there, or showed it again.
pub(super) struct ShowDocument(pub(super) String);

/// How a level is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    /// Under the ones opened.
    Below,
    /// In place of the one shown, as the machine has it.
    Again,
    /// In place of the one shown, read from the server again.
    Fresh,
}

impl EventEmitter<Ask> for TreeView {}
impl EventEmitter<ShowDocument> for TreeView {}

impl TreeView {
    pub(super) fn new(machine: Entity<Machine>, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let filtered = cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        Self { machine, target, filter, _filtered: filtered, trail: Vec::new(), seen: None, error: None, listing: None, doing: None }
    }

    /// Read the level shown again, as the machine has it.
    pub(in crate::phone::project) fn load(&mut self, cx: &mut Context<Self>) {
        if self.listing.is_none() {
            self.list_again(Listing::Again, cx);
        }
    }

    /// Clear the filter, or go up a level: whether there was either.
    pub(in crate::phone::project) fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.clear_filter(window, cx) {
            return true;
        }
        self.listing = None;
        if self.trail.len() < 2 {
            return false;
        }
        self.trail.pop();
        self.error = None;
        cx.notify();
        true
    }

    /// Show every item of the level again: whether some were left out.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.filter.read(cx).value().is_empty() {
            return false;
        }
        self.filter.update(cx, |input, cx| input.set_value("", window, cx));
        window.blur(cx);
        cx.notify();
        true
    }

    /// List the level in `item`, the tree's top when `None`, as `how` says.
    fn list(&mut self, item: Option<Item>, how: Listing, cx: &mut Context<Self>) {
        let (target, id) = (self.target.clone(), item.as_ref().map(|item| item.id.clone()));
        let listing = self.machine.read(cx).with_session(move |session| async move { Ok((data::level(session.clone(), target, id, how == Listing::Fresh).await?, session)) });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.listing = None;
                match listed {
                    Ok((level, session)) => {
                        if how != Listing::Below {
                            this.trail.pop();
                        }
                        this.trail.push(Opened { item, level });
                        this.seen = Some(session);
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
    }

    /// List the level shown again, or the tree's top before any showed.
    fn list_again(&mut self, how: Listing, cx: &mut Context<Self>) {
        let shown = self.trail.last().and_then(|opened| opened.item.clone());
        self.list(shown, how, cx);
    }

    /// `item` was tapped: show what is in it, else what can be done with it.
    fn open(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        if item.expandable {
            self.clear_filter(window, cx);
            self.list(Some(item.clone()), Listing::Below, cx);
        } else if !item.actions.is_empty() {
            self.menu(item, cx)(window, cx);
        }
    }

    /// Do `action` of `item`, through the connection it was read through, then show what
    /// it opened; the level is read again when it opened nothing.
    fn act(&mut self, item: &Item, action: &Action, cx: &mut Context<Self>) {
        let (Some(seen), None) = (self.seen.clone(), &self.doing) else {
            return;
        };
        let (target, id, name) = (self.target.clone(), item.id.clone(), action.id.clone());
        let acting = self.machine.read(cx).change(&seen, move |session| data::act(session, target, id, name));
        self.error = None;
        let task = cx.spawn(async move |this, cx| {
            let acted = acting.await;
            let _ = this.update(cx, |this, cx| {
                this.doing = None;
                match acted {
                    Ok(Some(document)) => cx.emit(ShowDocument(document)),
                    Ok(None) => this.list_again(Listing::Again, cx),
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        });
        self.doing = Some(Doing { what: format!("{}: {}…", action.label, item.label), _task: task });
        cx.notify();
    }

    /// The menu of what can be done with `item`.
    fn menu(&self, item: &Item, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let (view, item) = (cx.entity().downgrade(), item.clone());
        move |window, cx| {
            let entry = |action: &Action| {
                let (view, item, doing) = (view.clone(), item.clone(), action.clone());
                PopupMenuItem::new(action.label.clone()).icon(action_icon(action.icon)).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.act(&item, &doing, cx));
                })
            };
            let header = SheetHeader::new(item.label.clone(), tree_icon(item.icon, false).0);
            let header = match item.detail.is_empty() {
                true => header,
                false => header.subtitle(None, item.detail.clone()),
            };
            open_menu(header, item.actions.iter().map(entry).collect(), |_| {}, window, cx);
        }
    }

    /// The items of the level shown that the filter leaves, and what to say when there are none.
    fn rows(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(Opened { level, .. }) = self.trail.last() else {
            return ui::note("Loading…", p.muted_foreground, p).into_any_element();
        };
        if let Some(error) = &level.error {
            return ui::note(error.clone(), p.danger, p).id("tree-error").test_support().into_any_element();
        }
        if level.loading {
            return ui::note("The server has not answered yet: refresh in a while.", p.muted_foreground, p).into_any_element();
        }
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        let rows: Vec<AnyElement> = level.items.iter().filter(|item| item.label.to_lowercase().contains(&filter)).map(|item| self.row(item, p, cx)).collect();
        if rows.is_empty() {
            return ui::note("Nothing here.", p.muted_foreground, p).into_any_element();
        }
        ui::group(rows, p).into_any_element()
    }

    fn row(&self, item: &Item, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let opened = item.clone();
        let id = SharedString::from(format!("item-{}", item.id));
        let click = cx.listener(move |this, _, window, cx| this.open(&opened, window, cx));
        let row = ui::row_with_icon(id, ui::item_icon(item.icon), item.label.clone(), (item.detail.clone(), p.muted_foreground), p, click);
        if item.actions.is_empty() {
            return row;
        }
        div().child(row).context_sheet(self.menu(item, cx)).into_any_element()
    }

    /// The button for what a double click on the item of the level shown does (reading a
    /// table's rows).
    fn main_action(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.trail.last()?.item.clone()?;
        let action = item.actions.iter().find(|action| action.default)?.clone();
        let button = ui::action("main-action", action.label.clone(), true, p).disabled(self.doing.is_some());
        Some(button.on_click(cx.listener(move |this, _, _, cx| this.act(&item, &action, cx))).into_any_element())
    }

    fn header(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown = self.trail.last();
        let item = shown.and_then(|opened| opened.item.as_ref());
        let title = match (item, shown) {
            (Some(item), _) => item.label.clone(),
            (None, Some(opened)) => format!("{} · {}", self.target.project.name, opened.level.title),
            (None, None) => self.target.project.name.clone(),
        };
        let actions = item.filter(|item| !item.actions.is_empty()).map(|item| {
            let menu = self.menu(item, cx);
            ui::header_button("item-actions", IconName::Ellipsis, "Actions", p).on_click(move |_, window, cx| menu(window, cx))
        });
        let refresh = ui::header_button("refresh-tree", IconName::RefreshCw, "Refresh", p).on_click(cx.listener(|this, _, _, cx| this.list_again(Listing::Fresh, cx)));
        ui::header(Some(ui::back(cx)), title, Some(h_flex().flex_none().gap_2().children(actions).child(refresh).into_any_element()), p)
    }
}

impl Render for TreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let level = self.trail.last().and_then(|opened| opened.item.as_ref()).map(|item| item.id.clone()).unwrap_or_default();
        let guard = page_scroll_guard(SharedString::from(format!("tree/{level}")), window, cx);
        let filter = h_flex().id("tree-filter").px(p.gutter).pb_2().child(Input::new(&self.filter).large().cleanable(true)).test_support();
        let header = v_flex().child(guard).flex_none().child(self.header(&p, cx)).child(filter);
        let doing = self.doing.as_ref().map(|doing| ui::note(doing.what.clone(), p.muted_foreground, &p));
        let error = self.error.clone().map(|error| ui::note(error, p.danger, &p).id("tree-error").test_support());
        ui::screen("tree", header, ui::page().children(self.main_action(&p, cx)).children(doing).children(error).child(self.rows(&p, cx)))
    }
}
