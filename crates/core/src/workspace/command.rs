//! What frontends ask of a workspace, as data: a [`Command`] each, answered with a
//! [`Reply`]. A window sends the same commands to a workspace of this process and
//! to one on another machine, which receives them over the connection.

use std::future::{Future, ready};
use std::path::PathBuf;
use std::pin::Pin;

use lsp_types::{LocationLink, Position, Range, Uri};
use serde::{Deserialize, Serialize};

use super::documents::describe_failures;
use super::{CodePlace, DebugSection, FileView, GridEdit, RepoBranches, RepoChanges, RunState, SaveError, SearchResults, Step, SymbolReferences, TerminalAction, TestOutputPart, TestRow, Unsaved, VariableTree, ViewTarget, Workspace, WorkspaceState as _};
use crate::debugger::LineEdit;
use crate::document;
use crate::events::{DocumentId, FrontendId, TerminalId, TestRunId};
use crate::git::{Change, Comparison};
use crate::plugin::view::Completion;
use crate::plugin::{BuildScope, RowCommand, TestGroup, TestName};
use crate::runtime;
use crate::search::SearchOptions;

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
    /// Answers [`Reply::Bytes`]: the bytes of the file at `path`, as they are on disk.
    FileBytes { path: PathBuf },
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
    /// Open a shell in `folder`, show and focus it.
    OpenTerminalIn { folder: PathBuf },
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
    /// Answers [`Reply::Compared`], or [`Reply::Changes`] with `None` outside a git
    /// repository: the files that differ in `comparison`. The working tree's changes are
    /// read too, with what [`Command::GitChanges`] does to the diff tabs.
    GitCompare { comparison: Comparison },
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
    /// Change the rows of an edited grid as `edits` say, one after the other: all or none.
    EditGrid { target: ViewTarget, edits: Vec<GridEdit> },
    /// Answers [`Reply::Text`]: what applying the grid's changes would do.
    DescribeChanges { target: ViewTarget },
    ApplyChanges { target: ViewTarget },
    RefreshView { target: ViewTarget },
    /// Answers [`Reply::Tests`]: the tests of run `id` that ended, from the one numbered `from` on.
    Tests { id: TestRunId, from: usize },
    /// Show the details of `test` in a tab: as it ended in run `id`, or last when `None`.
    OpenTest { id: Option<TestRunId>, test: TestName },
    /// Show what the command of run or search `id` printed in the tab for that.
    OpenTestOutput { id: TestRunId },
    /// Answers [`Reply::TestOutput`]: the output of run or search `id`, from the byte numbered
    /// `from` on, as much as goes at once.
    TestOutput { id: TestRunId, from: usize },
    StopTestRun { id: TestRunId },
    /// Find the project's tests, without running them.
    FindTests,
    StopFindingTests,
    /// Answers [`Reply::FoundTests`]: the tests the last search found.
    FoundTests,
}

impl Command {
    /// Whether it opens a file in the editor of the frontend it comes from.
    fn opens_file(&self) -> bool {
        match self {
            Command::OpenFile { .. } | Command::OpenAt { .. } | Command::OpenUri { .. } => true,
            Command::Terminal { action, .. } => matches!(action, TerminalAction::OpenDiagnostic { .. }),
            _ => false,
        }
    }

    /// Whether the user works in the editor of the frontend it comes from.
    fn takes_editor_focus(&self) -> bool {
        self.opens_file()
            || matches!(
                self,
                Command::ActivateDocument { .. } | Command::ActivateById { .. } | Command::CloseDocument { .. } | Command::SetCursor { .. } | Command::SetDocumentText { .. }
            )
    }

    /// Whether it starts the project under the debugger when nothing runs.
    fn may_start_debugging(&self) -> bool {
        matches!(self, Command::Start { debug: true } | Command::StartOrContinue)
    }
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
    Implementations(Vec<CodePlace>),
    References(Vec<CodePlace>),
    ReferenceCounts(Vec<SymbolReferences>),
    Search(SearchResults),
    /// `None` outside a git repository.
    Changes(Option<RepoChanges>),
    /// The files that differ in a comparison, and how many the working tree has changed.
    Compared { repo: RepoChanges, local_count: usize },
    /// `None` outside a git repository.
    Branches(Option<RepoBranches>),
    Document(DocumentId),
    Words(Vec<String>),
    Completions(Vec<Completion>),
    Tests(Vec<TestRow>),
    TestOutput(TestOutputPart),
    FoundTests(Vec<TestGroup>),
}

/// The answer to a command, once there is one.
pub type Pending = Pin<Box<dyn Future<Output = anyhow::Result<Reply>>>>;

/// An answer there is already.
pub(super) fn done(result: anyhow::Result<Reply>) -> Pending {
    Box::pin(ready(result))
}

fn path(result: anyhow::Result<PathBuf>) -> Pending {
    done(result.map(Reply::Path))
}

fn unit(result: anyhow::Result<()>) -> Pending {
    done(result.map(|()| Reply::Done))
}

impl Workspace {
    /// Do what frontend `origin` asks. Commands that change the workspace do so
    /// before this returns; the answer may come later (a search, a definition).
    pub fn apply(&mut self, origin: FrontendId, command: Command) -> Pending {
        let client = self.frontends.client(origin);
        if command.takes_editor_focus() {
            self.remember_editor(client);
        }
        if command.may_start_debugging() && self.run_state() == RunState::Idle {
            self.remember_debug_owner(client);
        }
        // Frequent cursor and terminal input needs no exchange of open files.
        if let Command::SetCursor { id, position, selection } = command && self.frontends.place_caret(origin, id, position, selection) {
            return unit(Ok(()));
        }
        if matches!(command, Command::Terminal { .. }) && !command.opens_file() {
            return self.apply_here(origin, command);
        }
        self.with_editors(client, |w| w.apply_here(origin, command))
    }

    /// Do `command` with the editors borrowed now: those of the frontend it came from.
    fn apply_here(&mut self, origin: FrontendId, command: Command) -> Pending {
        match command {
            Command::OpenFile { path, focus } => self.open_file(&path, focus),
            Command::RestoreFiles { paths, active } => self.restore_files(&paths, active.as_deref()),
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
            Command::FileBytes { path } => {
                return Box::pin(async move { runtime::background(move || document::read_bytes(&path)).await.map(Reply::Bytes) });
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
            Command::OpenTerminalIn { folder } => return unit(self.open_terminal_in(&folder)),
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
            Command::EditGrid { target, edits } => return unit(self.edit_grid(target, edits)),
            Command::DescribeChanges { target } => return done(self.describe_changes(target).map(|text| Reply::Text(Some(text)))),
            Command::ApplyChanges { target } => return unit(self.apply_changes(target)),
            Command::RefreshView { target } => return unit(self.refresh_view(target)),
            Command::Tests { id, from } => return done(self.tests_since(id, from).map(Reply::Tests)),
            Command::OpenTest { id, test } => return unit(self.open_test(id, &test)),
            Command::OpenTestOutput { id } => return unit(self.open_test_output(id)),
            Command::TestOutput { id, from } => return done(self.test_output_part(id, from).map(Reply::TestOutput)),
            Command::StopTestRun { id } => return unit(self.stop_test_run(id)),
            Command::FindTests => return unit(self.find_tests()),
            Command::StopFindingTests => self.stop_finding_tests(),
            Command::FoundTests => return done(Ok(Reply::FoundTests(self.found_tests().to_vec()))),
            Command::ReferenceCounts { path } => {
                let Some(request) = self.reference_counts_request(&path) else {
                    return done(Ok(Reply::ReferenceCounts(Vec::new())));
                };
                return Box::pin(async move { request.await.map(Reply::ReferenceCounts) });
            }
            Command::Search { query, options } => return self.search(query, options),
            Command::GitChanges => return self.git_changes(),
            Command::GitCompare { comparison } => return self.git_compare(comparison),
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
}
