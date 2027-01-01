//! The workspaces of the machine this engine shows: their copies here ([`Replica`]),
//! attached, kept up to date and sent the commands of this engine's frontends.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use code_code_core::events::{DocumentId, Event, WorkspaceId};
use code_code_core::machine_name::label;
use code_code_core::runtime::{self, LocalFuture, Model, WeakModel};
use code_code_core::workspace::{Command as WorkspaceCommand, Pending, WorkspaceState as _};
use code_code_remote_protocol::calls::Wait;
use code_code_remote_protocol::{PRIVATE_EDITORS, Request, Response, THREADS};

use super::{Answer, Host, Then};
use crate::replica::{CopyOf, Replica, TextEdit, Unsaved};

/// Avoid flashing a message during an ordinary round trip.
pub(super) const WAITING_DELAY: Duration = Duration::from_secs(1);

/// A response belongs to the attachment that sent the request.
pub(super) struct Attachment {
    copy: WeakModel<Replica>,
    generation: u64,
}

impl Attachment {
    fn of(copy: &Model<Replica>) -> Self {
        Self { copy: copy.downgrade(), generation: copy.read().generation() }
    }

    pub(super) fn upgrade(&self) -> Option<Model<Replica>> {
        self.copy.upgrade().filter(|copy| copy.read().generation() == self.generation)
    }
}

/// Keep `copy` attached to the workspace it is the copy of: over `host`, and over the
/// connection `again` gives each time one ended, until the machine refuses it, the user
/// disconnects from the machine or declines to give ssh a password, or something else is
/// done with the copy.
pub(crate) async fn keep_attached(copy: WeakModel<Replica>, mut host: Rc<Host>, again: impl Fn() -> Rc<Host>) {
    let mut failures = 0;
    loop {
        let Some(attaching) = copy.upgrade().map(|copy| host.attach(&copy)) else {
            return;
        };
        if attaching.await.is_ok() {
            failures = 0;
            host.end_of_connection().await;
        } else {
            failures += 1;
        }
        let lost_in = || copy.upgrade().and_then(|copy| copy.read().lost_in());
        let lost = lost_in();
        if lost.is_none() || host.stays_ended() {
            return;
        }
        runtime::sleep(retry_after(failures)).await;
        if lost_in() != lost {
            return;
        }
        host = again();
    }
}

/// How long a copy waits before it attaches again after `failures` attempts in a row:
/// longer the longer the machine stays away, as the chats there do.
pub(crate) fn retry_after(failures: u32) -> Duration {
    match failures {
        0 => Duration::from_millis(500),
        _ => Duration::from_secs(2u64.pow(failures.min(5)).min(30)),
    }
}

impl Host {
    /// Show in `copy` the workspace it is the copy of there, kept up to date from now
    /// on; a thread's only from a machine that checks where the thread works.
    pub(crate) fn attach(self: &Rc<Self>, copy: &Model<Replica>) -> LocalFuture<anyhow::Result<()>> {
        copy.update(|copy| copy.reconnect(self.clone()));
        let (host, copy, generation) = (self.clone(), copy.clone(), copy.read().generation());
        Box::pin(async move {
            let result = host.start_attach(&copy, generation).await;
            if let Err(error) = &result && copy.read().generation() == generation {
                let reason = format!("{error:#}");
                copy.update(|copy| match host.has_ended() {
                    true => copy.lose_connection(reason),
                    false => copy.go_offline(reason),
                });
                host.events.emit(Event::WorkspaceChanged(copy.read().id()));
            }
            result
        })
    }

    async fn start_attach(&self, copy: &Model<Replica>, generation: u64) -> anyhow::Result<()> {
        if *copy.read().of() != CopyOf::Project {
            self.peer().await?.ensure(THREADS, "show a chat thread's workspace")?;
        }
        anyhow::ensure!(copy.read().generation() == generation, "The workspace was disconnected");
        let answer = self.request_attach(copy)?;
        self.ask_within(answer, Wait::Slow.patience()).await?;
        let arrival = copy.read().arrival();
        if let Some(arrival) = arrival {
            let _ = arrival.recv().await;
        }
        Ok(())
    }

    /// Ask for the workspace `copy` is the copy of; the answer fills the copy as soon
    /// as it arrives. A thread's is asked as of the revision the copy was found at.
    pub(super) fn request_attach(&self, copy: &Model<Replica>) -> anyhow::Result<Answer> {
        let (path, asked) = (copy.read().path().to_path_buf(), copy.read().of().clone());
        let request = match &asked {
            CopyOf::Project => Request::Attach { path },
            CopyOf::Thread(Some(target)) => Request::AttachThread { project_path: path, thread_id: target.thread.clone(), expected_revision: target.revision },
            CopyOf::Thread(None) => anyhow::bail!("No thread of the chat works in this workspace any more"),
        };
        Ok(self.request_then(request, Then::Attach(Attachment::of(copy), asked)))
    }

    /// Stop showing in `copy` the workspace it was attached to.
    pub(crate) fn detach(&self, copy: &Model<Replica>) {
        let workspace = copy.read().attached_to();
        copy.update(Replica::disconnect);
        if let Some(workspace) = workspace {
            self.release(workspace, Some(copy));
        }
    }

    /// Detach the workspace the other machine knows as `workspace` once, for `copy`, if
    /// it was attached for a copy still here: the machine goes on sending it while
    /// another attach of it holds.
    pub(super) fn release(&self, workspace: WorkspaceId, copy: Option<&Model<Replica>>) {
        {
            let mut workspaces = self.workspaces.borrow_mut();
            if let (Some(copies), Some(copy)) = (workspaces.get_mut(&workspace), copy) {
                copies.retain(|kept| kept.upgrade().is_some_and(|kept| kept != *copy));
                if copies.is_empty() {
                    workspaces.remove(&workspace);
                }
            }
        }
        drop(self.request(Request::Detach { workspace }));
    }

    /// Send a frontend's command to the workspace `copy` shows. An editor's new text
    /// travels as the change it made, and the copy takes it at once.
    pub(crate) fn send(&self, copy: &Model<Replica>, mut command: WorkspaceCommand) -> Pending {
        let Some(workspace) = copy.read().remote_id() else {
            return Box::pin(std::future::ready(Err(anyhow::anyhow!("Not connected to {}", label(&self.machine)))));
        };
        let tab = match self.speaks(PRIVATE_EDITORS) {
            true => copy.update(|replica| replica.tab_gesture(&mut command)),
            false => None,
        };
        let answer = match command {
            command if let Some(serial) = tab => {
                self.request_then(Request::Command { workspace, command }, Then::Tab(Attachment::of(copy), serial))
            }
            WorkspaceCommand::SetDocumentText { id, text } => {
                let TextEdit { base, delta } = copy.update(|copy| copy.edit(id, text));
                self.request_then(Request::EditDocument { workspace, id, base, delta }, Then::Edit(Attachment::of(copy), id))
            }
            WorkspaceCommand::OpenFile { .. } | WorkspaceCommand::OpenAt { .. } | WorkspaceCommand::OpenUri { .. }
            | WorkspaceCommand::OpenDiff { .. } | WorkspaceCommand::SaveDocument { .. } | WorkspaceCommand::SaveAll
            | WorkspaceCommand::NewTerminalTab | WorkspaceCommand::OpenTerminalIn { .. } | WorkspaceCommand::ToggleTerminalPanel => {
                // A slow command may already have run on the server. Keep waiting
                // for its reply without retrying it or opening a second shell.
                let attachment = Attachment::of(copy);
                let events = self.events.clone();
                let timer = runtime::spawn(async move {
                    runtime::sleep(WAITING_DELAY).await;
                    if let Some(copy) = attachment.upgrade() {
                        copy.update(Replica::request_delayed);
                        events.emit(Event::WorkspaceChanged(copy.read().id()));
                    }
                });
                self.request_then(Request::Command { workspace, command }, Then::Waiting(Attachment::of(copy), timer))
            }
            command => self.request(Request::Command { workspace, command }),
        };
        Box::pin(async move {
            match Self::ask(answer).await? {
                Response::Reply(reply) => Ok(reply),
                _ => anyhow::bail!("Unexpected answer to a command"),
            }
        })
    }

    /// The other machine answered an edit of document `id` that `copy` shows. When it
    /// refused it, the user is told: what they typed gives way to the text there.
    pub(super) fn on_edit_answered(&self, copy: &Model<Replica>, id: DocumentId, result: &Result<Response, String>) {
        copy.update(|copy| copy.edit_answered(id));
        if let Err(error) = result {
            let title = copy.read().document(id).map_or_else(|| "A document".to_string(), |doc| doc.title.clone());
            self.say_not_kept(copy, &title, error);
        }
    }

    /// Tell the user that what they typed in the document `title` of `copy` gave way to
    /// the text there, and `why`.
    fn say_not_kept(&self, copy: &Model<Replica>, title: &str, why: &str) {
        let message = format!("{why}. What was typed last in it on this machine was not kept.");
        self.events.emit(Event::Error { workspace: Some(copy.read().id()), title: format!("{title} was not changed on {}", label(&self.machine)), message });
    }

    /// The other machine answered an attach of `copy` as `asked`: the copy shows that
    /// workspace from now on, unless it no longer attaches as it asked, or the answer is
    /// of another revision: then it lets go of it and attaches again as it is now.
    pub(super) fn on_attached(self: &Rc<Self>, copy: &Model<Replica>, asked: &CopyOf, result: &Result<Response, String>) {
        match result {
            Ok(Response::Attached { workspace, revision }) => {
                let answered = match asked {
                    CopyOf::Project => true,
                    CopyOf::Thread(target) => target.as_ref().map(|target| target.revision) == *revision,
                };
                if !answered || copy.read().of() != asked {
                    self.release(*workspace, None);
                    self.attach_again(copy);
                    return;
                }
                let before = copy.read().attached_to().filter(|before| before != workspace);
                if let Some(before) = before {
                    self.release(before, Some(copy));
                }
                let mut workspaces = self.workspaces.borrow_mut();
                let copies = workspaces.entry(*workspace).or_default();
                if !copies.iter().any(|kept| kept.upgrade().is_some_and(|kept| kept == *copy)) {
                    copies.push(copy.downgrade());
                }
                drop(workspaces);
                copy.update(|copy| copy.attached(*workspace, self.welcome().map(|welcome| welcome.frontend)));
                let reopening = match self.speaks(PRIVATE_EDITORS) {
                    true => copy.read().reopening(),
                    false => Vec::new(),
                };
                if reopening.is_empty() {
                    copy.update(Replica::show_arrived);
                } else {
                    self.reopen(copy, *workspace, reopening);
                }
            }
            Ok(_) => copy.update(|copy| copy.go_offline("unexpected answer".into())),
            Err(error) => {
                copy.update(|copy| copy.go_offline(error.clone()));
                let title = format!("Could not open {} on {}", copy.read().path().display(), label(&self.machine));
                self.events.emit(Event::Error { workspace: Some(copy.read().id()), title, message: error.clone() });
            }
        }
        self.events.emit(Event::WorkspaceChanged(copy.read().id()));
    }

    /// Do `reopening` in `workspace`, which `copy` was attached to, then show it in the
    /// copy with everything open again.
    fn reopen(self: &Rc<Self>, copy: &Model<Replica>, workspace: WorkspaceId, reopening: Vec<WorkspaceCommand>) {
        let active = copy.read().saved_tabs().active;
        let opened = self.request_each(workspace, reopening);
        let (host, attachment) = (self.clone(), Attachment::of(copy));
        runtime::spawn(async move {
            opened.await;
            let Some(views) = attachment.upgrade().map(|copy| copy.read().views_there()) else {
                return;
            };
            host.request_each(workspace, views).await;
            if let Some(copy) = attachment.upgrade() {
                host.show_reopened(&copy, active);
            }
        })
        .detach();
    }

    /// Do `commands` in `workspace`, one after another; done once all are answered,
    /// whatever the answers.
    fn request_each(&self, workspace: WorkspaceId, commands: Vec<WorkspaceCommand>) -> impl Future<Output = ()> + use<> {
        let answers: Vec<Answer> = commands.into_iter().map(|command| self.request(Request::Command { workspace, command })).collect();
        async move {
            for answer in answers {
                let _ = Self::ask(answer).await;
            }
        }
    }

    /// Show in `copy` the workspace it was attached to, with the file at `active` shown,
    /// and send there what was unsaved here; the user is told of what cannot be.
    fn show_reopened(&self, copy: &Model<Replica>, active: Option<PathBuf>) {
        let Unsaved { texts, refused } = copy.update(Replica::show_arrived);
        for (id, text) in texts {
            drop(self.send(copy, WorkspaceCommand::SetDocumentText { id, text }));
        }
        for title in refused {
            self.say_not_kept(copy, &title, "The text changed there while the connection was lost");
        }
        let shown = copy.read().saved_tabs().active;
        if let Some(path) = active.filter(|path| shown.as_ref() != Some(path)) {
            drop(self.send(copy, WorkspaceCommand::OpenFile { path, focus: false }));
        }
        self.events.emit(Event::WorkspaceChanged(copy.read().id()));
    }

    /// The copy no longer matches: let go of what it shows and attach it again, which
    /// sends all of it.
    pub(super) fn resync(&self, copy: &Model<Replica>) {
        let Some(host) = copy.read().host().cloned() else {
            return;
        };
        let was_shown = copy.read().remote_id().is_some();
        self.detach(copy);
        if was_shown {
            copy.update(Replica::discard_documents);
        }
        runtime::spawn(host.attach(copy)).detach();
    }

    /// Attach `copy` again as it is now; it goes offline, saying why, when it cannot.
    fn attach_again(&self, copy: &Model<Replica>) {
        if let Err(error) = self.request_attach(copy) {
            copy.update(|copy| copy.go_offline(format!("{error:#}")));
            self.events.emit(Event::WorkspaceChanged(copy.read().id()));
        }
    }

    /// The copies of the workspace the other machine knows as `workspace`.
    pub(super) fn copies(&self, workspace: WorkspaceId) -> Vec<Model<Replica>> {
        self.workspaces.borrow().get(&workspace).map(|copies| copies.iter().filter_map(WeakModel::upgrade).collect()).unwrap_or_default()
    }
}
