//! Which workspace a project shows with the thread its chat shows: the thread's own,
//! when its chat bound it to one, else the project's original. A thread whose
//! workspace cannot show yet (its worktree is made when its first message is sent) or
//! at all shows a notice in place of the project's editors, never the original's files
//! beside it. The chat says which thread it shows; the window alone decides what the
//! project shows, so a thread's work in the background never takes the user there.
//!
//! Each time the chat shows another thread, or the thread it shows moves, it asks the
//! window anew ([`Shell::select_chat_thread`]): the newest request only is shown. A
//! thread's own workspace is found off the window's thread, a notice in place of the
//! editors meanwhile, and shown once found unless another request came since; one found
//! too late stays loaded for when it is asked for again.

use std::rc::Rc;

use agent_chat_ui::store::AppStore;
use code_code_chat::bindings;
use code_code_chat::control::WorkIn;
use code_code_core::Ide;
use code_code_core::ide::{BindingState, ResolvedWorkspace, ThreadBinding, WorkspaceRequest};
use code_code_core::state::ChatProject;
use gpui_kit::*;
use loft_protocol::ThreadId;

use super::Shell;
use super::chat::chat_project;
use crate::workspace::{NoticeAction, ThreadNotice};

/// Where the thread a project's chat shows works, as the project shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ShownThread {
    /// In the project's original workspace: the chat shows its list, or a thread bound
    /// to none or to the original.
    Original,
    /// In the workspace of its own its chat bound it to.
    Own(ThreadBinding),
    /// In one that cannot show now: a worktree made when its first message is sent, or
    /// a workspace that cannot be opened.
    Pending(ThreadBinding),
}

impl ShownThread {
    /// Where `thread`, as the chat's host keeps it, works; the original's for none.
    pub(super) fn of(thread: Option<&loft_protocol::Thread>) -> Self {
        match thread.and_then(bindings::binding_of) {
            None => ShownThread::Original,
            Some(binding) if binding.state != BindingState::Ready => ShownThread::Pending(binding),
            Some(binding) if binding.shares_original() => ShownThread::Original,
            Some(binding) => ShownThread::Own(binding),
        }
    }

    /// What shows in place of the project's editors while the thread's workspace cannot
    /// show; its buttons ask the chat's `store` to make the worktree now, or to have the
    /// thread work in the project instead.
    pub(super) fn notice(&self, store: &Entity<AppStore>) -> Option<Rc<ThreadNotice>> {
        let ShownThread::Pending(binding) = self else {
            return None;
        };
        let thread = ThreadId(binding.thread.clone());
        let notice = match (&binding.state, &binding.checkout) {
            (BindingState::Draft, Some(checkout)) => ThreadNotice {
                title: format!("This thread will work in worktree {}", checkout.name).into(),
                detail: format!(
                    "It is made from {} at {}, without the project's uncommitted changes, as soon as it is chosen or the thread's first message is sent.",
                    checkout.base_branch,
                    short(&checkout.base_oid)
                )
                .into(),
                actions: vec![
                    action("Open IDE", store, thread.clone(), |store, thread, cx| store.prepare_thread_workspace(thread, cx)),
                    action("Work in the Project Instead", store, thread, |store, thread, cx| store.set_thread_workspace(thread, WorkIn::Local, cx)),
                ],
            },
            (BindingState::Draft, None) => ThreadNotice { title: "This thread's workspace is made when its first message is sent".into(), detail: SharedString::default(), actions: Vec::new() },
            (BindingState::Unavailable(reason), _) => ThreadNotice { title: "This thread's workspace cannot be opened".into(), detail: reason.clone().into(), actions: Vec::new() },
            (BindingState::Ready, _) => return None,
        };
        Some(Rc::new(notice))
    }
}

/// A request of a project's chat to show the workspace of the thread it shows, as the
/// window took it.
struct SelectionTicket {
    /// Which request it is: one found after a newer one was made is not shown.
    generation: u64,
    owner: ChatProject,
    /// Where the thread works, as the chat's `store` kept it then.
    shown: ShownThread,
    store: WeakEntity<AppStore>,
}

/// A button that has `store` do `run` with `thread`.
fn action(label: &'static str, store: &Entity<AppStore>, thread: ThreadId, run: fn(&mut AppStore, ThreadId, &mut Context<AppStore>)) -> NoticeAction {
    let store = store.downgrade();
    NoticeAction {
        label: label.into(),
        run: Rc::new(move |_, cx| {
            let _ = store.update(cx, |store, cx| run(store, thread.clone(), cx));
        }),
    }
}

/// A button that has `shell` do `run`.
fn shell_action(label: &'static str, shell: &WeakEntity<Shell>, run: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) -> NoticeAction {
    let shell = shell.clone();
    NoticeAction {
        label: label.into(),
        run: Rc::new(move |window, cx| {
            let _ = shell.update(cx, |shell, cx| run(shell, window, cx));
        }),
    }
}

/// The first characters of commit `oid`, as Git shows it short.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

impl Shell {
    /// The chat of `project` shows a thread that works in `shown`, as its `store` keeps
    /// it: while the project shows, a request that supersedes those before it, showing it
    /// with that workspace: the original at once; a thread's own once found, a notice in
    /// place of the editors until then, or for good when it cannot be opened.
    pub(super) fn select_chat_thread(&mut self, project: ChatProject, shown: ShownThread, store: WeakEntity<AppStore>, window: &mut Window, cx: &mut Context<Self>) {
        let ix = {
            let ide = self.ide.read();
            ide.active().filter(|&ix| chat_project(&ide, ix) == project)
        };
        let Some(ix) = ix else {
            return;
        };
        self.selection += 1;
        let generation = self.selection;
        let binding = match &shown {
            ShownThread::Own(binding) => binding.clone(),
            ShownThread::Original | ShownThread::Pending(_) => {
                let notice = store.upgrade().and_then(|store| shown.notice(&store));
                if self.ide.read().selected_thread().is_some()
                    && let Err(error) = self.ide.update(|ide| ide.show_original(ix))
                {
                    self.show_error("Could not show the project", &format!("{error:#}"), cx);
                }
                self.notice = notice.map(|notice| (project, notice));
                self.sync(window, cx);
                return;
            }
        };
        if self.ide.read().presents(&project, &binding.thread, binding.revision) {
            self.notice = None;
            self.show_notice(cx);
            return;
        }
        self.notice = Some((project.clone(), Rc::new(self.opening_notice(&project, &binding, cx))));
        self.show_notice(cx);
        let request = WorkspaceRequest::Bound { owner: project.clone(), binding: Box::new(binding) };
        let ticket = SelectionTicket { generation, owner: project, shown, store };
        let ide = self.ide.clone();
        cx.spawn_in(window, async move |this, cx| {
            let resolved = Ide::resolve_workspace(&ide, request).await;
            let _ = this.update_in(cx, |this, window, cx| this.commit_selection(ticket, resolved, window, cx));
        })
        .detach();
    }

    /// Show `resolved`, found for `ticket`, unless a newer request came since; when it
    /// could not be found or shown, a notice in place of the editors says why.
    fn commit_selection(&mut self, ticket: SelectionTicket, resolved: anyhow::Result<ResolvedWorkspace>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection != ticket.generation {
            return;
        }
        match resolved.and_then(|resolved| self.ide.update(|ide| ide.present(&resolved))) {
            Ok(()) => self.notice = None,
            Err(error) => {
                let notice = self.unavailable_notice(&ticket.owner, ticket.shown, ticket.store, &error, cx);
                self.notice = Some((ticket.owner, Rc::new(notice)));
            }
        }
        self.sync(window, cx);
    }

    /// Show the project shown with the workspace of the thread it showed last, as the
    /// last session left it, whether the Chat panel shows or not: its chat opens at that
    /// thread and asks for it.
    pub(super) fn restore_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (chat, _, _) = self.chats();
        let Some(chat) = chat else {
            return;
        };
        let Some(thread) = self.ide.read().saved_thread_selection(chat.index) else {
            return;
        };
        self.chat.update(cx, |panel, cx| panel.restore(chat, thread, window, cx));
    }

    /// Show the project at `ix` with its original workspace, as asked for itself (its
    /// row clicked, its number pressed): its chat leaves a thread working elsewhere for
    /// its list, so no thread shows beside a workspace it does not work in. Remembered.
    pub(super) fn show_project(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selection += 1;
        if let Err(error) = self.ide.update(|ide| ide.show_original(ix)) {
            let path = self.ide.read().projects().get(ix).map(|project| project.path().to_path_buf());
            if let Some(path) = path {
                self.report_open_error(&path, &error, cx);
            }
        }
        let project = self.ide.read().projects().get(ix).map(|project| project.chat_project());
        if let Some(project) = project {
            self.chat.update(cx, |panel, cx| panel.leave_own_workspace(&project, cx));
            self.notice = self.notice.take().filter(|(owner, _)| *owner != project);
        }
        self.sync(window, cx);
    }

    /// The notice shown while the workspace the thread of `binding`, of `project`, works
    /// in is being found.
    fn opening_notice(&self, project: &ChatProject, binding: &ThreadBinding, cx: &mut Context<Self>) -> ThreadNotice {
        let shell = cx.entity().downgrade();
        let where_ = binding.label.clone().unwrap_or_else(|| binding.cwd.display().to_string());
        ThreadNotice { title: "Opening this thread's workspace".into(), detail: where_.into(), actions: vec![self.original_action(project, &shell)] }
    }

    /// The notice shown when the workspace a thread of `project` works in, `shown`,
    /// could not be found or shown, for `error`: Retry asks again, as the chat's `store`
    /// keeps the thread then.
    fn unavailable_notice(&self, project: &ChatProject, shown: ShownThread, store: WeakEntity<AppStore>, error: &anyhow::Error, cx: &mut Context<Self>) -> ThreadNotice {
        let shell = cx.entity().downgrade();
        let owner = project.clone();
        let retry = shell_action("Retry", &shell, move |shell, window, cx| shell.select_chat_thread(owner.clone(), shown.clone(), store.clone(), window, cx));
        ThreadNotice { title: "This thread's workspace cannot be opened".into(), detail: format!("{error:#}").into(), actions: vec![retry, self.original_action(project, &shell)] }
    }

    /// A button that shows `project` with its original workspace ([`Self::show_project`]).
    fn original_action(&self, project: &ChatProject, shell: &WeakEntity<Shell>) -> NoticeAction {
        let project = project.clone();
        shell_action("Open Original", shell, move |shell, window, cx| {
            let ix = shell.ide.read().owner_index(&project);
            if let Ok(ix) = ix {
                shell.show_project(ix, window, cx);
            }
        })
    }

    /// Show the notice where it belongs: in place of the editors of the workspace its
    /// project shows, while that project shows; nowhere else.
    pub(super) fn show_notice(&self, cx: &mut Context<Self>) {
        let shown = {
            let ide = self.ide.read();
            ide.active().map(|ix| chat_project(&ide, ix))
        };
        let notice = self.notice.as_ref().filter(|(owner, _)| Some(owner) == shown.as_ref()).map(|(_, notice)| notice.clone());
        for (id, view) in &self.views {
            let notice = notice.clone().filter(|_| Some(*id) == self.shown);
            view.update(cx, |view, cx| view.set_notice(notice, cx));
        }
    }
}
