//! Since when the Changes panel shows changes: its button and menu, and where the changes
//! of the choice come from.

use std::path::Path;
use std::rc::Rc;

use agent_chat_ui::store::ThreadState;
use agent_chat_ui::theme::relative_time;
use code_code_chat::changes::{PastTurn, Since, edited_files, past_turns};
use code_code_core::git::{Change, Comparison};
use code_code_core::workspace::{Command, Reply};
use code_code_touch_kit::RoomyDropdownMenu as _;
use code_code_view_ui::buttons::BUTTON_SIZE;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::ChangesPanel;
use crate::theme;
use crate::ui::buttons;

/// The widest the menu of the past turns gets.
const TURN_MENU_WIDTH: Pixels = px(340.);

/// The most room the message of a past turn takes in its menu, which leaves a row of
/// elements as wide as its text: the menu's own width without its padding and check marks.
const TURN_TITLE_WIDTH: Pixels = px(290.);

/// Where the changes shown come from.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Source {
    WorkingTree,
    /// A comparison by git.
    Git(Comparison),
    /// What the turns of this thread say they edited.
    Thread(ThreadId),
}

impl ChangesPanel {
    /// The chat's selected thread, when it works in this panel's workspace.
    fn conversation<'a>(&self, cx: &'a App) -> Option<&'a ThreadState> {
        self.chat.read(cx).conversation(self.workspace.upgrade()?.id(), cx)
    }

    /// Where the changes of the choice come from; `None` when the thread doesn't have them.
    pub(super) fn chosen_source(&self, cx: &App) -> Option<Source> {
        let model = self.conversation(cx).and_then(|state| state.model.as_ref());
        match &self.since {
            Since::Commit => Some(Source::WorkingTree),
            Since::ThreadChanges => Some(Source::Thread(model?.thread.id.clone())),
            since => since.comparison(model.map_or(&[], |model| &model.turns)).map(Source::Git),
        }
    }

    /// The files the thread's turns edited in the repository at `root`.
    pub(super) fn thread_changes(&self, root: &Path, cx: &App) -> Vec<Change> {
        let model = self.conversation(cx).and_then(|state| state.model.as_ref());
        model.map(|model| edited_files(&root.to_string_lossy(), &model.thread.cwd, &model.turns)).unwrap_or_default()
    }

    /// Read the branches the menu offers.
    pub(super) fn load_branches(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let request = workspace.send(Command::GitBranches);
        cx.spawn(async move |this, cx| {
            if let Ok(Reply::Branches(Some(repo))) = request.await {
                let _ = this.update(cx, |this, _| this.branches = repo.branches);
            }
        })
        .detach();
    }

    /// The branch Branch Diff compares with: the last one chosen, else the repository's
    /// main one, else one that isn't checked out.
    fn base_branch(&self) -> Option<String> {
        let current = self.workspace.upgrade().and_then(|workspace| workspace.read().branch().map(str::to_owned));
        let main = || ["main", "master"].into_iter().find_map(|name| self.branches.iter().find(|branch| *branch == name));
        let other = || self.branches.iter().find(|branch| Some(*branch) != current.as_ref());
        self.base.as_ref().or_else(main).or_else(other).or_else(|| self.branches.first()).cloned()
    }

    fn select(&mut self, since: Since, cx: &mut Context<Self>) {
        if let Since::Branch(name) = &since {
            self.base = Some(name.clone());
        }
        self.since = since;
        self.wanted = None;
        // The button changes even when the changes of the choice are those already shown.
        cx.notify();
        self.refresh(cx);
    }

    /// The button saying since when the changes are shown, which opens the menu.
    pub(super) fn render_selector(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.weak_entity();
        let button = buttons::ghost_button(Button::new("changes-since"), cx).small().h(BUTTON_SIZE);
        let button = match &self.since {
            Since::Turn(turn) => button.tooltip(turn.title.clone()).child(summary(turn, cx)),
            Since::Branch(_) => {
                let title = self.since.title();
                button.accessibility_label(title.clone()).tooltip(title.clone()).child(div().max_w(px(160.)).truncate().child(title))
            }
            since => button.label(since.title()),
        };
        button.dropdown_caret(true).roomy_dropdown_menu(move |menu, window, cx| {
            let Some(panel) = weak.upgrade() else {
                return menu;
            };
            panel.update(cx, |panel, cx| panel.load_branches(cx));
            Self::build_menu(&panel, menu, window, cx)
        })
    }

    fn build_menu(panel: &Entity<Self>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let this = panel.read(cx);
        let weak = panel.downgrade();
        let selected = this.since.clone();
        let model = this.conversation(cx).and_then(|state| state.model.as_ref());
        let turns = model.map_or(&[][..], |model| &model.turns);
        let past = model.map(past_turns).unwrap_or_default();
        let base = this.base_branch();
        let branches = this.branches.clone();

        let item = |since: Since| choice(&weak, since.name(), since.clone()).checked(selected == since);
        let compared = |since: Since| {
            let missing = since.comparison(turns).is_none();
            item(since).disabled(missing)
        };
        let menu = menu
            .item(item(Since::Branch(base.clone().unwrap_or_default())).disabled(base.is_none()))
            .item(item(Since::ThreadChanges).disabled(model.is_none()))
            .item(compared(Since::ThreadStart))
            .item(item(Since::Commit))
            .item(compared(Since::LastTurn));
        let menu = if past.is_empty() {
            menu.item(PopupMenuItem::new("Past Turns").disabled(true))
        } else {
            let panel = weak.clone();
            menu.submenu("Past Turns", window, cx, move |menu, window, cx| {
                TurnList { panel: panel.clone(), turns: past.clone(), selected: selected.clone() }.build(menu, window, cx)
            })
        };
        let menu = menu.separator().label("Compare Against");
        let Some(base) = base else {
            return menu.item(PopupMenuItem::new("Base branch unavailable").disabled(true));
        };
        let title = format!("Base branch   {base}");
        menu.submenu_with_icon(Some(Icon::new(AssetIcon::GitBranch)), title, window, cx, move |menu, _, _| {
            let items = branches.iter().map(|name| choice(&weak, name, Since::Branch(name.clone())).checked(*name == base));
            items.fold(menu.scrollable(true), PopupMenu::item)
        })
    }
}

/// The menu item `label`, which has `panel` show the changes since `since`.
fn choice(panel: &WeakEntity<ChangesPanel>, label: &str, since: Since) -> PopupMenuItem {
    let panel = panel.clone();
    PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
        let _ = panel.update(cx, |panel, cx| panel.select(since.clone(), cx));
    })
}

/// A past turn's number, the lines it changed and when it started.
fn summary(turn: &PastTurn, cx: &App) -> impl IntoElement + use<> {
    h_flex()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(format!("Turn {}", turn.ordinal))
        .child(div().text_color(rgb(theme::ADDED)).child(format!("+{}", turn.added)))
        .child(div().text_color(rgb(theme::DELETED)).child(format!("−{}", turn.removed)))
        .child(relative_time(turn.started_at_ms))
}

/// The menu of the past turns, under a search in their messages and numbers.
struct TurnList {
    panel: WeakEntity<ChangesPanel>,
    turns: Vec<Rc<PastTurn>>,
    selected: Since,
}

impl TurnList {
    fn build(self, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search turns with edits…"));
        let menu = self.fill(menu, &input, cx);
        cx.subscribe_in(&input, window, move |menu, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                menu.rebuild(window, cx, |menu, _, cx| self.fill(menu, input, cx));
            }
        })
        .detach();
        menu
    }

    /// The search and the turns it finds, in `menu`.
    fn fill(&self, menu: PopupMenu, input: &Entity<InputState>, cx: &App) -> PopupMenu {
        let query = input.read(cx).value().trim().to_lowercase();
        let input = input.clone();
        let search = PopupMenuItem::element(move |_, _| {
            div()
                .id("turn-search")
                .test_support()
                .flex_1()
                .min_w_0()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Input::new(&input).small().appearance(false).cleanable(true))
        });
        let menu = menu.min_w(px(310.)).max_w(TURN_MENU_WIDTH).max_h(px(380.)).scrollable(true).item(search).separator();
        let mut found = self.turns.iter().filter(|turn| turn.title.to_lowercase().contains(&query) || turn.ordinal.to_string().contains(&query)).peekable();
        if found.peek().is_none() {
            return menu.label("No matching turns");
        }
        found.fold(menu, |menu, turn| menu.item(self.turn_item(turn)))
    }

    fn turn_item(&self, turn: &Rc<PastTurn>) -> PopupMenuItem {
        let panel = self.panel.clone();
        let shown = turn.clone();
        let since = Since::Turn(turn.clone());
        PopupMenuItem::element(move |_, cx| {
            v_flex()
                .id(("past-turn", shown.ordinal as usize))
                .test_support()
                .min_w_0()
                .flex_1()
                .py_1()
                .gap_1()
                .child(div().max_w(TURN_TITLE_WIDTH).truncate().child(shown.title.clone()))
                .child(summary(&shown, cx))
        })
        .accessibility_label(format!("Turn {}: {}", turn.ordinal, turn.title))
        .checked(self.selected.is_turn(turn))
        .on_click(move |_, _, cx| {
            let _ = panel.update(cx, |panel, cx| panel.select(since.clone(), cx));
        })
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use code_code_chat::changes::{PastTurn, Since};
    use gpui_kit::base::Root;
    use gpui_kit::component::menu::PopupMenu;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext, WeakEntity, WindowHandle};

    use super::{TURN_MENU_WIDTH, TurnList};

    fn turn(ordinal: u32, title: &str) -> Rc<PastTurn> {
        Rc::new(PastTurn { id: format!("turn-{ordinal}").into(), ordinal, title: title.into(), started_at_ms: 1, added: 14, removed: 124 })
    }

    /// A window with the menu of `turns`, the first of them chosen.
    fn open(turns: Vec<Rc<PastTurn>>, cx: &mut TestAppContext) -> WindowHandle<Root> {
        cx.update(|cx| crate::init(Vec::new(), cx));
        let list = TurnList { panel: WeakEntity::new_invalid(), selected: Since::Turn(turns[0].clone()), turns };
        let window = cx.add_window(move |window, cx| {
            let menu = PopupMenu::build(window, cx, |menu, window, cx| list.build(menu, window, cx));
            Root::new(menu, window, cx)
        });
        cx.run_until_parked();
        window
    }

    #[gpui_kit::test]
    fn a_long_message_stays_within_the_menu(cx: &mut TestAppContext) {
        let window = open(vec![turn(1, &"a long message ".repeat(20))], cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let (menu, row) = (window.find("popup-menu").bounds(), window.find(("past-turn", 1usize)).bounds());
            assert!(row.right() < menu.left() + TURN_MENU_WIDTH, "the row {row:?} runs out of the menu");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn search_filters_past_turns_by_message(cx: &mut TestAppContext) {
        let window = open(vec![turn(3, "Fix all"), turn(1, "Adjust the layout")], cx);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("past-turn", 3usize)).is_some());
            window.click("turn-search", cx);
            window.input("LaYoUt", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("past-turn", 1usize)).is_some());
            assert!(window.try_find(("past-turn", 3usize)).is_none());
        })
        .unwrap();
    }
}
