//! `Open on <machine>`: the machine's folders, to open one as a project
//! there, or to make a new one in. Only that machine's folders: the phone has no projects of its own.

use std::path::PathBuf;

use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::{OutcomeUnknown, Session, calls};
use code_code_remote_protocol::Listing;
use code_code_touch_kit::PalettePrompt;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::{App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _, Window};

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;
use crate::phone::colors::Palette;

/// The machine's folders.
pub(super) struct BrowseScreen {
    machine: Entity<Machine>,
    shown: Shown,
    /// Why the last opening, or new folder, failed, over the folder listed again.
    error: Option<String>,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
    /// The project opening, while nothing else may be listed or opened.
    opening: Option<Task<()>>,
}

/// What the screen shows.
enum Shown {
    Loading,
    /// A folder, as listed through the connection that opens it.
    Folder(Listing, Session),
    /// The folder or project file at `path` opening as a project, from the
    /// folder `listing`.
    Opening { path: PathBuf, listing: Listing },
    Failed(String),
}

impl EventEmitter<Ask> for BrowseScreen {}

impl PhoneScreen for BrowseScreen {}

impl BrowseScreen {
    /// The machine's home folder.
    pub(super) fn new(machine: Entity<Machine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&machine, |this, machine, cx| this.follow(&machine, cx)).detach();
        let mut screen = Self { machine, shown: Shown::Loading, error: None, listing: None, opening: None };
        screen.list(None, cx);
        screen
    }

    /// List the folder shown again once `machine` is connected again since
    /// it was listed, so that what it opens goes through the new connection.
    fn follow(&mut self, machine: &Entity<Machine>, cx: &mut Context<Self>) {
        let Shown::Folder(listing, seen) = &self.shown else {
            return;
        };
        let Some(session) = machine.read(cx).session() else {
            return;
        };
        if session == *seen {
            return;
        }
        let path = listing.path.clone();
        self.list(Some(path), cx);
    }

    /// Go to the folder at `path`, unless a project is opening.
    fn visit(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        self.error = None;
        self.list(Some(path), cx);
    }

    /// Show the folder at `path` there, else its home folder.
    fn list(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.shown = Shown::Loading;
        let listing = self.machine.read(cx).with_session(move |session| async move { Ok((session.call(calls::list_directory(path)).await?, session)) });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.shown = match listed {
                    Ok((listing, session)) => Shown::Folder(listing, session),
                    Err(err) => Shown::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Ask in `window` for the name of a new folder in the folder shown,
    /// unless a project is opening.
    fn ask_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Shown::Folder(listing, seen), None) = (&self.shown, &self.opening) else {
            return;
        };
        let (parent, seen, screen) = (listing.path.clone(), seen.clone(), cx.weak_entity());
        let prompt = PalettePrompt { id: "new-folder-name", icon: IconName::Folder, placeholder: "Name of the new folder".into(), value: String::new() };
        let create = move |typed: &str, _: &mut Window, cx: &mut App| {
            let name = typed.trim().to_owned();
            if !name.is_empty() {
                let _ = screen.update(cx, |screen, cx| screen.create_folder(parent.clone(), name, &seen, cx));
            }
        };
        prompt.ask(create, window, cx);
    }

    /// Make a folder named `name` in `parent` there, through `seen`, the
    /// connection that one was listed through, and show it. When it fails,
    /// `parent` is listed again, under why.
    fn create_folder(&mut self, parent: PathBuf, name: String, seen: &Session, cx: &mut Context<Self>) {
        self.error = None;
        self.shown = Shown::Loading;
        let creating = self.machine.read(cx).change(seen, {
            let parent = parent.clone();
            move |session| async move { Ok((session.call(calls::create_folder(parent, name)).await?, session)) }
        });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let created = creating.await;
            let _ = this.update(cx, |this, cx| match created {
                Ok((listing, session)) => {
                    this.shown = Shown::Folder(listing, session);
                    cx.notify();
                }
                Err(err) => {
                    this.error = Some(format!("{err:#}"));
                    this.list(Some(parent), cx);
                }
            });
        }));
        cx.notify();
    }

    /// Open the folder or project file at `path` as a project there, through
    /// the connection its folder was listed through, and show it; one at a
    /// time. When it fails, the folder is listed again, under why; when its
    /// answer was lost, the project is shown if the machine lists it once
    /// connected again.
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let (Shown::Folder(listing, seen), None) = (&self.shown, &self.opening) else {
            return;
        };
        let (listing, seen) = (listing.clone(), seen.clone());
        self.error = None;
        self.listing = None;
        self.shown = Shown::Opening { path: path.clone(), listing };
        cx.notify();
        let opening = self.machine.read(cx).change(&seen, {
            let path = path.clone();
            move |session| async move { session.call(calls::open_project(path)).await }
        });
        self.opening = Some(cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| match opened {
                Err(unanswered) if unanswered.is::<OutcomeUnknown>() => this.look_for(path, unanswered, cx),
                opened => this.opened(opened, cx),
            });
        }));
    }

    /// Look for the project opened at `path` in the machine's list, read once
    /// it is connected, its opening having gone `unanswered`: shown when it is
    /// the one project the list has at that path (never one in that folder),
    /// else why it went unanswered is.
    fn look_for(&mut self, path: PathBuf, unanswered: anyhow::Error, cx: &mut Context<Self>) {
        let projects = self.machine.read(cx).with_session(|session| async move { session.call(calls::list_projects()).await });
        self.opening = Some(cx.spawn(async move |this, cx| {
            let listed = projects.await.ok().and_then(|projects| {
                let mut found = projects.into_iter().filter(|project| project.path == path);
                found.next().filter(|_| found.next().is_none())
            });
            let _ = this.update(cx, |this, cx| this.opened(listed.ok_or(unanswered), cx));
        }));
    }

    /// Show the project `opened`, else why it didn't open over its folder
    /// listed again.
    fn opened(&mut self, opened: anyhow::Result<RemoteProjectInfo>, cx: &mut Context<Self>) {
        self.opening = None;
        match opened {
            Ok(project) => cx.emit(Ask::Opened { machine: self.machine.read(cx).id().to_owned(), project }),
            Err(err) => {
                let folder = match &self.shown {
                    Shown::Opening { listing, .. } => Some(listing.path.clone()),
                    _ => None,
                };
                self.error = Some(format!("{err:#}"));
                self.list(folder, cx);
            }
        }
    }

    /// The projects the machine's plugins make from a form (a SQL server), as
    /// `seen`, the connection the folder was listed through, offers them: a
    /// group of rows, each opening its form; none when it offers none.
    fn forms(&self, seen: &Session, p: &Palette, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let forms = &seen.welcome().forms;
        if forms.is_empty() {
            return None;
        }
        let machine = self.machine.read(cx).id().to_owned();
        let rows = forms.iter().map(|(kind, form)| {
            let ask = Ask::Create { machine: machine.clone(), kind: kind.clone() };
            ui::row(SharedString::from(format!("form-{kind}")), IconName::Plus, format!("{}…", form.title), ("", p.muted_foreground), p, cx.listener(move |_, _, _, cx| cx.emit(ask.clone())))
        });
        Some(ui::group(rows, p).into_any_element())
    }

    /// What the folder `listing` holds, each to go into or open.
    fn folder(&self, listing: &Listing, name: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let here = listing.path.clone();
        let open_here = ui::action("open-folder", "Open this folder", true, p).on_click(cx.listener(move |this, _, _, cx| this.open(here.clone(), cx)));
        let new_folder = ui::action("new-folder", "New folder…", false, p).on_click(cx.listener(|this, _, window, cx| this.ask_new_folder(window, cx)));
        let about = v_flex()
            .gap_2()
            .child(ui::code(listing.path.to_string_lossy().into_owned(), p))
            .child(ui::footnote(format!("Opening a folder adds it to {name}'s projects, where the desktop sees it too."), p));
        let mut rows = Vec::new();
        if let Some(parent) = listing.parent.clone() {
            rows.push(ui::row("up", IconName::ArrowUp, "..", ("", p.muted_foreground), p, cx.listener(move |this, _, _, cx| this.visit(parent.clone(), cx))));
        }
        for (ix, entry) in listing.entries.iter().enumerate() {
            let path = entry.path.clone();
            let id = SharedString::from(format!("entry-{ix}"));
            let row = match entry.folder {
                true => ui::row(id, IconName::Folder, entry.name.clone(), (String::new(), p.muted_foreground), p, cx.listener(move |this, _, _, cx| this.visit(path.clone(), cx))).into_any_element(),
                false => {
                    let kind = (format!("Open as {}", entry.kind.clone().unwrap_or_default()), p.muted_foreground);
                    ui::row(id, IconName::File, entry.name.clone(), kind, p, cx.listener(move |this, _, _, cx| this.open(path.clone(), cx))).into_any_element()
                }
            };
            rows.push(row);
        }
        let mut shown = vec![about.into_any_element(), ui::actions().child(open_here).child(new_folder).into_any_element()];
        if !rows.is_empty() {
            shown.push(ui::group(rows, p).into_any_element());
        }
        shown
    }
}

impl Render for BrowseScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let name = self.machine.read(cx).name().to_owned();
        let error = self.error.clone().map(|why| ui::note(why, p.danger, &p).id("open-error").test_support().into_any_element());
        let shown = match &self.shown {
            Shown::Loading => vec![ui::note("Loading…", p.muted_foreground, &p).into_any_element()],
            Shown::Folder(listing, seen) => {
                let forms = self.forms(seen, &p, cx);
                forms.into_iter().chain(self.folder(listing, &name, &p, cx)).collect()
            }
            Shown::Opening { path, .. } => {
                vec![ui::note(format!("Opening {}…", path.to_string_lossy()), p.muted_foreground, &p).id("opening").test_support().into_any_element()]
            }
            Shown::Failed(why) => vec![ui::note(why.clone(), p.danger, &p).into_any_element()],
        };
        let header = ui::header(Some(ui::back(cx)), format!("Open on {name}"), None, &p);
        let guard = match &self.shown {
            Shown::Folder(listing, _) => Some(code_code_touch_kit::page_scroll_guard(
                SharedString::from(listing.path.to_string_lossy().into_owned()), window, cx,
            )),
            _ => None,
        };
        ui::screen("browse", header, ui::page().children(guard).children(error).children(shown))
    }
}
