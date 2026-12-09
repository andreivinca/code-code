//! Changing files from the Solution Explorer: renaming in place, new files and
//! folders named in place, copying a file to paste it into a folder, dragging
//! files and folders into other folders, and deleting them.

use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::*;

use super::Workspace;
use crate::explorer::{self, NEW_FILE_ID, NEW_FOLDER_ID, Node, NodeKind};
use crate::paths::{self, same_path};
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

impl Workspace {
    /// The folder a row stands for, where new and pasted files go: a folder, or a project's.
    pub(super) fn folder_of_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::Folder => explorer::path_of(id),
            NodeKind::Project => explorer::project_of(id).and_then(|ix| self.solution().map(|s| s.projects[ix].dir.clone())),
            _ => None,
        }
    }

    /// The row selected in the Solution Explorer.
    fn selected_row(&self, cx: &App) -> Option<String> {
        self.explorer.state.read(cx).selected_item().map(|item| item.id.to_string())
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
        if let Err(error) = self.check_not_project_folder(&path) {
            self.set_status(format!("{error:#}"), cx);
            return;
        }
        let answer = prompts::confirm_delete(&paths::file_name(&path), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Err(error) = this.delete_path(&path, window, cx) {
                        this.set_status(format!("{error:#}"), cx);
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
        if let Some(folder) = self.folder_at_row(&id) {
            self.paste_into(&folder, cx);
        }
    }

    /// Where pasting or dropping on a row puts things: into the folder or project
    /// the row is, or into the folder of the file it is.
    pub(super) fn folder_at_row(&self, id: &str) -> Option<PathBuf> {
        match explorer::kind_of(id) {
            NodeKind::File => explorer::path_of(id).and_then(|p| p.parent().map(Path::to_path_buf)),
            _ => self.folder_of_row(id),
        }
    }

    /// Whether `dragged` may be dropped on the row `id`.
    pub(super) fn can_drop_on(&self, dragged: &DraggedEntry, id: &str) -> bool {
        self.folder_at_row(id).is_some_and(|folder| paths::can_move_into(&dragged.path, &folder))
    }

    /// Drop: move the dragged file or folder into the folder at row `id`, and open that folder.
    pub(super) fn drop_on(&mut self, dragged: &DraggedEntry, id: &str, cx: &mut Context<Self>) {
        let Some(folder) = self.folder_at_row(id) else { return };
        if let Err(error) = self.move_path(&dragged.path, &folder, cx) {
            self.set_status(format!("{error:#}"), cx);
            return;
        }
        if explorer::kind_of(id) != NodeKind::File {
            self.explorer.refresh(Some(id), cx);
        }
    }

    /// Turn a file's or folder's row into a text box with its name, as Visual Studio does.
    pub(super) fn begin_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let kind = explorer::kind_of(id);
        if !matches!(kind, NodeKind::File | NodeKind::Folder) {
            return;
        }
        let Some(path) = explorer::path_of(id) else { return };
        if let Err(error) = self.check_not_project_folder(&path) {
            self.set_status(format!("{error:#}"), cx);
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
        let Some(dir) = self.folder_of_row(parent) else { return };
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
        self.explorer.refresh(parent.as_deref(), cx);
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
            self.explorer.refresh(None, cx);
            cx.notify();
        }
    }

    /// Rename or create with the name typed. `refocus` gives the tree the keyboard back.
    fn finish_naming(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.explorer.naming.take() else { return };
        let name = naming.input.read(cx).value().trim().to_string();
        self.explorer.refresh(None, cx);
        if refocus {
            self.explorer.state.update(cx, |tree, cx| tree.focus(window, cx));
        }
        if name.is_empty() {
            return;
        }
        let done = match naming.goal {
            NamingGoal::Rename(from) => self.rename_path(&from, &name, cx),
            NamingGoal::Create { dir, folder, .. } => self.create_path(&dir, &name, folder, window, cx),
        };
        if let Err(error) = done {
            self.set_status(format!("{error:#}"), cx);
        }
        cx.notify();
    }

    /// Open documents and breakpoints in what moved go with it.
    fn follow_move(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        self.navigation.rename(from, to);
        for ix in 0..self.docs.len() {
            let Some(path) = paths::moved(&self.docs[ix].path, from, to) else { continue };
            if let Some(marks) = &self.docs[ix].debug_marks {
                self.move_debug_marks(marks, &path, cx);
            }
            if let Some(editor) = self.docs[ix].editor().cloned() {
                let old = self.docs[ix].path.clone();
                self.csharp_doc_moved(&editor, &old, &path, cx);
            }
            let doc = &mut self.docs[ix];
            doc.title = paths::file_name(&path).into();
            doc.path = path;
        }
        self.marks.borrow_mut().breakpoints.rename(from, to);
        self.persist();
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
    pub(super) fn paste_into(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let Some(from) = self.explorer.copied.clone() else { return };
        if let Err(error) = self.copy_path(&from, folder, cx) {
            self.set_status(format!("{error:#}"), cx);
        }
    }
}

/// The file operations of the Solution Explorer, which agents use over MCP too.
/// Each returns where the file or folder is now, and keeps open editors and
/// breakpoints with what moved or went.
impl Workspace {
    /// Rename the file or folder `from` to `name` (in the same folder).
    pub fn rename_path(&mut self, from: &Path, name: &str, cx: &mut Context<Self>) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.exists(), "No such file or folder: {}", from.display());
        self.check_not_project_folder(from)?;
        if name == paths::file_name(from) {
            return Ok(from.to_path_buf());
        }
        check_name(name)?;
        let to = from.with_file_name(name);
        // A change of case only is the same file on Windows.
        anyhow::ensure!(!to.exists() || same_path(&to, from), "'{name}' already exists");
        fs::rename(from, &to).map_err(|e| anyhow::anyhow!("Could not rename {}: {e}", paths::file_name(from)))?;
        self.follow_move(from, &to, cx);
        self.rescan_tree(false, cx);
        Ok(to)
    }

    /// Create an empty file (opened in the editor) or a folder named `name` in `dir`.
    pub fn create_path(&mut self, dir: &Path, name: &str, folder: bool, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(dir.is_dir(), "No such folder: {}", dir.display());
        check_name(name)?;
        let path = dir.join(name);
        anyhow::ensure!(!path.exists(), "'{name}' already exists");
        if folder {
            fs::create_dir(&path).map_err(|e| anyhow::anyhow!("Could not create folder {name}: {e}"))?;
        } else {
            fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| anyhow::anyhow!("Could not create {name}: {e}"))?;
            self.open_file(&path, true, window, cx);
        }
        self.rescan_tree(false, cx);
        Ok(path)
    }

    /// Move the file or folder `from` into `folder`, keeping its name.
    pub fn move_path(&mut self, from: &Path, folder: &Path, cx: &mut Context<Self>) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.exists(), "No such file or folder: {}", from.display());
        anyhow::ensure!(folder.is_dir(), "No such folder: {}", folder.display());
        self.check_not_project_folder(from)?;
        let name = paths::file_name(from);
        anyhow::ensure!(paths::can_move_into(from, folder), "'{name}' cannot move into {}", folder.display());
        let to = folder.join(&name);
        anyhow::ensure!(!to.exists(), "'{name}' already exists in {}", paths::file_name(folder));
        fs::rename(from, &to).map_err(|e| anyhow::anyhow!("Could not move {name}: {e}"))?;
        self.follow_move(from, &to, cx);
        self.rescan_tree(false, cx);
        Ok(to)
    }

    /// Copy the file `from` into `folder`, as `Name - Copy.ext` when its name is taken there.
    pub fn copy_path(&mut self, from: &Path, folder: &Path, cx: &mut Context<Self>) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(from.is_file(), "No such file: {}", from.display());
        anyhow::ensure!(folder.is_dir(), "No such folder: {}", folder.display());
        let name = explorer::paste_name(&paths::file_name(from), |name| folder.join(name).exists());
        let to = folder.join(&name);
        fs::copy(from, &to).map_err(|e| anyhow::anyhow!("Could not copy to {name}: {e}"))?;
        self.rescan_tree(false, cx);
        Ok(to)
    }

    /// Delete `path` and what is in it for good; its open editors close, unsaved or not.
    pub fn delete_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.check_not_project_folder(path)?;
        let deleted = match path.is_dir() {
            true => fs::remove_dir_all(path),
            false => fs::remove_file(path),
        };
        deleted.map_err(|e| anyhow::anyhow!("Could not delete {}: {e}", path.display()))?;
        while let Some(ix) = self.docs.position(|d| !d.is_diff() && d.path.starts_with(path)) {
            self.remove_doc(ix, window, cx);
        }
        if self.explorer.copied.as_ref().is_some_and(|copied| copied.starts_with(path)) {
            self.explorer.copied = None;
        }
        self.marks.borrow_mut().breakpoints.remove(path);
        self.persist();
        self.rescan_tree(false, cx);
        Ok(())
    }
}

impl Workspace {
    /// The project's own folder (or one holding it) is not renamed, moved or deleted from inside it.
    pub(super) fn check_not_project_folder(&self, path: &Path) -> anyhow::Result<()> {
        let inside = self.project.as_ref().is_some_and(|p| p.dir().starts_with(path));
        anyhow::ensure!(!inside, "{} holds the project; close the project to change it", path.display());
        Ok(())
    }
}

/// A file or folder name: one path component.
fn check_name(name: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..", "'{name}' is not a valid name");
    Ok(())
}
