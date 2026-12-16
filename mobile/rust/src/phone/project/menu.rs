//! A project's list of pages: its chat, explorer, search, changes and run, each
//! opening above the list, which Back from any of them comes back to.

use code_code_core::plugin::remote::RemoteProjectInfo;
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Window};

use super::{Page, ProjectScreen};
use crate::chats::SharedChats;
use crate::machine::Machine;
use crate::phone::colors::Palette;
use crate::phone::{Ask, PhoneScreen, ui};

/// A project's list of pages.
pub struct ProjectMenu {
    project: RemoteProjectInfo,
    /// The project's pages, kept while the list is, so that its chat stays where it was.
    pages: Entity<ProjectScreen>,
}

impl EventEmitter<Ask> for ProjectMenu {}

impl PhoneScreen for ProjectMenu {}

impl ProjectMenu {
    /// The pages of `project` of `machine`, its chat's threads kept in `chats`.
    pub fn new(machine: Entity<Machine>, project: RemoteProjectInfo, chats: SharedChats, cx: &mut Context<Self>) -> Self {
        let pages = cx.new(|_| ProjectScreen::project(machine, project.clone(), chats));
        Self { project, pages }
    }

    /// The project's pages.
    pub(in crate::phone) fn pages(&self) -> Entity<ProjectScreen> {
        self.pages.clone()
    }

    /// Show `page` above the list.
    fn open(&mut self, page: Page, cx: &mut Context<Self>) {
        cx.emit(Ask::Page { pages: self.pages.clone(), page });
    }
}

impl Render for ProjectMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let rows = Page::ALL.map(|page| {
            let described = page.described();
            let id = format!("menu-{}", described.name);
            ui::row(id, described.icon, described.label, ("", p.muted_foreground), &p, cx.listener(move |this, _, _, cx| this.open(page, cx)))
        });
        let header = ui::header(Some(ui::back(cx)), self.project.name.clone(), None, &p);
        ui::screen("project-menu", header, ui::page().child(ui::group(rows, &p)))
    }
}
