//! A project's Explorer page: its files as the desktop's explorer lists them, a
//! folder at a time. A folder opens in place, a file in the file viewer; the
//! header's back goes up to the folder above, and off the page from the top.

use agent_chat_ui::theme::Palette;
use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::assets::IconName;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, SharedString, Task, Window};

use crate::machine::Machine;
use crate::phone::{Ask, ui};
use crate::tools::{self, TreeRow};

/// The project's files.
pub(super) struct ExplorerView {
    machine: Entity<Machine>,
    project: RemoteProjectInfo,
    /// The rows opened, from the project's top down, each with the rows below it:
    /// the last one shows.
    trail: Vec<TreeRow>,
    /// Why the last row asked for couldn't be listed.
    error: Option<String>,
    /// The listing on its way; a new one replaces it.
    listing: Option<Task<()>>,
}

impl EventEmitter<Ask> for ExplorerView {}

impl ExplorerView {
    pub(super) fn new(machine: Entity<Machine>, project: RemoteProjectInfo) -> Self {
        Self { machine, project, trail: Vec::new(), error: None, listing: None }
    }

    /// The page is shown: list the project's top, the first time.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        if self.trail.is_empty() {
            self.list(None, false, cx);
        }
    }

    /// List the row at `path` (the project's top when `None`) and show it: above
    /// the rows opened, or in place of the one shown when `again`.
    fn list(&mut self, path: Option<String>, again: bool, cx: &mut Context<Self>) {
        let project = self.project.path.clone();
        let listing = self.machine.read(cx).with_session(move |session| tools::list_files(session, project, path));
        self.listing = Some(cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                match listed {
                    Ok(row) => {
                        if again {
                            this.trail.pop();
                        }
                        this.trail.push(row);
                        this.error = None;
                    }
                    Err(err) => this.error = Some(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
    }

    /// Open `row`: a file in the file viewer, else the rows below it.
    fn open(&mut self, row: &TreeRow, cx: &mut Context<Self>) {
        let Some(path) = row.path.clone() else {
            return;
        };
        if row.is_file() {
            let machine = self.machine.read(cx).profile().id.clone();
            cx.emit(Ask::File { machine, project: Some(self.project.clone()), path });
            return;
        }
        self.list(Some(path), false, cx);
    }

    /// Go back: up to the row above the one shown, or off the page from the
    /// project's top.
    fn back(&mut self, cx: &mut Context<Self>) {
        self.listing = None;
        if self.trail.len() > 1 {
            self.trail.pop();
            self.error = None;
            cx.notify();
        } else {
            cx.emit(Ask::Back);
        }
    }

    /// List the row shown again, as it is now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.trail.last() {
            Some(shown) => self.list(shown.path.clone(), true, cx),
            None => self.list(None, false, cx),
        }
    }

    /// The rows below the one shown, and what to say when there are none.
    fn rows(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(shown) = self.trail.last() else {
            return vec![ui::note("Loading…", p.muted_foreground, p).into_any_element()];
        };
        let mut rows = Vec::new();
        for row in &shown.children {
            let icon = if row.is_file() { IconName::File } else { IconName::Folder };
            let detail = row.children_count.map(|count| count.to_string()).unwrap_or_default();
            let opened = row.clone();
            rows.push(ui::row(
                SharedString::from(format!("explorer-{}", row.label)),
                icon,
                row.label.clone(),
                (detail, p.muted_foreground),
                p,
                cx.listener(move |this, _, _, cx| this.open(&opened, cx)),
            ));
        }
        if rows.is_empty() {
            return vec![ui::note("Nothing here.", p.muted_foreground, p).into_any_element()];
        }
        vec![ui::group(rows, p).into_any_element()]
    }
}

impl Render for ExplorerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let title = match self.trail.len() {
            0 | 1 => format!("{} · Explorer", self.project.name),
            _ => self.trail.last().map(|row| row.label.clone()).unwrap_or_default(),
        };
        let body = ui::page().children(self.rows(&p, cx)).children(self.error.clone().map(|error| ui::note(error, p.danger, &p)));
        let refresh = ui::header_button("refresh-explorer", IconName::RefreshCw, &p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let back = ui::header_button("back", IconName::ArrowLeft, &p).on_click(cx.listener(|this, _, _, cx| this.back(cx)));
        let header = ui::header(Some(back), title, Some(refresh.into_any_element()), &p);
        ui::screen("explorer", header, body)
    }
}
