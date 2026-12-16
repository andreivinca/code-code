//! "Open on <machine>": the machine's folders, to open one as a project
//! there. Only that machine's folders: the phone has no projects of its own.

use std::path::PathBuf;

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::Session;
use code_code_remote_protocol::Listing;
use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::{Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window};

use super::{Ask, PhoneScreen, ui};
use crate::machine::Machine;

/// The machine's folders.
pub(super) struct BrowseScreen {
    machine: Entity<Machine>,
    shown: Shown,
    /// The listing on its way, or the folder opening; a new one replaces it.
    asking: Option<Task<()>>,
}

/// What the screen shows.
enum Shown {
    Loading,
    /// A folder, as listed through the connection that opens it.
    Folder(Listing, Session),
    Failed(String),
}

impl EventEmitter<Ask> for BrowseScreen {}

impl PhoneScreen for BrowseScreen {}

impl BrowseScreen {
    /// The machine's home folder.
    pub(super) fn new(machine: Entity<Machine>, cx: &mut Context<Self>) -> Self {
        let mut screen = Self { machine, shown: Shown::Loading, asking: None };
        screen.list(None, cx);
        screen
    }

    /// Show the folder at `path` there, else its home folder.
    fn list(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.shown = Shown::Loading;
        let listing = self.machine.read(cx).with_session(move |session| async move { Ok((session.list_directory(path).await?, session)) });
        self.asking = Some(cx.spawn(async move |this, cx| {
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

    /// Open the folder or project file at `path` as a project there, through
    /// `seen`, the connection its folder was listed through, and show it.
    fn open(&mut self, path: PathBuf, seen: &Session, cx: &mut Context<Self>) {
        let machine = self.machine.read(cx);
        let id = machine.profile().id.clone();
        let opening = machine.change(seen, move |session| async move { session.open_project(path).await });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let opened: anyhow::Result<RemoteProjectInfo> = opening.await;
            let _ = this.update(cx, |this, cx| match opened {
                Ok(project) => cx.emit(Ask::Opened { machine: id, project }),
                Err(err) => {
                    this.shown = Shown::Failed(format!("{err:#}"));
                    cx.notify();
                }
            });
        }));
    }

    /// What the folder `listing` holds, listed through `seen`, each to go into or open.
    fn folder(&self, listing: &Listing, seen: &Session, name: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let here = listing.path.clone();
        let through = seen.clone();
        let open_here = ui::action("open-folder", "Open this folder", true, p).on_click(cx.listener(move |this, _, _, cx| this.open(here.clone(), &through, cx)));
        let about = v_flex()
            .gap_2()
            .child(ui::code(listing.path.to_string_lossy().into_owned(), p))
            .child(ui::footnote(format!("Opening a folder adds it to {name}'s projects, where the desktop sees it too."), p));
        let mut rows = Vec::new();
        if let Some(parent) = listing.parent.clone() {
            rows.push(ui::row("up", IconName::ArrowUp, "..", ("", p.muted_foreground), p, cx.listener(move |this, _, _, cx| this.list(Some(parent.clone()), cx))));
        }
        for (ix, entry) in listing.entries.iter().enumerate() {
            let path = entry.path.clone();
            let id = SharedString::from(format!("entry-{ix}"));
            let row = match entry.folder {
                true => ui::row(id, IconName::Folder, entry.name.clone(), (String::new(), p.muted_foreground), p, cx.listener(move |this, _, _, cx| this.list(Some(path.clone()), cx))).into_any_element(),
                false => {
                    let kind = (format!("Open as {}", entry.kind.clone().unwrap_or_default()), p.muted_foreground);
                    let through = seen.clone();
                    ui::row(id, IconName::File, entry.name.clone(), kind, p, cx.listener(move |this, _, _, cx| this.open(path.clone(), &through, cx))).into_any_element()
                }
            };
            rows.push(row);
        }
        let mut shown = vec![about.into_any_element(), ui::actions().child(open_here).into_any_element()];
        if !rows.is_empty() {
            shown.push(ui::group(rows, p).into_any_element());
        }
        shown
    }
}

impl Render for BrowseScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let name = self.machine.read(cx).profile().name.clone();
        let shown = match &self.shown {
            Shown::Loading => vec![ui::note("Loading…", p.muted_foreground, &p).into_any_element()],
            Shown::Folder(listing, seen) => self.folder(listing, seen, &name, &p, cx),
            Shown::Failed(why) => vec![ui::note(why.clone(), p.danger, &p).into_any_element()],
        };
        let header = ui::header(Some(ui::back(cx)), format!("Open on {name}"), None, &p);
        ui::screen("browse", header, ui::page().children(shown))
    }
}
