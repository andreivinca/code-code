//! Since when the Changes tab shows changes: its button, its menu with a page for the
//! branches and one for the past turns, and the changes the thread itself records.

use std::rc::Rc;
use std::slice;

use agent_chat_ui::theme::relative_time;
use code_code_chat::changes::{PastTurn, Since, ThreadModel, edited_files, last_turn, past_turn, past_turns};
use code_code_core::paths::spelled_within;
use code_code_touch_kit::{SheetHeader, open_menu};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div};
use loft_protocol::{Turn, TurnId};

use super::{ChangesView, Shown};
use crate::phone::colors::Palette;
use crate::phone::ui;
use crate::tools::{self, Change, Changes};

impl ChangesView {
    fn model<'a>(&self, cx: &'a App) -> Option<&'a ThreadModel> {
        self.thread.as_ref()?.read(cx).model.as_ref()
    }

    /// The turns of the thread shown; none without one.
    pub(super) fn turns<'a>(&self, cx: &'a App) -> &'a [Turn] {
        self.model(cx).map_or(&[], |model| &model.turns)
    }

    /// Show the changes since `since` once they are read next, and until then none.
    pub(super) fn choose(&mut self, since: Since, cx: &mut Context<Self>) {
        if self.since == since {
            return;
        }
        self.since = since;
        self.collapsed.clear();
        self.shown = Shown::Loading;
        self.seen = None;
        self.lay_out_again(cx);
    }

    fn select(&mut self, since: Since, cx: &mut Context<Self>) {
        if self.reverting.is_some() {
            return;
        }
        self.choose(since, cx);
        self.load(cx);
    }

    /// Show what the turn `id` of the thread shown edited, or the changes since the last
    /// commit for a turn without checkpoints, as outside Git.
    pub(in crate::phone::project) fn select_turn(&mut self, id: &TurnId, cx: &mut Context<Self>) {
        let past = self.model(cx).and_then(|model| past_turn(model, id));
        self.select(past.map_or(Since::Commit, Since::Turn), cx);
    }

    /// The changes the thread records of the turns chosen, which need no request; `None`
    /// when the machine has to compare.
    pub(super) fn recorded_changes(&self, cx: &App) -> Option<Changes> {
        let model = self.model(cx)?;
        let turns = match &self.since {
            Since::ThreadChanges => &model.turns[..],
            Since::LastTurn => slice::from_ref(last_turn(&model.turns).filter(|turn| turn.changes.is_some())?),
            Since::Turn(past) => slice::from_ref(model.turns.iter().find(|turn| turn.id == past.id && turn.changes.is_some())?),
            Since::Commit | Since::Branch(_) | Since::ThreadStart => return None,
        };
        let cwd = &model.thread.cwd;
        let root = self.root.as_ref().filter(|root| spelled_within(cwd, root)).unwrap_or(cwd);
        let changes = edited_files(root, cwd, turns).into_iter().map(|file| Change {
            path: file.path.to_string_lossy().into_owned(),
            relative_path: file.rel,
            original_relative_path: file.original,
            kind: file.kind,
            revert_version: None,
            revert_unavailable: None,
            range: file.range,
        });
        Some(Changes { repository: Some(root.clone()), changes: changes.collect(), branch: None })
    }

    /// The button saying since when the changes are shown, which opens the menu.
    pub(super) fn since_button(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = self.since.title();
        h_flex()
            .id("changes-since")
            .test_support()
            .role(Role::Button)
            .aria_label(title.clone())
            .min_w_0()
            .h(p.touch)
            .px_3()
            .gap_2()
            .rounded_full()
            .bg(p.elevated)
            .child(div().truncate().child(title))
            .child(Icon::new(IconName::ChevronDown).small().flex_none())
            .on_click(cx.listener(|this, _, window, cx| this.open_since_menu(window, cx)))
    }

    fn open_since_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model(cx);
        let past = model.map(past_turns).unwrap_or_default();
        let view = cx.weak_entity();
        let item = |since: Since| choice(&view, since.name(), since.clone()).checked(self.since == since);
        let compared = |since: Since| {
            let missing = since.comparison(self.turns(cx)).is_none();
            item(since).disabled(missing)
        };
        let branches = page("Branch Diff")
            .checked(matches!(self.since, Since::Branch(_)))
            .on_click(cx.listener(|this, _, window, cx| this.load_branches_page(window, cx)));
        let turns = page("Past Turns")
            .checked(matches!(self.since, Since::Turn(_)))
            .disabled(past.is_empty())
            .on_click(cx.listener(move |this, _, window, cx| this.open_turns_page(&past, window, cx)));
        let items = vec![
            branches,
            item(Since::ThreadChanges).disabled(model.is_none()),
            compared(Since::ThreadStart),
            item(Since::Commit),
            compared(Since::LastTurn),
            turns,
        ];
        open_menu(SheetHeader::new("Changes", IconName::File), items, |_| {}, window, cx);
    }

    /// Open a page of the menu, from which Back returns to the menu.
    fn open_page(&self, header: SheetHeader, items: Vec<PopupMenuItem>, window: &mut Window, cx: &mut Context<Self>) {
        let header = header.back("changes-menu-back", cx.listener(|this, _, window, cx| this.open_since_menu(window, cx)));
        open_menu(header, items, |_| {}, window, cx);
    }

    fn open_turns_page(&self, past: &[Rc<PastTurn>], window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let items = past.iter().map(|turn| turn_choice(&view, turn).checked(self.since.is_turn(turn))).collect();
        self.open_page(SheetHeader::new("Past Turns", IconName::File), items, window, cx);
    }

    /// Ask the machine for the branches, then open their page.
    fn load_branches_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.target.clone();
        let loading = self.machine.read(cx).with_session(move |session| tools::branches(session, target));
        cx.spawn_in(window, async move |this, cx| {
            let branches = loading.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| this.open_branches_page(&branches, window, cx));
        })
        .detach();
    }

    fn open_branches_page(&mut self, branches: &[String], window: &mut Window, cx: &mut Context<Self>) {
        if branches.is_empty() {
            self.error = Some("Base branch unavailable".into());
            cx.notify();
            return;
        }
        let view = cx.weak_entity();
        let item = |name: &String| {
            let since = Since::Branch(name.clone());
            let chosen = self.since == since;
            choice(&view, name, since).checked(chosen)
        };
        self.open_page(SheetHeader::new("Compare Against", IconName::Folder), branches.iter().map(item).collect(), window, cx);
    }
}

/// The menu item `label`, which has `view` show the changes since `since`.
fn choice(view: &WeakEntity<ChangesView>, label: &str, since: Since) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.select(since.clone(), cx));
    })
}

/// The menu item `label`, which opens a page: a sheet ends the rows of elements in an arrow.
fn page(label: &'static str) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| div().child(label)).accessibility_label(label)
}

/// The menu item of a past turn: its message, over its number, lines changed and start.
fn turn_choice(view: &WeakEntity<ChangesView>, turn: &Rc<PastTurn>) -> PopupMenuItem {
    let (view, since) = (view.clone(), Since::Turn(turn.clone()));
    let title = turn.title.clone();
    let stats = format!("Turn {}   +{}  −{}   ·   {}", turn.ordinal, turn.added, turn.removed, relative_time(turn.started_at_ms));
    PopupMenuItem::element(move |_, cx| {
        v_flex().min_w_0().child(div().truncate().child(title.clone())).child(ui::detail(stats.clone(), Palette::of(cx).muted_foreground))
    })
    .accessibility_label(format!("Turn {}", turn.ordinal))
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.select(since.clone(), cx));
    })
}
