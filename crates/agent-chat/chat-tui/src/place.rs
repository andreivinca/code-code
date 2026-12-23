//! Where a thread works, as the header says it, and the lists that change it: until its
//! first message, the project's checkout or a worktree; and, while it does not work, the
//! branch it works on. The rules are the desktop's (`agent-chat-ui`'s `work_in`).

use std::path::Path;

use code_code_tui_kit::text;
use loft_protocol::{CheckoutOrigin, Thread, ThreadBranch, ThreadWorkspace, WorkIn};

use crate::action::{Action, PopupOf};
use crate::popup::Choice;
use crate::store::Store;

/// Beside a choice that opens a list.
const OPENS: &str = "▸";

/// Where `thread` works, for the header, `branch` being the one checked out in the workspace
/// shown; `None` when it is not known.
pub fn label(thread: &Thread, branch: Option<&str>) -> Option<String> {
    let on = |branch: &str| format!("⎇ {branch}");
    match (&thread.workspace, &thread.checkout_origin) {
        (ThreadWorkspace::Local, Some(_)) => Some(on(branch.unwrap_or("Work in"))),
        (ThreadWorkspace::Local, None) => branch.map(on),
        (ThreadWorkspace::NewWorktree { .. }, origin) => origin.as_ref().map(|origin| format!("New worktree · {}", origin.worktree_name)),
        (ThreadWorkspace::Worktree { path, .. }, Some(_)) => Some(format!("Worktree · {}", folder_name(path))),
        (ThreadWorkspace::Released { path, .. }, Some(_)) => Some(folder_name(path)),
        (ThreadWorkspace::Worktree { branch, .. } | ThreadWorkspace::Released { branch, .. }, None) => Some(on(branch)),
    }
}

/// Whether where `thread` works can be changed: it was made with its project's commit
/// pinned, and its worktree was not removed.
pub fn has_menu(thread: &Thread) -> bool {
    thread.checkout_origin.is_some() && !matches!(thread.workspace, ThreadWorkspace::Released { .. })
}

/// The name of the folder at `path`, which may be on another machine.
fn folder_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned())
}

/// The folder of the worktree made before that `thread` works in, other than its own one of
/// `origin`.
fn made_before<'a>(thread: &'a Thread, origin: &CheckoutOrigin) -> Option<&'a str> {
    match &thread.workspace {
        ThreadWorkspace::Worktree { path, .. } if folder_name(path) != origin.worktree_name => Some(path),
        _ => None,
    }
}

/// The branch `thread` works on, or will.
fn branch_of(store: &Store, thread: &Thread, origin: &CheckoutOrigin) -> String {
    match &thread.workspace {
        ThreadWorkspace::Local => store.places().branch_in(&origin.repo_root).to_string(),
        ThreadWorkspace::NewWorktree { .. } => origin.branch(),
        ThreadWorkspace::Worktree { path, .. } => store.places().branch_in(path).to_string(),
        ThreadWorkspace::Released { branch, .. } => branch.clone(),
    }
}

/// The menu: the project's checkout and the worktree, both only until the first message of
/// `thread`, then the branch.
pub fn choices(store: &Store, thread: &Thread) -> Vec<Choice> {
    let Some(origin) = &thread.checkout_origin else {
        return Vec::new();
    };
    let is_movable = !thread.is_started() && !store.selection_loading(&thread.id);
    let is_local = thread.workspace == ThreadWorkspace::Local;
    let worktree = made_before(thread, origin).map_or_else(|| "New worktree".to_string(), folder_name);
    let branch = branch_of(store, thread, origin);
    let confirm = store.is_unmoved(&thread.id).then(|| Choice::new("Keep current workspace", Action::ConfirmWorkspace(thread.workspace_revision)));
    let places = [
        Choice::new("Existing local checkout", Action::WorkIn(WorkIn::Local)).detail(store.places().branch_in(&origin.repo_root)).chosen(is_local).only_if(is_movable),
        Choice::new("Worktree", Action::Open(PopupOf::Worktrees)).detail(format!("{worktree} {OPENS}")).chosen(!is_local).only_if(is_movable),
        Choice::new("Branch", Action::Open(PopupOf::Branches)).detail(format!("{branch} {OPENS}")),
    ];
    confirm.into_iter().chain(places).collect()
}

/// A new worktree of the own of `thread`, then the repository's worktrees made before.
pub fn worktrees(store: &Store, thread: &Thread) -> Vec<Choice> {
    let Some(origin) = &thread.checkout_origin else {
        return Vec::new();
    };
    let before = made_before(thread, origin);
    let has_own = thread.workspace != ThreadWorkspace::Local && before.is_none();
    let mut choices = vec![Choice::new("New worktree", Action::WorkIn(WorkIn::NewWorktree { branch: None })).detail(origin.worktree_name.clone()).chosen(has_own)];
    let existing = match &store.places().worktrees {
        None => vec![Choice::says("Listing the repository's worktrees…")],
        Some(Err(why)) => vec![Choice::says(why)],
        Some(Ok(all)) if all.is_empty() => vec![Choice::says("The repository has no other worktrees")],
        Some(Ok(all)) => {
            let row = |worktree: &loft_protocol::GitWorktree| {
                let there = Action::WorkIn(WorkIn::Existing { path: worktree.path.clone() });
                Choice::new(folder_name(&worktree.path), there).detail(worktree.branch.clone()).chosen(before == Some(&worktree.path))
            };
            all.iter().map(row).collect()
        }
    };
    choices.extend(existing.into_iter().map(|choice| choice.under("Existing worktrees")));
    choices
}

/// For a worktree not made yet a new branch of its own, then the repository's branches;
/// Git refuses those checked out elsewhere.
pub fn branches(store: &Store, thread: &Thread) -> Vec<Choice> {
    let Some(origin) = &thread.checkout_origin else {
        return Vec::new();
    };
    let mut choices = Vec::new();
    if thread.workspace == ThreadWorkspace::Local {
        choices.push(Choice::says("Switches the project's own files"));
    }
    if thread.workspace.is_new_worktree() {
        choices.push(Choice::new("New branch", Action::SetBranch(None)).detail(origin.own_branch()).chosen(origin.worktree_branch.is_none()));
    }
    match &store.places().branches {
        None => choices.push(Choice::says("Listing the repository's branches…")),
        Some(Err(why)) => choices.push(Choice::says(why)),
        Some(Ok(all)) => {
            let current = branch_of(store, thread, origin);
            choices.extend(all.iter().map(|branch| branch_choice(branch, branch.name == current)));
        }
    }
    choices
}

fn branch_choice(branch: &ThreadBranch, is_current: bool) -> Choice {
    if is_current {
        return Choice::new(&branch.name, Action::Dismiss).chosen(true);
    }
    let elsewhere = branch.checked_out_in.as_deref().map(|path| format!("in {}", folder_name(path)));
    let is_free = elsewhere.is_none();
    Choice::new(&branch.name, Action::SetBranch(Some(branch.name.clone()))).detail(elsewhere.unwrap_or_default()).only_if(is_free)
}

/// `label` as the header's button or text shows it, in `columns` at most.
pub fn fitted(label: &str, columns: u16, has_menu: bool) -> String {
    let label = text::fit(label, usize::from(columns));
    match has_menu {
        true => format!(" {label} ▾ "),
        false => format!(" {label} "),
    }
}
