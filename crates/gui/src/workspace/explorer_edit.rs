//! Changing files from the Solution Explorer: renaming in place, new files and
//! folders named in place, copying a file to paste it into a folder, dragging
//! files and folders into other folders, and deleting them. The engine does the
//! changes; this file is the typing, dragging and asking around them.

use std::path::{Path, PathBuf};

use code_code_core::explorer::{self, NEW_FILE_ID, NEW_FOLDER_ID, Node, NodeKind};
use code_code_core::paths;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use super::WorkspaceView;
use crate::theme;
use crate::ui::icons;
use crate::ui::prompts;

/// A file or folder dragged in the Solution Explorer; it also draws what follows the pointer.
#[derive(Clone)]
pub(super) struct DraggedEntry {
    pub(super) path: PathBuf,
    pub(super) folder: bool,
}

impl Render for DraggedEntry {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name = paths::file_name(&self.path);
        let icon = match self.folder {
            true => Icon::new(IconName::Folder).text_color(rgb(theme::FOLDER)),
            false => {
                let (icon, color) = icons::file_icon(&name);
                Icon::new(icon).text_color(color)
            }
        };
        h_flex()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_sm()
            .child(icon.small())
            .child(name)
    }
}

/// A Solution Explorer row whose name is being typed.
pub(super) struct Naming {
    /// The row that shows the text box.
    pub(super) id: String,
    pub(super) input: Entity<InputState>,
    goal: NamingGoal,
    _subscription: Subscription,
}

/// What the typed name is for.
enum NamingGoal {
    /// Rename the file or folder at this path.
    Rename(PathBuf),
    /// Create a file or a folder in `dir`, typed in a row under the row `parent`.
    Create { dir: PathBuf, parent: String, folder: bool },
}

impl Naming {
    /// The row a new file or folder is named in, and the id of the row it goes under.
    pub(super) fn placeholder(&self) -> Option<(&str, Node)> {
        match &self.goal {
            NamingGoal::Create { parent, .. } => Some((parent.as_str(), Node { id: self.id.clone(), label: String::new(), children: Vec::new() })),
            NamingGoal::Rename(_) => None,
        }
    }
}

impl WorkspaceView {
    /// The row selected in the Solution Explorer.
    fn selected_row(&self, cx: &App) -> Option<String> {
        self.explorer.state.read(cx).selected_item().map(|item| item.id.to_string())
    }

    /// Show what went wrong in the status bar.
    fn report_error(&self, error: anyhow::Error) {
        self.model.update(|w| w.set_status(format!("{error:#}")));
    }

    /// F2: rename the selected file or folder (unless a name is being typed already).
    pub(super) fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.explorer.naming.is_some() {
            return;
        }
        if let Some(id) = self.selected_row(cx) {
            self.begin_rename(&id, window, cx);
        }
    }

    /// Delete: delete the selected file or folder, once confirmed.
    pub(super) fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.explorer.naming.is_some() {
            return;
        }
        if let Some(id) = self.selected_row(cx) {
            self.delete_row(&id, window, cx);
        }
    }

    /// Ask, then delete the file or folder of row `id` for good, as Visual Studio does.
    pub(super) fn delete_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(explorer::kind_of(id), NodeKind::File | NodeKind::Folder) {
            return;
        }
        let Some(path) = explorer::path_of(id) else { return };
        if let Err(error) = self.model.read().check_not_project_folder(&path) {
            self.report_error(error);
            return;
        }
        let answer = prompts::confirm_delete(&paths::file_name(&path), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    match this.update_model(|w| w.delete_path(&path), window, cx) {
                        Ok(()) => {
                            if this.explorer.copied.as_ref().is_some_and(|copied| copied.starts_with(&path)) {
                                this.explorer.copied = None;
                            }
                        }
                        Err(error) => this.report_error(error),
                    }
                });
            }
        })
        .detach();
    }

    /// Ctrl+C: copy the selected file, for Paste.
    pub(super) fn copy_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.selected_row(cx).filter(|id| explorer::kind_of(id) == NodeKind::File).and_then(|id| explorer::path_of(&id)) {
            self.copy_file(path);
        }
    }

    /// Ctrl+V: paste into the selected folder, or into the folder of the selected file.
    pub(super) fn paste_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_row(cx) else { return };
        let folder = self.model.read().folder_at_row(&id);
        if let Some(folder) = folder {
            self.paste_into(&folder);
        }
    }

    /// Whether `dragged` may be dropped on the row `id`.
    pub(super) fn can_drop_on(&self, dragged: &DraggedEntry, id: &str) -> bool {
        self.model.read().folder_at_row(id).is_some_and(|folder| paths::can_move_into(&dragged.path, &folder))
    }

    /// Drop: move the dragged file or folder into the folder at row `id`, and open that folder.
    pub(super) fn drop_on(&mut self, dragged: &DraggedEntry, id: &str, cx: &mut Context<Self>) {
        let Some(folder) = self.model.read().folder_at_row(id) else { return };
        if let Err(error) = self.model.update(|w| w.move_path(&dragged.path, &folder)) {
            self.report_error(error);
            return;
        }
        if explorer::kind_of(id) != NodeKind::File {
            self.refresh_explorer(Some(id), cx);
        }
    }

    /// Turn a file's or folder's row into a text box with its name, as Visual Studio does.
    pub(super) fn begin_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let kind = explorer::kind_of(id);
        if !matches!(kind, NodeKind::File | NodeKind::Folder) {
            return;
        }
        let Some(path) = explorer::path_of(id) else { return };
        if let Err(error) = self.model.read().check_not_project_folder(&path) {
            self.report_error(error);
            return;
        }
        let name = paths::file_name(&path);
        // A file's name is selected without its extension, so typing keeps it.
        let selected = match name.rsplit_once('.') {
            Some((stem, _)) if kind == NodeKind::File && !stem.is_empty() => stem.len(),
            _ => name.len(),
        };
        self.begin_naming(id.to_string(), NamingGoal::Rename(path), &name, selected, window, cx);
    }

    /// Add an empty row under the folder or project `parent` to type a new file's or folder's name in.
    pub(super) fn begin_create(&mut self, parent: &str, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.model.read().folder_of_row(parent) else { return };
        let id = match folder {
            true => NEW_FOLDER_ID,
            false => NEW_FILE_ID,
        };
        self.begin_naming(id.to_string(), NamingGoal::Create { dir, parent: parent.to_string(), folder }, "", 0, window, cx);
    }

    fn begin_naming(&mut self, id: String, goal: NamingGoal, name: &str, selected: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_naming(cx);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.to_string()));
        input.update(cx, |input, cx| {
            input.set_selected_range(0..selected, cx);
            input.focus(window, cx);
        });
        // Enter takes the name; so does clicking elsewhere, as in Visual Studio.
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_naming(true, window, cx),
            InputEvent::Blur => this.finish_naming(false, window, cx),
            _ => {}
        });
        let parent = match &goal {
            NamingGoal::Create { parent, .. } => Some(parent.clone()),
            NamingGoal::Rename(_) => None,
        };
        self.explorer.naming = Some(Naming { id: id.clone(), input, goal, _subscription: subscription });
        self.refresh_explorer(parent.as_deref(), cx);
        self.explorer.state.update(cx, |tree, cx| {
            if let Some(ix) = tree.index_of(&SharedString::from(id)) {
                tree.set_selected_index(Some(ix), cx);
                tree.scroll_to_item(ix, ScrollStrategy::Nearest);
            }
        });
        cx.notify();
    }

    /// Escape: leave the name as it was, or create nothing.
    pub(super) fn cancel_naming(&mut self, cx: &mut Context<Self>) {
        if self.explorer.naming.take().is_some() {
            self.refresh_explorer(None, cx);
            cx.notify();
        }
    }

    /// Rename or create with the name typed. `refocus` gives the tree the keyboard back.
    fn finish_naming(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.explorer.naming.take() else { return };
        let name = naming.input.read(cx).value().trim().to_string();
        self.refresh_explorer(None, cx);
        if refocus {
            self.explorer.state.update(cx, |tree, cx| tree.focus(window, cx));
        }
        if name.is_empty() {
            return;
        }
        let done = match naming.goal {
            NamingGoal::Rename(from) => self.update_model(|w| w.rename_path(&from, &name), window, cx),
            NamingGoal::Create { dir, folder, .. } => self.update_model(|w| w.create_path(&dir, &name, folder), window, cx),
        };
        if let Err(error) = done {
            self.report_error(error);
        }
        cx.notify();
    }

    /// Copy: remember the file for Paste.
    pub(super) fn copy_file(&mut self, path: PathBuf) {
        self.explorer.copied = Some(path);
    }

    /// Whether Paste has a file to paste.
    pub(super) fn can_paste(&self) -> bool {
        self.explorer.copied.as_ref().is_some_and(|p| p.is_file())
    }

    /// Paste the copied file into `folder`.
    pub(super) fn paste_into(&mut self, folder: &Path) {
        let Some(from) = self.explorer.copied.clone() else { return };
        if let Err(error) = self.model.update(|w| w.copy_path(&from, folder)) {
            self.report_error(error);
        }
    }
}
