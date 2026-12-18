//! The menu of where a thread made with its project's commit pinned works: until its
//! first message, the project's own checkout or a worktree, choosing the worktree giving
//! the thread a new one of its own unless one of the repository's worktrees made before
//! is chosen in the list beside the menu; and, while it does not work, the branch it
//! works on, from the list of the repository's branches. A search on top of each list
//! filters it. On a phone, with nothing to hover, a list opens below the menu when its
//! row is tapped, and the menu is as wide as the screen, each row saying what it names
//! on a second line under its title.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, ThemeStyled as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use loft_protocol::{
    CheckoutOrigin, GitWorktree, Request, Response, ThreadBranch, ThreadId, ThreadWorkspace,
    WorkIn,
};

use crate::layout::Layout;
use crate::store::{AppStore, request_in};
use crate::theme::Palette;

/// The narrowest a list beside the menu is; it widens for longer names.
const LIST_WIDTH: f32 = 380.;

/// The tallest a list beside the menu grows before it scrolls.
const LIST_HEIGHT: f32 = 280.;

/// The narrowest a choice's title is, so the parts after it line up.
const TITLE_WIDTH: f32 = 140.;

/// How much narrower than a phone's screen the menu is: the room left on both sides.
const PHONE_MARGINS: f32 = 24.;

pub enum WorkInEvent {
    /// A place or a branch was chosen, or the menu was left.
    Close,
}

/// The list the menu shows beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// A new worktree, then the repository's worktrees made before.
    Worktrees,
    /// The repository's branches.
    Branches,
}

/// The menu of where the thread `thread_id` works, open over its header.
pub struct WorkInPicker {
    store: Entity<AppStore>,
    thread_id: ThreadId,
    focus: FocusHandle,
    /// The repository's worktrees made before, once the host listed them, or why it
    /// could not.
    worktrees: Option<Result<Vec<GitWorktree>, String>>,
    /// The repository's branches, once the host listed them, or why it could not.
    branches: Option<Result<Vec<ThreadBranch>, String>>,
    /// The list showing beside the menu, if any.
    side: Option<Side>,
    search: Entity<InputState>,
    /// What the search holds, in lower case.
    query: String,
    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkInEvent> for WorkInPicker {}

impl Focusable for WorkInPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What the menu shows of the thread, read from the store each render.
struct Snapshot {
    origin: CheckoutOrigin,
    workspace: ThreadWorkspace,
    /// Whether it may still move between the project's checkout and a worktree: it has
    /// sent nothing yet.
    movable: bool,
    /// The destination the user can explicitly confirm after a refused move.
    confirm: Option<u64>,
    /// The branch checked out in the project's checkout now.
    local_branch: String,
    /// The branch the thread works on, or will.
    branch: String,
}

impl WorkInPicker {
    /// The menu of `thread_id`, asking the host for the repository's worktrees and
    /// branches.
    pub fn new(
        store: Entity<AppStore>,
        thread_id: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, state, event, _, cx| match event {
                InputEvent::Change => {
                    this.query = state.read(cx).value().to_lowercase();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.choose_first(cx),
                _ => {}
            }),
            cx.observe(&store, |_, _, cx| cx.notify()),
        ];
        let request = Request::ListThreadWorktrees {
            thread_id: thread_id.clone(),
        };
        request_in(&store, request, cx, |this: &mut Self, result, cx| {
            this.worktrees = Some(match result {
                Ok(Response::GitWorktrees { worktrees }) => Ok(worktrees),
                Ok(_) => Err("The host didn't answer with worktrees".to_owned()),
                Err(error) => Err(error.message),
            });
            cx.notify();
        });
        let request = Request::ListThreadBranches {
            thread_id: thread_id.clone(),
        };
        request_in(&store, request, cx, |this: &mut Self, result, cx| {
            this.branches = Some(match result {
                Ok(Response::ThreadBranches { branches }) => Ok(branches),
                Ok(_) => Err("The host didn't answer with branches".to_owned()),
                Err(error) => Err(error.message),
            });
            cx.notify();
        });
        Self {
            store,
            thread_id,
            focus: cx.focus_handle(),
            worktrees: None,
            branches: None,
            side: None,
            search,
            query: String::new(),
            _subs: subs,
        }
    }

    fn snapshot(&self, cx: &App) -> Option<Snapshot> {
        let store = self.store.read(cx);
        let thread = store
            .workspace
            .threads
            .iter()
            .find(|thread| thread.id == self.thread_id)?;
        let origin = thread.checkout_origin.clone()?;
        let checked_out = |root: &str| match &self.branches {
            Some(Ok(branches)) => branch_at(branches, root).unwrap_or("No branch"),
            Some(Err(_)) => "Unknown",
            None => "…",
        };
        let local_branch = checked_out(&origin.repo_root).to_owned();
        let branch = match &thread.workspace {
            ThreadWorkspace::Local => local_branch.clone(),
            ThreadWorkspace::NewWorktree { .. } => origin.branch(),
            ThreadWorkspace::Worktree { path, .. } => checked_out(path).to_owned(),
            ThreadWorkspace::Released { branch, .. } => branch.clone(),
        };
        Some(Snapshot {
            workspace: thread.workspace.clone(),
            movable: !thread.is_started() && !store.selection_loading(&thread.id),
            confirm: store.unmoved(&thread.id).map(|_| thread.workspace_revision),
            origin,
            local_branch,
            branch,
        })
    }

    /// Have the thread work where `work_in` says, and close.
    fn choose(&mut self, work_in: WorkIn, cx: &mut Context<Self>) {
        let thread = self.thread_id.clone();
        self.store.update(cx, |store, cx| {
            store.set_thread_workspace(thread, work_in, cx)
        });
        cx.emit(WorkInEvent::Close);
    }

    /// Have the thread work on `branch` (`None`: a new one of its worktree's own), and
    /// close.
    fn choose_branch(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        let thread = self.thread_id.clone();
        self.store
            .update(cx, |store, cx| store.set_thread_branch(thread, branch, cx));
        cx.emit(WorkInEvent::Close);
    }

    /// ⏎ in the search: the first worktree or branch it finds that can be chosen, or a
    /// new worktree when it finds no worktree.
    fn choose_first(&mut self, cx: &mut Context<Self>) {
        match self.side {
            Some(Side::Worktrees) => {
                let first = self
                    .found_worktrees()
                    .first()
                    .map(|worktree| WorkIn::Existing { path: worktree.path.clone() });
                self.choose(first.unwrap_or(WorkIn::NewWorktree { branch: None }), cx);
            }
            Some(Side::Branches) => {
                let Some(snap) = self.snapshot(cx) else {
                    return;
                };
                let first = self
                    .found_branches()
                    .into_iter()
                    .find(|branch| choosable(branch, &snap));
                if let Some(branch) = first {
                    self.choose_branch(Some(branch.name), cx);
                }
            }
            None => {}
        }
    }

    /// The worktrees made before whose folder or branch holds what is searched.
    fn found_worktrees(&self) -> Vec<GitWorktree> {
        let Some(Ok(worktrees)) = &self.worktrees else {
            return Vec::new();
        };
        worktrees
            .iter()
            .filter(|worktree| {
                worktree.branch.to_lowercase().contains(&self.query)
                    || worktree.path.to_lowercase().contains(&self.query)
            })
            .cloned()
            .collect()
    }

    /// The branches whose name holds what is searched.
    fn found_branches(&self) -> Vec<ThreadBranch> {
        let Some(Ok(branches)) = &self.branches else {
            return Vec::new();
        };
        branches
            .iter()
            .filter(|branch| branch.name.to_lowercase().contains(&self.query))
            .cloned()
            .collect()
    }

    /// Show `side` beside the menu, or no list, the search, emptied, taking the keys
    /// while a list shows (on a phone only once tapped, not to open its keyboard).
    fn show(&mut self, side: Option<Side>, window: &mut Window, cx: &mut Context<Self>) {
        if self.side == side {
            return;
        }
        self.side = side;
        self.query.clear();
        let placeholder = match side {
            Some(Side::Branches) => "Search branches…",
            _ => "Search worktrees…",
        };
        self.search.update(cx, |search, cx| {
            search.set_value("", window, cx);
            search.set_placeholder(placeholder, window, cx);
        });
        match side {
            Some(_) if !Layout::of(cx).is_phone() => self
                .search
                .update(cx, |search, cx| search.focus(window, cx)),
            _ => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    /// The menu: the project's checkout, then the worktree, the one the thread has or
    /// a new one, which opens the list of worktrees beside it, both only until the
    /// thread's first message; then the branch, which opens the list of branches.
    fn render_menu(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let local = snap.workspace == ThreadWorkspace::Local;
        let movable = snap.movable;
        let local_parts = [Part::new(IconName::GitBranch, &snap.local_branch)];
        let worktree = match made_before(&snap.workspace, &snap.origin) {
            Some(path) => folder_name(path),
            None => "New worktree".to_owned(),
        };
        let note = |text: String| div().text_color(p.muted_foreground).child(text);
        let shown = |side| self.side == Some(side);
        let phone = Layout::of(cx).is_phone();
        let local_choice = Choice {
            checked: local,
            enabled: movable,
            ..Choice::new(
                "work-in-local",
                Some("Existing local checkout"),
                &local_parts,
            )
        };
        let worktree_choice = Choice {
            checked: !local,
            enabled: movable,
            note: Some(note(worktree)),
            opens: movable,
            ..Choice::new("work-in-worktree", Some("Worktree"), &[])
        };
        let branch_choice = Choice {
            note: Some(note(snap.branch.clone())),
            opens: true,
            ..Choice::new("work-in-branch", Some("Branch"), &[])
        };
        surface(cx)
            .p_1()
            .when(!phone, |d| d.min_w(px(320.)))
            .child(heading("Work in", p))
            .when_some(snap.confirm, |menu, revision| {
                let confirm = Choice::new("confirm-workspace", Some("Keep current workspace"), &[]);
                menu.child(row(confirm, phone, p).on_click(cx.listener(move |this, _, _, cx| {
                    let thread = this.thread_id.clone();
                    this.store.update(cx, |store, cx| store.confirm_workspace(thread, revision, cx));
                    cx.emit(WorkInEvent::Close);
                })).test_support())
            })
            .child(
                row(local_choice, phone, p)
                    .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                        if *hovered {
                            this.show(None, window, cx);
                        }
                    }))
                    .when(movable, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.choose(WorkIn::Local, cx)))
                    })
                    .test_support(),
            )
            .child(
                row(worktree_choice, phone, p)
                    .when(shown(Side::Worktrees), |d| d.bg(p.hover))
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        if *hovered {
                            this.show(movable.then_some(Side::Worktrees), window, cx);
                        }
                    }))
                    .when(movable, |d| {
                        d.on_click(
                            cx.listener(move |this, _, window, cx| match (phone, local) {
                                (true, _) => this.show(Some(Side::Worktrees), window, cx),
                                (false, true) => this.choose(WorkIn::NewWorktree { branch: None }, cx),
                                (false, false) => cx.emit(WorkInEvent::Close),
                            }),
                        )
                    })
                    .test_support(),
            )
            .child(div().my_1().h_px().bg(p.border))
            .child(
                row(branch_choice, phone, p)
                    .when(shown(Side::Branches), |d| d.bg(p.hover))
                    .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                        if *hovered {
                            this.show(Some(Side::Branches), window, cx);
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show(Some(Side::Branches), window, cx);
                    }))
                    .test_support(),
            )
            .into_any_element()
    }

    /// The list of worktrees beside the menu: a new worktree of the thread's own, then
    /// the repository's worktrees made before that the search finds.
    fn render_worktrees(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chosen = made_before(&snap.workspace, &snap.origin).map(str::to_owned);
        let new = matches!(snap.workspace, ThreadWorkspace::NewWorktree { .. })
            || (snap.workspace != ThreadWorkspace::Local && chosen.is_none());
        let found = self.found_worktrees();
        let phone = Layout::of(cx).is_phone();
        let new_parts = new_parts(&snap.origin);
        let new_choice = Choice {
            checked: new,
            ..Choice::new("work-in-new", Some("New worktree"), &new_parts)
        };
        let mut list = list_column()
            .child(
                row(new_choice, phone, p)
                    .on_click(cx.listener(|this, _, _, cx| this.choose(WorkIn::NewWorktree { branch: None }, cx)))
                    .test_support(),
            )
            .child(div().my_1().h_px().bg(p.border))
            .child(heading("Existing worktrees", p));
        let empty = match &self.worktrees {
            None => Some("Listing the repository's worktrees…".to_owned()),
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(all)) if all.is_empty() => {
                Some("The repository has no other worktrees".to_owned())
            }
            Some(Ok(_)) if found.is_empty() => Some("No worktree matches".to_owned()),
            Some(Ok(_)) => None,
        };
        if let Some(text) = empty {
            list = list.child(said(text, p));
        }
        for (ix, worktree) in found.into_iter().enumerate() {
            let parts = existing_parts(&worktree.path, &worktree.branch);
            let checked = chosen.as_deref() == Some(worktree.path.as_str());
            let path = worktree.path;
            let choice = Choice {
                checked,
                ..Choice::new(format!("work-in-existing-{ix}"), None, &parts)
            };
            let existing = row(choice, phone, p).on_click(cx.listener(move |this, _, _, cx| {
                this.choose(WorkIn::Existing { path: path.clone() }, cx);
            }));
            list = list.child(existing.test_support());
        }
        self.render_side(list, p, cx)
    }

    /// The list of branches beside the menu: for a worktree not made yet a new branch of
    /// its own first, then the repository's branches the search finds, those checked out
    /// elsewhere not to be chosen.
    fn render_branches(&self, snap: &Snapshot, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let unmade = matches!(snap.workspace, ThreadWorkspace::NewWorktree { .. });
        let found = self.found_branches();
        let phone = Layout::of(cx).is_phone();
        let mut list = list_column();
        if snap.workspace == ThreadWorkspace::Local {
            list = list.child(said(
                "Switches the project's checkout: your files and its other local threads' too."
                    .to_owned(),
                p,
            ));
        }
        if unmade {
            let own = [Part::new(IconName::GitBranch, &snap.origin.own_branch())];
            let own_choice = Choice {
                checked: snap.origin.worktree_branch.is_none(),
                ..Choice::new("work-in-new-branch", Some("New branch"), &own)
            };
            list = list
                .child(
                    row(own_choice, phone, p)
                        .on_click(cx.listener(|this, _, _, cx| this.choose_branch(None, cx)))
                        .test_support(),
                )
                .child(div().my_1().h_px().bg(p.border));
        }
        let empty = match &self.branches {
            None => Some("Listing the repository's branches…".to_owned()),
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(_)) if found.is_empty() => Some("No branch matches".to_owned()),
            Some(Ok(_)) => None,
        };
        if let Some(text) = empty {
            list = list.child(said(text, p));
        }
        for (ix, branch) in found.into_iter().enumerate() {
            let checked = branch.name == snap.branch;
            let enabled = choosable(&branch, snap);
            let elsewhere = branch
                .checked_out_in
                .as_deref()
                .filter(|_| !checked)
                .map(|path| {
                    let said = format!("in {}", folder_name(path));
                    div().text_xs().text_color(p.faint_foreground).child(said)
                });
            let parts = [Part::new(IconName::GitBranch, &branch.name)];
            let choice = Choice {
                checked,
                enabled,
                note: elsewhere,
                ..Choice::new(format!("work-in-branch-{ix}"), None, &parts)
            };
            let name = branch.name;
            let branch = row(choice, phone, p).when(enabled, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_branch(Some(name.clone()), cx);
                }))
            });
            list = list.child(branch.test_support());
        }
        self.render_side(list, p, cx)
    }

    /// A list beside the menu (on a phone below it, as wide), the search on top.
    fn render_side(&self, list: Stateful<gpui_kit::Div>, p: &Palette, cx: &App) -> AnyElement {
        surface(cx)
            .when(!Layout::of(cx).is_phone(), |d| d.min_w(px(LIST_WIDTH)))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(p.border)
                    .child(
                        Input::new(&self.search)
                            .prefix(Icon::new(IconName::Search).small())
                            .appearance(false)
                            .small(),
                    ),
            )
            .child(list)
            .into_any_element()
    }
}

impl Render for WorkInPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let Some(snap) = self.snapshot(cx) else {
            return div().into_any_element();
        };
        let side = match self.side {
            Some(Side::Worktrees) => Some(self.render_worktrees(&snap, &p, cx)),
            Some(Side::Branches) => Some(self.render_branches(&snap, &p, cx)),
            None => None,
        };
        let menu = self.render_menu(&snap, &p, cx);
        let shown = match Layout::of(cx).is_phone() {
            true => v_flex()
                .w(window.viewport_size().width - px(PHONE_MARGINS))
                .child(menu)
                .children(side),
            false => h_flex().items_start().children(side).child(menu),
        };
        shown
            .track_focus(&self.focus)
            .gap_1()
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(WorkInEvent::Close);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(WorkInEvent::Close)),
            )
            .into_any_element()
    }
}

/// Match paths reported by the host. The menu may run on another machine.
fn branch_at<'a>(branches: &'a [ThreadBranch], root: &str) -> Option<&'a str> {
    branches.iter().find(|branch| branch.checked_out_in.as_deref() == Some(root))
        .map(|branch| branch.name.as_str())
}

/// Whether the thread of `snap` can be put on `branch`: the one it is on, or one checked
/// out nowhere; a folder switching to a branch checked out elsewhere is refused by Git.
fn choosable(branch: &ThreadBranch, snap: &Snapshot) -> bool {
    branch.name == snap.branch || branch.checked_out_in.is_none()
}

/// A surface of the menu: the menu, or a list beside it. A click on it stays on it; one
/// in the space the surfaces leave around them closes the menu, as one outside does.
fn surface(cx: &App) -> gpui_kit::Div {
    v_flex()
        .popover_style(cx)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// The column of a list beside the menu, scrolling once it is tall.
fn list_column() -> Stateful<gpui_kit::Div> {
    v_flex()
        .id("work-in-list")
        .max_h(px(LIST_HEIGHT))
        .overflow_y_scroll()
        .p_1()
}

/// A heading over choices of the menu.
fn heading(text: &'static str, p: &Palette) -> gpui_kit::Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.muted_foreground)
        .child(text)
}

/// What a list says in place of choices, or above them.
fn said(text: String, p: &Palette) -> gpui_kit::Div {
    div()
        .px_2()
        .py_1()
        .text_sm()
        .text_color(p.muted_foreground)
        .child(text)
}

/// The folder of the worktree made before that a thread working in `workspace` has,
/// other than its own one of `origin`.
fn made_before<'a>(workspace: &'a ThreadWorkspace, origin: &CheckoutOrigin) -> Option<&'a str> {
    let ThreadWorkspace::Worktree { path, .. } = workspace else {
        return None;
    };
    let own = Path::new(path)
        .file_name()
        .is_some_and(|name| name == origin.worktree_name.as_str());
    (!own).then_some(path.as_str())
}

/// The name of the worktree folder at `path`.
fn folder_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What a new worktree of `origin` shows: its name.
fn new_parts(origin: &CheckoutOrigin) -> Vec<Part> {
    vec![Part::new(IconName::FolderGit2, &origin.worktree_name)]
}

/// What a worktree made before shows: its folder, copying its path, and its branch.
fn existing_parts(path: &str, branch: &str) -> Vec<Part> {
    let folder = Part {
        icon: IconName::FolderGit2,
        shown: folder_name(path),
        copied: path.to_owned(),
    };
    vec![folder, Part::new(IconName::GitBranch, branch)]
}

/// What a choice of where a thread works names: a worktree or a branch.
struct Part {
    icon: IconName,
    /// What the choice shows of it.
    shown: String,
    /// What its button copies: all of it.
    copied: String,
}

impl Part {
    /// A part shown and copied as `text`.
    fn new(icon: IconName, text: &str) -> Self {
        Self {
            icon,
            shown: text.to_owned(),
            copied: text.to_owned(),
        }
    }
}

/// A choice of the menu, or of a list beside it.
struct Choice<'a> {
    id: SharedString,
    /// Whether it is where the thread works, or the branch it works on.
    checked: bool,
    /// Whether it can be chosen; muted otherwise.
    enabled: bool,
    title: Option<&'static str>,
    /// What it names, each with a button that copies it without choosing it.
    parts: &'a [Part],
    /// What it says at its end: what was chosen in the list it opens, or where a
    /// branch is checked out.
    note: Option<gpui_kit::Div>,
    /// Whether it opens a list beside the menu.
    opens: bool,
}

impl<'a> Choice<'a> {
    /// The choice `id`, unchecked and enabled, of `title` and `parts`, saying nothing at
    /// its end and opening no list.
    fn new(id: impl Into<SharedString>, title: Option<&'static str>, parts: &'a [Part]) -> Self {
        Self {
            id: id.into(),
            checked: false,
            enabled: true,
            title,
            parts,
            note: None,
            opens: false,
        }
    }
}

/// The row of `choice`: a check when it is checked, its title, its parts and what it
/// says at its end, and a chevron when it opens a list. On one line, or on a `phone`
/// with its parts and what it says on a second line under its title, cut short where
/// the screen ends.
fn row(choice: Choice, phone: bool, p: &Palette) -> Stateful<gpui_kit::Div> {
    let Choice {
        id,
        checked,
        enabled,
        title,
        parts,
        note,
        opens,
    } = choice;
    let parts = parts.iter().enumerate().map(|(ix, part)| {
        let copied = part.copied.clone();
        let copy = div()
            .id(SharedString::from(format!("{id}-copy-{ix}")))
            .flex_none()
            .p_0p5()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(p.muted_foreground)
            .hover(|d| d.bg(p.selected).text_color(p.foreground))
            .tooltip(|window, cx| Tooltip::new("Copy").build(window, cx))
            .child(Icon::new(IconName::Copy).xsmall())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            });
        let shown = div().child(part.shown.clone());
        h_flex()
            .when(phone, |d| d.min_w_0())
            .when(!phone, |d| d.flex_none())
            .gap_1()
            .items_center()
            .text_color(p.muted_foreground)
            .child(Icon::new(part.icon).xsmall())
            .child(shown.when(phone, |d| d.min_w_0().truncate()))
            .child(copy)
    });
    let chevron = opens.then(|| {
        Icon::new(IconName::ChevronRight)
            .xsmall()
            .text_color(p.muted_foreground)
    });
    let check = div()
        .flex_none()
        .w(px(14.))
        .when(checked, |d| d.child(Icon::new(IconName::Check).xsmall()));
    let shown = h_flex()
        .id(id.clone())
        .gap_3()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .text_sm()
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
        .when(!enabled, |d| d.text_color(p.faint_foreground))
        .child(check);
    if !phone {
        let ends = note.is_some() || opens;
        return shown
            .items_center()
            .when_some(title, |d, title| {
                d.child(div().flex_none().min_w(px(TITLE_WIDTH)).child(title))
            })
            .children(parts)
            .when(ends, |d| d.child(div().flex_1()))
            .children(note)
            .children(chevron);
    }
    let details = h_flex()
        .min_w_0()
        .gap_3()
        .items_center()
        .children(parts)
        .children(note.map(|note| note.min_w_0().truncate()));
    let lines = match title {
        Some(title) => v_flex()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .children(chevron),
            )
            .child(details.text_xs()),
        None => v_flex().child(details.children(chevron)),
    };
    shown
        .items_start()
        .child(lines.flex_1().min_w_0().gap_0p5())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_and_selected_branch_labels_follow_their_own_checkouts() {
        let mut branches = [
            ThreadBranch { name: "feature".into(), checked_out_in: Some("/work".into()) },
            ThreadBranch { name: "develop".into(), checked_out_in: Some("/original".into()) },
        ];
        assert_eq!(branch_at(&branches, "/original"), Some("develop"));
        branches[1].name = "release".into();
        assert_eq!(branch_at(&branches, "/original"), Some("release"));
        assert_eq!(branch_at(&branches, "/work"), Some("feature"));
        assert_eq!(branch_at(&branches, "/detached"), None);
    }
}
