//! What frontends ask of a workspace, as data: a [`Command`] each, answered with a
//! [`Reply`]. A window sends the same commands to a workspace of this process and
//! to one on another machine, which receives them over the connection.

use std::future::{Future, ready};
use std::path::PathBuf;
use std::pin::Pin;

use lsp_types::{LocationLink, Position, Range, Uri};
use serde::{Deserialize, Serialize};

use super::documents::describe_failures;
use super::{DebugSection, Definition, FileView, GridEdit, Reference, SaveError, Step, SymbolReferences, Unsaved, VariableTree, ViewTarget, Workspace, WorkspaceState as _};
use crate::debugger::LineEdit;
use crate::events::{DocumentId, Event, FrontendId, TerminalId};
use crate::explorer;
use crate::git::{self, Change, Worktree};
use crate::plugin::view::Completion;
use crate::plugin::{BuildScope, RowCommand};
use crate::runtime;
use crate::search::{self, FileMatches, SearchOptions};
use crate::terminal::{ScreenCell, SelectionUnit, Terminal, TerminalSize};

/// Something a frontend asks a workspace to do, or to look up.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    OpenFile { path: PathBuf, focus: bool },
    /// Re-subscribe to the files remembered by this client after a reconnect.
    RestoreFiles { paths: Vec<PathBuf>, active: Option<PathBuf> },
    /// Open `path` with the caret on one-based `line` and `column` (in characters).
    OpenAt { path: PathBuf, line: usize, column: usize },
    /// Open the file a `file:` URI of a language server names with the caret at the
    /// protocol position `position`. The workspace reads the URI, as it spells a path
    /// of the workspace's machine, which may not be the frontend's.
    OpenUri { uri: Uri, position: Position },
    ActivateDocument { ix: usize, focus: bool },
    /// A remote tab can move while a gesture is in flight.
    ActivateById { id: DocumentId, focus: bool },
    MoveById { id: DocumentId, to: usize },
    /// Answers [`Reply::Saved`]: save document `id`, over what something else wrote to
    /// its file meanwhile only when `overwrite` says to.
    SaveDocument { id: DocumentId, overwrite: bool },
    /// Fails when a document was not saved, saying which and why.
    SaveAll,
    /// Fails, and the document stays open, when it has unsaved changes that `unsaved`
    /// does not throw away.
    CloseDocument { id: DocumentId, unsaved: Unsaved },
    /// Close every tab but document `id`'s, and those with unsaved changes.
    CloseOthers { id: DocumentId },
    /// Read document `id`'s file again, throwing its unsaved changes away.
    ReloadDocument { id: DocumentId },
    /// Move the document tab at `from` to `to`.
    MoveDocument { from: usize, to: usize },
    /// The frontend's editor changed the text to `text`.
    SetDocumentText { id: DocumentId, text: String },
    SetCursor { id: DocumentId, position: Position, selection: Option<Range> },
    /// Show document `id`, a file that can be shown rendered (Markdown, SVG), as its source or rendered.
    SetFileView { id: DocumentId, view: FileView },
    /// Answers [`Reply::Bytes`]: the bytes of image document `id`'s file.
    ImageBytes { id: DocumentId },
    /// Line edits of an editor, which breakpoints follow.
    FollowEdits { id: DocumentId, edits: Vec<LineEdit> },
    OpenDiff { change: Change, root: PathBuf },
    NavigateHistory { backward: bool },
    Start { debug: bool },
    StartOrContinue,
    Stop,
    Restart,
    PauseDebugging,
    ContinueDebugging { step: Option<Step> },
    ToggleBreakpointAtCaret,
    ToggleBreakpoint { path: PathBuf, row: usize },
    Build { scope: BuildScope, rebuild: bool },
    SelectRunOption { section: String, choice: String },
    RunRowCommand { command: RowCommand },
    ToggleTerminalPanel,
    SetBottomPanelVisible { visible: bool },
    NewTerminalTab,
    /// Open a shell titled `title` in the project's folder, show and focus it, and run
    /// `command` in it.
    RunInNewTerminal { title: String, command: String },
    ShowDebugTab,
    CloseTerminal { id: TerminalId },
    SelectTerminalTab { ix: usize },
    /// Move the terminal tab at `from` to `to`.
    MoveTerminal { from: usize, to: usize },
    Terminal { id: TerminalId, action: TerminalAction },
    RescanTree,
    /// Answers [`Reply::Path`]: where it is now.
    RenamePath { from: PathBuf, name: String },
    /// Answers [`Reply::Path`].
    CreatePath { dir: PathBuf, name: String, folder: bool },
    /// Answers [`Reply::Path`].
    MovePath { from: PathBuf, folder: PathBuf },
    /// Answers [`Reply::Path`].
    CopyPath { from: PathBuf, folder: PathBuf },
    DeletePath { path: PathBuf },
    /// Answers [`Reply::Path`]: show the file in the explorer (the active document's when `None`).
    RevealInExplorer { path: Option<PathBuf> },
    SetStatus { status: String },
    SwitchBranch { branch: String },
    SelectFrame { ix: usize },
    ToggleVariable { tree: VariableTree, ix: usize },
    AddWatch { expression: String },
    RemoveWatchRow { ix: usize },
    SelectDebugSection { section: DebugSection },
    /// Answers [`Reply::Definitions`]: where the symbol at a protocol `position` is defined.
    Definitions { path: PathBuf, position: Position },
    /// Answers [`Reply::Implementations`]: what implements the symbol at a protocol `position`.
    Implementations { path: PathBuf, position: Position },
    /// Answers [`Reply::References`]: where the symbol at a protocol `position` is used.
    References { path: PathBuf, position: Position },
    /// Answers [`Reply::ReferenceCounts`]: the symbols of `path` whose references
    /// editors count, with their counts.
    ReferenceCounts { path: PathBuf },
    /// Answers [`Reply::Search`]: `query` in the project's files.
    Search { query: String, options: SearchOptions },
    /// Answers [`Reply::Changes`]: the working tree's changes.
    /// The diff tabs of files no longer changed close.
    GitChanges,
    /// Undo `changes` of the working tree, staged and unstaged: each file goes back to
    /// what HEAD has, and one HEAD doesn't have is deleted.
    RevertGitChanges { changes: Vec<Change> },
    /// Answers [`Reply::Branches`]: the repository's worktrees and branches.
    GitBranches,
    /// Read the children of the plugin's tree item `item` unless they have been.
    ExpandTreeItem { item: String },
    /// Read the children of tree item `item` again (the whole tree for `None`).
    RefreshTreeItem { item: Option<String> },
    /// Do the plugin's action `action` of tree item `item`.
    RunItemAction { item: String, action: String },
    /// Answers [`Reply::Document`]: open a scratch text (a query) holding `text`, in
    /// `context` (the project's default when `None`), and run it when `run` is set.
    NewText { text: String, context: Option<String>, run: bool },
    SetDocumentContext { id: DocumentId, context: Option<String> },
    /// Run document `id`'s text, or `only` (its selection) when given.
    RunDocument { id: DocumentId, only: Option<String> },
    CancelRun,
    /// Answers [`Reply::Words`]: the contexts a document's text can run in.
    Contexts,
    /// Answers [`Reply::Completions`]: what may be typed at byte `offset` of document `id`.
    Completions { id: DocumentId, offset: usize },
    /// Show the result at `ix` of document `id`'s run.
    SelectResult { id: DocumentId, ix: usize },
    /// Close the results of document `id`'s run.
    CloseResults { id: DocumentId },
    EditGrid { target: ViewTarget, edit: GridEdit },
    /// Answers [`Reply::Text`]: what applying the grid's changes would do.
    DescribeChanges { target: ViewTarget },
    ApplyChanges { target: ViewTarget },
    RefreshView { target: ViewTarget },
}

/// What a frontend does to one terminal.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum TerminalAction {
    Resize(TerminalSize),
    /// Keys typed: the view follows them to the bottom, and the selection goes.
    Type(Vec<u8>),
    /// Bytes for the program as they are (mouse reports).
    Write(Vec<u8>),
    Paste(String),
    /// Paste an image as [`crate::terminal::Terminal::paste_image`] does: `bytes` of a file whose
    /// extension is `extension`. Answers [`Reply::Path`] with where it was saved.
    PasteImage { bytes: Vec<u8>, extension: String },
    /// Move the view up (positive) or down through the scrollback.
    Scroll(i32),
    StartSelection { at: ScreenCell, unit: SelectionUnit },
    ExtendSelection(ScreenCell),
    ClearSelection,
    /// Answers [`Reply::Text`] with the selected text.
    SelectedText,
    /// Open the file at the build error on screen row `row`, if it shows one.
    OpenDiagnostic { row: usize },
}

/// A workspace's answer to a [`Command`].
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Done,
    Saved(Result<(), SaveError>),
    Path(PathBuf),
    Text(Option<String>),
    Bytes(Vec<u8>),
    Definitions(Vec<LocationLink>),
    Implementations(Vec<Definition>),
    References(Vec<Reference>),
    ReferenceCounts(Vec<SymbolReferences>),
    Search(SearchResults),
    /// `None` outside a git repository.
    Changes(Option<RepoChanges>),
    /// `None` outside a git repository.
    Branches(Option<RepoBranches>),
    Document(DocumentId),
    Words(Vec<String>),
    Completions(Vec<Completion>),
}

/// The matches of a search, and whether it stopped at the most matches it collects.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub files: Vec<FileMatches>,
    pub truncated: bool,
}

/// The changes of a repository's working tree.
#[derive(Debug, Serialize, Deserialize)]
pub struct RepoChanges {
    pub root: PathBuf,
    pub changes: Vec<Change>,
}

/// A repository's worktrees and local branches.
#[derive(Debug, Serialize, Deserialize)]
pub struct RepoBranches {
    pub root: PathBuf,
    pub worktrees: Vec<Worktree>,
    pub branches: Vec<String>,
}

/// The answer to a command, once there is one.
pub type Pending = Pin<Box<dyn Future<Output = anyhow::Result<Reply>>>>;

fn done(result: anyhow::Result<Reply>) -> Pending {
    Box::pin(ready(result))
}

fn path(result: anyhow::Result<PathBuf>) -> Pending {
    done(result.map(Reply::Path))
}

fn unit(result: anyhow::Result<()>) -> Pending {
    done(result.map(|()| Reply::Done))
}

/// What a frontend is told that acts on a terminal which has closed.
fn terminal_closed() -> anyhow::Error {
    anyhow::anyhow!("The terminal was closed")
}

impl Workspace {
    /// Do what frontend `origin` asks. Commands that change the workspace do so
    /// before this returns; the answer may come later (a search, a definition).
    pub fn apply(&mut self, origin: FrontendId, command: Command) -> Pending {
        let client = self.clients.contains_key(&origin).then_some(origin);
        if matches!(command, Command::OpenFile { .. } | Command::OpenAt { .. } | Command::OpenUri { .. }
            | Command::ActivateDocument { .. } | Command::ActivateById { .. } | Command::CloseDocument { .. } | Command::SetCursor { .. } | Command::SetDocumentText { .. }) {
            self.remember_editor(client);
        }
        if matches!(command, Command::Start { debug: true } | Command::StartOrContinue) && self.run_state() == super::RunState::Idle {
            self.debug_owner = client;
        }
        // Frequent cursor and terminal input needs no exchange of open files.
        if let Command::SetCursor { id, position, selection } = command
            && let Some(editors) = self.clients.get_mut(&origin)
        {
            if let Some(tab) = editors.tabs.iter_mut().find(|tab| tab.id == id) {
                tab.cursor = position;
                tab.selection = selection;
            }
            return unit(Ok(()));
        }
        if let Command::Terminal { id, action } = command {
            return self.act_on_terminal(id, action);
        }
        self.with_editors(client, |w| w.apply_here(origin, command))
    }

    fn apply_here(&mut self, origin: FrontendId, command: Command) -> Pending {
        match command {
            Command::OpenFile { path, focus } => self.open_file(&path, focus),
            Command::RestoreFiles { paths, active } => {
                if self.docs.tabs.is_empty() {
                    for path in paths {
                        if path.is_file() || self.file_buffer(&path).is_some() {
                            self.open_file(&path, false);
                        }
                    }
                    if let Some(ix) = active.and_then(|path| self.file_document(&path)) {
                        self.docs.tabs.activate(ix);
                    }
                    self.navigation = Default::default();
                    self.changed();
                }
            }
            Command::OpenAt { path, line, column } => self.open_at(&path, line, column),
            Command::OpenUri { uri, position } => self.open_uri(&uri, position),
            Command::ActivateDocument { ix, focus } => self.activate_document(ix, focus),
            Command::ActivateById { id, focus } => {
                if let Some(ix) = self.docs.tabs.position_of(id) {
                    self.activate_document(ix, focus);
                }
            }
            Command::MoveById { id, to } => {
                if let Some(ix) = self.docs.tabs.position_of(id) {
                    self.move_document(ix, to);
                }
            }
            Command::SaveDocument { id, overwrite } => return done(Ok(Reply::Saved(self.save_document_for_user(id, overwrite)))),
            Command::SaveAll => {
                let saved = self.save_all().map_err(|failures| self.reported(describe_failures(&failures)));
                return unit(saved);
            }
            Command::CloseDocument { id, unsaved } => return unit(self.close_document(id, unsaved, origin)),
            Command::CloseOthers { id } => self.close_others(id),
            Command::ReloadDocument { id } => return unit(self.reload_document(id)),
            Command::MoveDocument { from, to } => self.move_document(from, to),
            Command::SetDocumentText { id, text } => self.set_document_text(id, text, origin),
            Command::SetCursor { id, position, selection } => self.set_cursor(id, position, selection),
            Command::SetFileView { id, view } => return unit(self.set_file_view(id, view)),
            Command::ImageBytes { id } => {
                let bytes = self.image_bytes(id);
                return Box::pin(async move { bytes.await.map(Reply::Bytes) });
            }
            Command::FollowEdits { id, edits } => self.follow_edits(id, &edits),
            Command::OpenDiff { change, root } => self.open_diff(change, root),
            Command::NavigateHistory { backward } => {
                self.navigate_history(backward);
            }
            Command::Start { debug } => return unit(self.start(debug)),
            Command::StartOrContinue => self.start_or_continue(),
            Command::Stop => self.stop(),
            Command::Restart => self.restart(),
            Command::PauseDebugging => return unit(self.pause_debugging()),
            Command::ContinueDebugging { step } => return unit(self.continue_debugging(step)),
            Command::ToggleBreakpointAtCaret => self.toggle_breakpoint_at_caret(),
            Command::ToggleBreakpoint { path, row } => self.toggle_breakpoint(&path, row),
            Command::Build { scope, rebuild } => return unit(self.build(scope, rebuild)),
            Command::SelectRunOption { section, choice } => self.select_run_option(&section, &choice),
            Command::RunRowCommand { command } => return unit(self.run_row_command(command)),
            Command::ToggleTerminalPanel => self.toggle_terminal_panel(),
            Command::SetBottomPanelVisible { visible } => self.set_bottom_panel_visible(visible),
            Command::NewTerminalTab => self.new_terminal_tab(),
            Command::RunInNewTerminal { title, command } => return unit(self.run_in_new_terminal(&title, &command)),
            Command::ShowDebugTab => self.show_debug_tab(),
            Command::CloseTerminal { id } => self.close_terminal_tab(id),
            Command::SelectTerminalTab { ix } => self.select_terminal_tab(ix),
            Command::MoveTerminal { from, to } => self.move_terminal(from, to),
            Command::Terminal { id, action } => return self.act_on_terminal(id, action),
            Command::RescanTree => self.rescan_tree(),
            Command::RenamePath { from, name } => return path(self.rename_path(&from, &name)),
            Command::CreatePath { dir, name, folder } => return path(self.create_path(&dir, &name, folder)),
            Command::MovePath { from, folder } => return path(self.move_path(&from, &folder)),
            Command::CopyPath { from, folder } => return path(self.copy_path(&from, &folder)),
            Command::DeletePath { path } => return unit(self.delete_path(&path)),
            Command::RevealInExplorer { path: file } => return path(self.reveal_in_explorer(file.as_deref())),
            Command::SetStatus { status } => self.set_status(status),
            Command::SwitchBranch { branch } => {
                let switched = self.switch_branch(branch);
                return Box::pin(async move { switched.await.map(|()| Reply::Done) });
            }
            Command::SelectFrame { ix } => self.select_frame(ix),
            Command::ToggleVariable { tree, ix } => self.toggle_variable(tree, ix),
            Command::AddWatch { expression } => return unit(self.add_watch(&expression)),
            Command::RemoveWatchRow { ix } => self.remove_watch_row(ix),
            Command::SelectDebugSection { section } => self.select_debug_section(section),
            Command::Definitions { path, position } => {
                let Some(request) = self.definition_request(&path, position) else {
                    return done(Ok(Reply::Definitions(Vec::new())));
                };
                return Box::pin(async move { request.await.map(Reply::Definitions) });
            }
            Command::Implementations { path, position } => return self.implementations(&path, position),
            Command::References { path, position } => return self.references(&path, position),
            Command::ExpandTreeItem { item } => return unit(self.expand_tree_item(&item)),
            Command::RefreshTreeItem { item } => self.refresh_tree_item(item.as_deref()),
            Command::RunItemAction { item, action } => return unit(self.run_item_action(&item, &action)),
            Command::NewText { text, context, run } => return done(self.new_text(text, context, run).map(Reply::Document)),
            Command::SetDocumentContext { id, context } => return unit(self.set_document_context(id, context)),
            Command::RunDocument { id, only } => return unit(self.run_document(id, only)),
            Command::CancelRun => return unit(self.cancel_run()),
            Command::Contexts => {
                let contexts = self.contexts();
                return Box::pin(async move { contexts.await.map(Reply::Words) });
            }
            Command::Completions { id, offset } => {
                let completions = self.completions(id, offset);
                return Box::pin(async move { completions.await.map(Reply::Completions) });
            }
            Command::SelectResult { id, ix } => return unit(self.select_result(id, ix)),
            Command::CloseResults { id } => return unit(self.close_results(id)),
            Command::EditGrid { target, edit } => return unit(self.edit_grid(target, edit)),
            Command::DescribeChanges { target } => return done(self.describe_changes(target).map(|text| Reply::Text(Some(text)))),
            Command::ApplyChanges { target } => return unit(self.apply_changes(target)),
            Command::RefreshView { target } => return unit(self.refresh_view(target)),
            Command::ReferenceCounts { path } => {
                let Some(request) = self.reference_counts_request(&path) else {
                    return done(Ok(Reply::ReferenceCounts(Vec::new())));
                };
                return Box::pin(async move { request.await.map(Reply::ReferenceCounts) });
            }
            Command::Search { query, options } => return self.search(query, options),
            Command::GitChanges => return self.git_changes(),
            Command::RevertGitChanges { changes } => return self.revert_git_changes(changes),
            Command::GitBranches => return self.git_branches(),
        }
        done(Ok(Reply::Done))
    }

    /// Save document `id` as a frontend's user asked: a failure to write is reported to
    /// them, while a file changed on disk is for the frontend to ask about.
    fn save_document_for_user(&mut self, id: DocumentId, overwrite: bool) -> Result<(), SaveError> {
        let saved = self.save_document(id, overwrite);
        if let Err(SaveError::Failed(why)) = &saved {
            self.report_error(why.clone());
        }
        saved
    }

    fn act_on_terminal(&mut self, id: TerminalId, action: TerminalAction) -> Pending {
        match action {
            TerminalAction::Resize(size) => {
                self.resize_terminal(id, size);
                done(Ok(Reply::Done))
            }
            TerminalAction::OpenDiagnostic { row } => {
                self.open_diagnostic(id, row);
                done(Ok(Reply::Done))
            }
            TerminalAction::Type(bytes) => self.on_terminal(id, |terminal| {
                terminal.type_bytes(bytes);
                Reply::Done
            }),
            TerminalAction::Write(bytes) => self.on_terminal(id, |terminal| {
                terminal.write(bytes);
                Reply::Done
            }),
            TerminalAction::Paste(text) => self.on_terminal(id, |terminal| {
                terminal.paste(&text);
                Reply::Done
            }),
            TerminalAction::PasteImage { bytes, extension } => self.paste_image(id, &bytes, &extension),
            TerminalAction::Scroll(lines) => self.on_terminal(id, |terminal| {
                terminal.scroll(lines);
                Reply::Done
            }),
            TerminalAction::StartSelection { at, unit } => self.on_terminal(id, |terminal| {
                terminal.start_selection(at, unit);
                Reply::Done
            }),
            TerminalAction::ExtendSelection(to) => self.on_terminal(id, |terminal| {
                terminal.extend_selection(to);
                Reply::Done
            }),
            TerminalAction::ClearSelection => self.on_terminal(id, |terminal| {
                terminal.clear_selection();
                Reply::Done
            }),
            TerminalAction::SelectedText => self.on_terminal(id, |terminal| Reply::Text(terminal.selected_text())),
        }
    }

    /// Do `act` with terminal `id` and tell the frontends that it changed; an error when it has closed.
    fn on_terminal(&self, id: TerminalId, act: impl FnOnce(&Terminal) -> Reply) -> Pending {
        let Some(terminal) = self.terminal(id) else {
            return done(Err(terminal_closed()));
        };
        let reply = act(terminal);
        self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
        done(Ok(reply))
    }

    /// Paste an image into terminal `id` as [`TerminalAction::PasteImage`] says; the user is told when it fails.
    fn paste_image(&mut self, id: TerminalId, bytes: &[u8], extension: &str) -> Pending {
        let Some(terminal) = self.terminal(id) else {
            return done(Err(terminal_closed()));
        };
        match terminal.paste_image(bytes, extension) {
            Ok(path) => {
                self.events.emit(Event::TerminalChanged { workspace: self.id, terminal: id });
                done(Ok(Reply::Path(path)))
            }
            Err(error) => {
                self.report_error(format!("Could not paste the image: {error:#}"));
                done(Err(error))
            }
        }
    }

    /// Open the file at the build error terminal `id` shows on screen row `row`, if it shows one.
    fn open_diagnostic(&mut self, id: TerminalId, row: usize) {
        let line = self.terminal(id).and_then(|terminal| terminal.screen_line(row as i32));
        if let Some(diagnostic) = line.and_then(|line| self.diagnostic_in(&line)) {
            self.open_at(&diagnostic.file, diagnostic.line, diagnostic.column);
        }
    }

    /// `query` in the project's files (those of the explorer, so build output stays out).
    fn search(&self, query: String, options: SearchOptions) -> Pending {
        let pattern = match search::build_regex(&query, options) {
            Ok(pattern) => pattern,
            Err(error) => return done(Err(anyhow::Error::msg(error))),
        };
        let mut files = Vec::new();
        if let Some(root) = &self.explorer {
            explorer::collect_files(root, &mut files);
        }
        let base = self.base_dir();
        Box::pin(async move {
            let (files, truncated) = runtime::background(move || search::search(&files, &base, &pattern)).await;
            Ok(Reply::Search(SearchResults { files, truncated }))
        })
    }

    /// Where the symbol at a protocol `position` of `path` is used, with the text of each line.
    fn implementations(&self, path: &std::path::Path, position: Position) -> Pending {
        let Some(request) = self.implementation_request(path, position) else {
            return done(Ok(Reply::Implementations(Vec::new())));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let links = request.await?;
            this.read_with(|workspace| Reply::Implementations(workspace.describe_definitions(&links)))
        })
    }

    fn references(&self, path: &std::path::Path, position: Position) -> Pending {
        let Some(request) = self.references_request(path, position) else {
            return done(Ok(Reply::References(Vec::new())));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let locations = request.await?;
            this.read_with(|workspace| Reply::References(workspace.describe_references(&locations)))
        })
    }

    fn git_changes(&self) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Ok(Reply::Changes(None)));
        };
        let this = self.this.clone();
        Box::pin(async move {
            let changes = runtime::background(move || {
                let root = git::repo_root(&dir)?;
                let changes = git::status(&root)?;
                Some(RepoChanges { root, changes })
            })
            .await;
            if let Some(repo) = &changes {
                let _ = this.update(|this| this.close_settled_diffs(&repo.root, &repo.changes));
            }
            Ok(Reply::Changes(changes))
        })
    }

    fn revert_git_changes(&self, changes: Vec<Change>) -> Pending {
        self.revert_reviewed(changes.into_iter().map(git::Reviewed::Change).collect())
    }

    /// Undo the `reviewed` changes of the working tree, once all of them are
    /// checked against the changes as they are now ([`git::revert_reviewed`]).
    pub fn revert_reviewed(&self, reviewed: Vec<git::Reviewed>) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Err(anyhow::anyhow!("No project is open")));
        };
        Box::pin(async move {
            runtime::background(move || {
                let root = git::repo_root(&dir).ok_or_else(|| "Not a git repository".to_string())?;
                git::revert_reviewed(&root, &reviewed)
            })
            .await
            .map_err(anyhow::Error::msg)?;
            Ok(Reply::Done)
        })
    }

    fn git_branches(&self) -> Pending {
        let Some(dir) = self.project_info().map(|p| p.dir.clone()) else {
            return done(Ok(Reply::Branches(None)));
        };
        Box::pin(async move {
            let branches = runtime::background(move || {
                let root = git::repo_root(&dir)?;
                Some(RepoBranches { worktrees: git::worktrees(&root), branches: git::branches(&root), root })
            });
            Ok(Reply::Branches(branches.await))
        })
    }
}
