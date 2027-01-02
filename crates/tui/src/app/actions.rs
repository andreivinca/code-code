//! What the user can ask for, by a key, a click, a menu or the command palette.

use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::Ide;
use code_code_core::agent_instructions;
use code_code_core::events::DocumentId;
use code_code_core::git::Change;
use code_code_core::ide::{ProjectRef, ProjectsView, saved_all, test_machine_label};
use code_code_core::plugin::BuildScope;
use code_code_core::plugin::remote::{ReviewedClose, removal_detail};
use code_code_core::runtime::LocalFuture;
use code_code_core::state::{ChangesLayout, RightPanelTab, Side};
use code_code_core::workspace::{Command, Document, Reply, SaveError, Step, Unsaved};
use loft_protocol::ThreadId;
use ratatui::layout::Position;

use super::App;
use crate::chats::ChatOf;
use crate::layout::Panel;
use crate::overlays::{Control, Flow, Labels, Menu, MenuOf, Overlay, Palette, Prompt, ThreadList, Wanted};
use crate::panels::plugin_tree;
use crate::panels::projects::numbered_projects;
use crate::ui::Target;

#[derive(Clone)]
pub enum Action {
    /// Clicked where nothing is to happen, so what is under it is not clicked.
    Nothing,
    Quit,
    /// Close the menu, palette or form open.
    Dismiss,
    DismissToast(usize),
    MoveFocus(Side),
    /// Resize the panel that has the keyboard, its edge moving there.
    MoveEdge(Side),
    /// Give the keyboard to the panel, showing it; hide it when it has the keyboard.
    GoToPanel(Panel),
    /// Show the panel, or hide it.
    Toggle(Panel),
    ShowCommands,
    GoToFile,
    ShowMenu(MenuOf, Position),
    /// Show the menu of the row selected, or of the document shown.
    ShowSelectedMenu,
    /// Label everything a click does something with, to click it by its label.
    ShowLabels,
    ClickAt(Position),
    /// Answer the question shown with its button of this index.
    Answer(usize),
    /// Choose the row of the open menu or palette.
    Choose(usize),
    Copy(String),
    /// Press this of the form open.
    PressControl(Control),
    /// Pick the choice at the second index in the field of the form at the first.
    ChooseInForm(usize, usize),
    /// Ask for the path of what is wanted, to open it.
    AskForPath(Wanted),
    /// Show what adds a project or a machine.
    ShowAddMenu,
    /// Ask for what a project of the kind is made from on the machine: this one for `None`.
    AddProject { machine: Option<String>, kind: String },
    /// Ask for what the project at this index is made from, to change it.
    EditProject(usize),
    OpenProject(PathBuf),
    ShowProject(usize),
    /// Show the project with this number, from 1.
    ShowNumbered(usize),
    CloseProject(ProjectRef),
    CloseShownProject,
    SearchProjects,
    ToggleMachine(String),
    ConnectMachine(String),
    /// Have a machine measure how busy it is again.
    RefreshLoad(String),
    AddMachine(usize),
    EditMachine(String),
    DisconnectMachine(String),
    /// Make the machine (this one for `None`) a test machine, or no longer one.
    SetTestMachine { machine: Option<String>, on: bool },
    RemoveMachine(String),
    /// Show the Lead of the machine: this one for `None`.
    ShowLead(Option<String>),
    ShowThread(ChatOf, ThreadId),
    CloseThread(ChatOf, ThreadId),
    RenameThread(ChatOf, ThreadId),
    /// Start a thread in the chat of the project.
    NewThread(ProjectRef),
    NewThreadInShown,
    /// List the threads of every chat, to go to one.
    SwitchThread,
    /// Close every active thread neither shown nor at work.
    CloseIdleThreads,
    /// List more of the closed threads.
    LoadMoreThreads,
    ShowRightTab(RightPanelTab),
    /// Show the file at this path in the explorer, selected.
    RevealInExplorer(PathBuf),
    FindInFiles,
    /// Go to the next match of the search, or the one before.
    StepSearch(bool),
    SearchOption(SearchOption),
    OpenMatch { file: usize, found: usize },
    ToggleSearchFile(usize),
    ToggleRow(String),
    OpenRow(String),
    NewPath { dir: PathBuf, folder: bool },
    RenamePath(PathBuf),
    DeletePath(PathBuf),
    /// Keep the file to paste in the explorer.
    CopyFile(PathBuf),
    /// Paste the file copied into the folder this row of the explorer is, or is in.
    PasteAt(String),
    /// Click an item of the plugin's tree.
    ClickItem(String),
    /// Open the item of the plugin's tree, or close it.
    ToggleItem(String),
    /// Do the default action of the item of the plugin's tree, or else open it.
    OpenItem(String),
    SearchItems,
    /// List what the text of the document can run in (a server's databases), to choose one.
    ChooseContext(DocumentId),
    /// Give the keyboard to the results of the query shown.
    GoToResults,
    SetChangesLayout(ChangesLayout),
    RefreshChanges,
    OpenChange(usize),
    Revert(Vec<Change>),
    Save,
    CloseTab,
    CloseDocument(DocumentId),
    StepTab(isize),
    Find,
    StepFind(bool),
    CloseFind,
    /// Go to this line of the changed file whose diff shows.
    OpenDiffLine(usize),
    GoToLine,
    GoToDefinition,
    ShowWhere(Places),
    AddWatch,
    OpenAgentInstructions,
    OpenProjectMemory,
    OpenPhoneNotifications,
    /// Pass this on to the workspace shown.
    Send(Box<Command>),
    /// Do something only what offered it knows of.
    Do(Rc<dyn Fn(&mut App)>),
}

/// What makes a search narrower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchOption {
    MatchCase,
    WholeWord,
    Regex,
}

/// The places of a symbol to choose among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Places {
    References,
    Implementations,
}

impl std::fmt::Debug for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Action")
    }
}

impl Action {
    pub fn send(command: Command) -> Self {
        Action::Send(Box::new(command))
    }

    /// The commands the command palette lists, with their keys: those of the desktop.
    pub fn commands() -> Vec<(&'static str, &'static str, Action)> {
        let step = |step: Step| Action::send(Command::ContinueDebugging { step: Some(step) });
        let build = |scope: BuildScope, rebuild: bool| Action::send(Command::Build { scope, rebuild });
        vec![
            ("File: Open Project...", "Ctrl+O", Action::AskForPath(Wanted::Project)),
            ("File: Open File...", "", Action::AskForPath(Wanted::File)),
            ("File: Save", "Ctrl+S", Action::Save),
            ("File: Save All", "Ctrl+Shift+S", Action::send(Command::SaveAll)),
            ("File: Close Project", "", Action::CloseShownProject),
            ("Go to File...", "Ctrl+P", Action::GoToFile),
            ("Go to Line...", "Ctrl+G", Action::GoToLine),
            ("Go: Back", "Alt+Shift+Left", Action::send(Command::NavigateHistory { backward: true })),
            ("Go: Forward", "Alt+Shift+Right", Action::send(Command::NavigateHistory { backward: false })),
            ("Go: To Lead", "Alt+M", Action::GoToPanel(Panel::Lead)),
            ("Go: To Projects", "Alt+P", Action::GoToPanel(Panel::Projects)),
            ("Go: To Chat", "Alt+C", Action::GoToPanel(Panel::Chat)),
            ("Go: To Editor", "Alt+E", Action::GoToPanel(Panel::Editor)),
            ("Go: To Terminals", "Alt+T", Action::GoToPanel(Panel::Bottom)),
            ("Go: To Right Panel", "Alt+R", Action::GoToPanel(Panel::Right)),
            ("Go: To Anything on the Screen, by Its Label", "Alt+G", Action::ShowLabels),
            ("Go: To Definition", "F12", Action::GoToDefinition),
            ("Go: To Implementation", "Ctrl+F12", Action::ShowWhere(Places::Implementations)),
            ("Go: Find All References", "Shift+F12", Action::ShowWhere(Places::References)),
            ("Search: Find in File", "Ctrl+F", Action::Find),
            ("Search: Find in Files", "Ctrl+Shift+F", Action::FindInFiles),
            ("Search: Next Result", "F4", Action::StepSearch(true)),
            ("Search: Previous Result", "Shift+F4", Action::StepSearch(false)),
            ("Chat: New Thread", "Alt+N", Action::NewThreadInShown),
            ("Chat: Switch Thread...", "Alt+S", Action::SwitchThread),
            ("Chat: Show This Machine's Lead", "", Action::ShowLead(None)),
            ("View: Show Explorer", "Ctrl+Shift+E", Action::ShowRightTab(RightPanelTab::Explorer)),
            ("View: Show Changes", "Ctrl+Shift+G", Action::ShowRightTab(RightPanelTab::Changes)),
            ("View: Show Debug", "", Action::send(Command::ShowDebugTab)),
            ("View: Reveal Active File in Explorer", "", Action::send(Command::RevealInExplorer { path: None })),
            ("View: Close Tab", "Ctrl+W", Action::CloseTab),
            ("View: Next Tab", "Ctrl+PageDown", Action::StepTab(1)),
            ("View: Previous Tab", "Ctrl+PageUp", Action::StepTab(-1)),
            ("Build: Build All", "Ctrl+Shift+B", build(BuildScope::All, false)),
            ("Build: Rebuild All", "", build(BuildScope::All, true)),
            ("Build: Build Startup Projects", "", build(BuildScope::Startup, false)),
            ("Debug: Start Debugging", "F5", Action::send(Command::StartOrContinue)),
            ("Debug: Start Without Debugging", "Ctrl+F5", Action::send(Command::Start { debug: false })),
            ("Debug: Stop", "Shift+F5", Action::send(Command::Stop)),
            ("Debug: Restart", "Ctrl+Shift+F5", Action::send(Command::Restart)),
            ("Debug: Break All", "", Action::send(Command::PauseDebugging)),
            ("Debug: Step Over", "F10", step(Step::Over)),
            ("Debug: Step Into", "F11", step(Step::Into)),
            ("Debug: Step Out", "Shift+F11", step(Step::Out)),
            ("Debug: Toggle Breakpoint", "F9", Action::send(Command::ToggleBreakpointAtCaret)),
            ("Debug: Add Watch...", "", Action::AddWatch),
            ("Terminal: Toggle Panel", "Alt+`", Action::Toggle(Panel::Bottom)),
            ("Terminal: New Terminal", "Alt+Shift+T", Action::send(Command::NewTerminalTab)),
            ("View: Move Panel Edge Left", "Alt+Shift+H", Action::MoveEdge(Side::Left)),
            ("View: Move Panel Edge Down", "Alt+Shift+J", Action::MoveEdge(Side::Down)),
            ("View: Move Panel Edge Up", "Alt+Shift+K", Action::MoveEdge(Side::Up)),
            ("View: Move Panel Edge Right", "Alt+Shift+L", Action::MoveEdge(Side::Right)),
            ("View: Toggle Lead", "", Action::Toggle(Panel::Lead)),
            ("View: Toggle Projects", "", Action::Toggle(Panel::Projects)),
            ("View: Toggle Chat", "", Action::Toggle(Panel::Chat)),
            ("View: Toggle Editor Area", "", Action::Toggle(Panel::Editor)),
            ("View: Toggle Right Panel", "", Action::Toggle(Panel::Right)),
            ("MCP: Open Agent Instructions", "", Action::OpenAgentInstructions),
            ("MCP: Open Project Memory", "", Action::OpenProjectMemory),
            ("Phone: Open Notification Settings", "", Action::OpenPhoneNotifications),
            ("Quit", "Ctrl+Q", Action::Quit),
        ]
    }
}

impl App {
    pub fn perform(&mut self, action: Action) {
        match action {
            Action::Nothing => {}
            Action::Quit => self.ask_to_quit(),
            Action::Dismiss => self.dismiss(),
            Action::DismissToast(ix) => self.toasts.dismiss(ix),
            Action::MoveFocus(side) => self.move_focus(side),
            Action::MoveEdge(side) => self.move_edge(side),
            Action::GoToPanel(panel) => self.go_to_panel(panel),
            Action::Toggle(panel) => self.toggle(panel),
            Action::ShowCommands => self.open_palette(self.command_palette()),
            Action::GoToFile => self.go_to_file(),
            Action::ShowMenu(of, at) => self.show_menu(of, at),
            Action::ShowSelectedMenu => self.show_selected_menu(),
            Action::ShowLabels => self.overlay = Some(Overlay::Labels(Labels::new(self.places()))),
            Action::ClickAt(position) => {
                self.overlay = None;
                self.click_at(position);
            }
            Action::Answer(button) => self.answer(Some(button)),
            Action::Choose(row) => self.choose(row),
            Action::Copy(text) => self.copy(text),
            Action::PressControl(control) => self.press_control(control),
            Action::ChooseInForm(field, choice) => {
                if let Some(form) = self.form() {
                    form.choose(field, choice);
                }
            }
            Action::AskForPath(wanted) => self.open_palette(Palette::paths(&self.ide, wanted)),
            Action::ShowAddMenu => {
                if let Some(area) = self.layout.area(Panel::Projects) {
                    self.show_menu(MenuOf::Open(None), Position { x: area.right().saturating_sub(3), y: area.y + 1 });
                }
            }
            Action::AddProject { machine, kind } => self.open_creation_form(machine, kind),
            Action::EditProject(ix) => self.open_edit_form(ix),
            Action::OpenProject(path) => self.open_project(path),
            Action::ShowProject(ix) => self.show_project(ix),
            Action::ShowNumbered(number) => {
                let project = numbered_projects(&self.ide.read()).get(number - 1).copied();
                if let Some(ix) = project {
                    self.show_project(ix);
                }
            }
            Action::CloseProject(project) => self.close_project(project),
            Action::CloseShownProject => {
                if let Some(project) = self.project_shown() {
                    self.close_project(project);
                }
            }
            Action::SearchProjects => {
                self.projects.is_searching = true;
                self.focus = Panel::Projects;
            }
            Action::ToggleMachine(name) => {
                let mut view = self.ide.read().projects_view().clone();
                view.toggle(&name);
                self.ide.update(|ide| ide.set_projects_view(view));
            }
            Action::RefreshLoad(name) => {
                if let Some(machine) = self.ide.read().machine(&name) {
                    machine.refresh_load();
                }
            }
            Action::ConnectMachine(name) => {
                if let Some(machine) = self.ide.read().machine(&name) {
                    machine.connect();
                }
            }
            Action::AddMachine(ix) => self.add_machine(ix),
            Action::EditMachine(name) => self.edit_machine(&name),
            Action::DisconnectMachine(name) => self.disconnect_machine(&name),
            Action::SetTestMachine { machine, on } => self.set_test_machine(machine.as_deref(), on),
            Action::RemoveMachine(name) => self.remove_machine(&name),
            Action::ShowLead(machine) => self.show_lead(machine.as_deref()),
            Action::ShowThread(of, id) => {
                self.overlay = None;
                self.show_thread(of, id);
            }
            Action::CloseThread(of, id) => self.close_thread(of, id),
            Action::RenameThread(of, id) => self.ask_for_new_title(of, id),
            Action::NewThread(project) => self.new_thread(project),
            Action::NewThreadInShown => {
                if let Some(project) = self.project_shown() {
                    self.new_thread(project);
                }
            }
            Action::SwitchThread => self.overlay = Some(Overlay::Threads(ThreadList::new())),
            Action::CloseIdleThreads => self.close_idle_threads(self.chats.idle_threads().into()),
            Action::LoadMoreThreads => {
                if let Some(Overlay::Threads(threads)) = &mut self.overlay {
                    threads.load_more();
                }
            }
            Action::ShowRightTab(tab) => self.show_right_tab(tab),
            Action::RevealInExplorer(path) => {
                self.send_then(Command::RevealInExplorer { path: Some(path) }, |app, _| app.show_right_tab(RightPanelTab::Explorer));
            }
            Action::FindInFiles => self.find_in_files(),
            Action::StepSearch(forward) => {
                let place = self.view().and_then(|view| view.search.step(forward));
                self.open_place(place);
            }
            Action::OpenMatch { file, found } => {
                let place = self.view().and_then(|view| view.search.open(file, found));
                self.open_place(place);
            }
            Action::SearchOption(option) => {
                if let Some(view) = self.view() {
                    view.search.toggle_option(option);
                }
                self.search();
            }
            Action::ToggleSearchFile(file) => {
                if let Some(view) = self.view() {
                    view.search.toggle_file(file);
                }
            }
            Action::ToggleRow(id) => {
                if let Some(view) = self.view() {
                    view.explorer.toggle(&id);
                }
            }
            Action::OpenRow(id) => {
                if let Some(path) = code_code_core::explorer::path_of(&id) {
                    self.send(Command::OpenFile { path, focus: true });
                }
            }
            Action::NewPath { dir, folder } => self.ask_for_new_path(dir, folder),
            Action::RenamePath(path) => self.ask_for_new_name(path),
            Action::DeletePath(path) => self.ask_to_delete(path),
            Action::CopyFile(path) => {
                if let Some(view) = self.view() {
                    view.explorer.copied = Some(path);
                }
            }
            Action::PasteAt(row) => {
                let pasted = self.view().and_then(|view| {
                    let folder = view.handle.read().folder_at_row(&row)?;
                    Some(Command::CopyPath { from: view.explorer.copied.clone()?, folder })
                });
                if let Some(paste) = pasted {
                    self.send(paste);
                }
            }
            Action::ClickItem(id) => match self.is_double_click() {
                true => self.open_item(id),
                false => self.toggle_item(id),
            },
            Action::ToggleItem(id) => self.toggle_item(id),
            Action::OpenItem(id) => self.open_item(id),
            Action::SearchItems => {
                if let Some(view) = self.view() {
                    view.plugin_tree.is_searching = true;
                }
                self.focus = Panel::Right;
            }
            Action::ChooseContext(id) => self.choose_context(id),
            Action::GoToResults => {
                if let Some(view) = self.view() {
                    view.documents.in_results = true;
                }
            }
            Action::SetChangesLayout(layout) => {
                self.ide.update(|ide| ide.change_window(|window| window.set_changes_layout(layout)));
            }
            Action::RefreshChanges => self.refresh_changes(),
            Action::OpenChange(ix) => {
                let shown = self.view().and_then(|view| view.changes.open(ix));
                if let Some((change, root)) = shown {
                    self.send(Command::OpenDiff { change, root });
                }
            }
            Action::Revert(changes) => self.ask_to_revert(changes),
            Action::Save => {
                if let Some(id) = self.shown_document() {
                    self.save_then(id, |_| {});
                }
            }
            Action::CloseTab => match self.focus {
                Panel::Bottom => self.close_terminal(),
                _ => {
                    if let Some(id) = self.shown_document() {
                        self.close_document(id);
                    }
                }
            },
            Action::CloseDocument(id) => self.close_document(id),
            Action::StepTab(by) => self.step_tab(by),
            Action::Find => {
                if let Some(view) = self.view() {
                    view.start_finding();
                }
                self.focus = Panel::Editor;
            }
            Action::StepFind(forward) => {
                if let Some(view) = self.view() {
                    view.find(forward);
                }
                self.report_caret();
            }
            Action::CloseFind => {
                if let Some(view) = self.view() {
                    view.documents.find = None;
                }
            }
            Action::OpenDiffLine(row) => self.open_diff_line(row),
            Action::GoToLine => self.ask_for_line(),
            Action::GoToDefinition => self.go_to_definition(),
            Action::ShowWhere(places) => self.show_where(places),
            Action::AddWatch => self.ask(Prompt::text("Add a watch expression", "", |app, expression| {
                app.send(Command::AddWatch { expression });
            })),
            Action::OpenAgentInstructions => match agent_instructions::ensure() {
                Ok(path) => self.send(Command::OpenFile { path, focus: true }),
                Err(error) => self.toasts.show("Could not open the agent instructions", format!("{error:#}")),
            },
            Action::OpenProjectMemory => self.open_project_memory(),
            Action::OpenPhoneNotifications => self.open_phone_notifications(),
            Action::Send(command) => self.send(*command),
            Action::Do(what) => what(self),
        }
    }

    /// Show the notes the agents of the project shown share, once its machine says where
    /// they are.
    fn open_project_memory(&mut self) {
        let Some(ix) = self.ide.read().active() else {
            return;
        };
        let locating = self.ide.read().project_memory_file(ix);
        self.open_located(locating, "Could not open the project's memory");
    }

    /// Show the settings of the notifications the user's phone gets from this machine.
    fn open_phone_notifications(&mut self) {
        let locating = self.ide.read().phone_notifications_file();
        self.open_located(locating, "Could not open the phone's notification settings");
    }

    /// Open the file `locating` finds; `failure` heads what the user is told when it finds none.
    fn open_located(&mut self, locating: LocalFuture<anyhow::Result<PathBuf>>, failure: &'static str) {
        self.after(locating, move |app, located| match located {
            Ok(path) => app.send(Command::OpenFile { path, focus: true }),
            Err(error) => app.toasts.show(failure, format!("{error:#}")),
        });
    }

    fn project_shown(&self) -> Option<ProjectRef> {
        let ide = self.ide.read();
        ide.active().map(|ix| ide.projects()[ix].reference())
    }

    /// Close the menu, palette or form open without choosing, doing what its opener asked
    /// for then.
    fn dismiss(&mut self) {
        let given_up = match self.overlay.take() {
            Some(Overlay::Palette(palette)) => palette.given_up,
            Some(Overlay::Form(form)) => form.given_up,
            Some(Overlay::Menu(_) | Overlay::Threads(_) | Overlay::Labels(_)) | None => None,
        };
        if let Some(action) = given_up {
            self.perform(action);
        }
    }

    pub(crate) fn ask(&mut self, prompt: Prompt) {
        self.prompts.push_back(prompt);
    }

    /// Quit, asking first whether to save what would be lost.
    fn ask_to_quit(&mut self) {
        let unsaved: usize = self.ide.read().lost_on_quit().iter().map(|workspace| workspace.read().dirty_count()).sum();
        if unsaved == 0 {
            self.quitting = true;
            return;
        }
        let title = format!("Save changes to {unsaved} file(s) before closing?");
        self.ask(Prompt::confirm(title, "", &["Save All", "Don't Save", "Cancel"], |app, button| match button {
            0 => app.save_all_and_quit(),
            1 => app.quitting = true,
            _ => {}
        }));
    }

    /// Save what would be lost, then quit, unless a file could not be saved.
    fn save_all_and_quit(&mut self) {
        let (workspaces, events) = {
            let ide = self.ide.read();
            (ide.lost_on_quit(), ide.events().clone())
        };
        let saving = async move { saved_all(&workspaces, &events).await };
        self.after(saving, |app, saved| app.quitting = saved);
    }

    /// Show `menu`'s choices at `at`, unless it has none.
    pub(super) fn show_menu(&mut self, of: MenuOf, at: Position) {
        let menu = Menu::of(self, &of, at);
        if !menu.is_empty() {
            self.overlay = Some(Overlay::Menu(menu));
        }
    }

    /// Show the menu a right click opens on the row selected, or in the editor area on the
    /// tab of the document shown.
    fn show_selected_menu(&mut self) {
        if self.focus == Panel::Editor {
            if let (Some(id), Some(area)) = (self.shown_document(), self.layout.area(Panel::Editor)) {
                self.show_menu(MenuOf::Document(id), area.as_position());
            }
            return;
        }
        if let Some(Target::Does(menu)) = self.hits.selected_menu() {
            self.perform(menu);
        }
    }

    /// Where to click for everything drawn that a click does something with, from the top.
    fn places(&mut self) -> Vec<Position> {
        let mut places = self.hits.places(|target| matches!(target, Target::Does(action) if !matches!(action, Action::Nothing)));
        for (panel, _) in self.layout.panels.clone() {
            if let Some(chat) = self.chats.chat_in(panel) {
                places.extend(chat.places());
            }
        }
        places.sort_by_key(|position| (position.y, position.x));
        places.dedup();
        places
    }

    /// Do what row `row` of the open menu or palette stands for, closing it unless that opens
    /// a menu beside it.
    fn choose(&mut self, row: usize) {
        let action = match &mut self.overlay {
            Some(Overlay::Menu(menu)) => menu.choose(row),
            Some(Overlay::Palette(palette)) => palette.action(row),
            Some(Overlay::Threads(_) | Overlay::Form(_) | Overlay::Labels(_)) | None => None,
        };
        if let Some(action) = action {
            self.overlay = None;
            self.perform(action);
        }
    }

    /// Answer the question shown with its button `button`; `None` turns it down.
    pub(super) fn answer(&mut self, button: Option<usize>) {
        if let Some(prompt) = self.prompts.pop_front() {
            prompt.answer(self, button);
        }
    }

    fn command_palette(&self) -> Palette {
        let ide = self.ide.read();
        let openings = ide.plugins().project_file_openings().into_iter().map(|opening| (format!("File: {}", opening.label()), Action::AskForPath(Wanted::Opening(opening))));
        let forms = ide.creation_forms(None).into_iter().map(|(kind, form)| (format!("Projects: {}...", form.title), Action::AddProject { machine: None, kind }));
        let machines = ide.plugins().remotes().iter().enumerate().map(|(ix, plugin)| (format!("Projects: {}", plugin.add_label()), Action::AddMachine(ix)));
        let switching = ide.is_test_machine(None).map(|is_one| (format!("Tests: {}", test_machine_label(is_one)), Action::SetTestMachine { machine: None, on: !is_one }));
        let output = self.shown.and_then(|shown| self.workspaces.get(&shown)).and_then(|view| view.handle.read().last_test_output()).map(|id| ("Tests: Show Output".to_string(), Action::send(Command::OpenTestOutput { id })));
        Palette::commands(openings.chain(forms).chain(machines).chain(switching).chain(output).collect())
    }

    fn go_to_file(&mut self) {
        let palette = self.view().and_then(|view| Palette::files(&*view.handle.read()));
        if let Some(palette) = palette {
            self.open_palette(palette);
        }
    }

    fn open_project(&mut self, path: PathBuf) {
        let opening = self.ide.update(|ide| ide.open_here(path.clone()));
        self.after(opening, move |app, opened| {
            if let Err(error) = opened {
                app.toasts.show(format!("Could not open {}", path.display()), format!("{error:#}"));
            }
            app.sync();
        });
    }

    /// Show the files of the project at `ix` in place of any chat ([`Ide::show_files`]).
    fn show_project(&mut self, ix: usize) {
        let shown = self.ide.update(|ide| ide.show_files(ix));
        if let Err(error) = shown {
            self.toasts.show("Could not open the project", format!("{error:#}"));
        }
        self.sync();
    }

    /// Close `project`, asking first: whether to save what is unsaved in it as it was
    /// reviewed, or else whether to close it at all.
    fn close_project(&mut self, project: ProjectRef) {
        let ide = self.ide.clone();
        let asked = |ix: usize| {
            let ide = ide.read();
            let project = &ide.projects()[ix];
            (project.name().to_string(), removal_detail(project.tests_of()))
        };
        let found = ide.read().index_of(&project).ok();
        let Some((name, removal)) = found.map(asked) else {
            return;
        };
        let reviewing = async move { Ide::review_project(&ide, project).await };
        self.after(reviewing, move |app, review| {
            let review = match review {
                Ok(review) => review,
                Err(error) => return app.toasts.show(format!("Could not close {name}"), format!("{error:#}")),
            };
            let unsaved = review.unsaved().len();
            let (title, detail, buttons): (_, _, &[&'static str]) = match unsaved {
                0 => (format!("Remove '{name}'?"), removal.as_str(), &["Remove", "Cancel"]),
                _ => (format!("Save changes to {unsaved} file(s) in {name} before closing it?"), "", &["Save All", "Don't Save", "Cancel"]),
            };
            app.ask(Prompt::confirm(title, detail, buttons, move |app, button| {
                let how = match (button, unsaved) {
                    (0, _) => ReviewedClose::Save,
                    (1, 1..) => ReviewedClose::Discard,
                    _ => return,
                };
                let ide = app.ide.clone();
                let closing = async move { Ide::close_as_reviewed(&ide, &review, how).await };
                app.after(closing, move |app, closed| {
                    if let Err(error) = closed {
                        app.toasts.show(format!("Could not close {name}"), format!("{error:#}"));
                    }
                    app.sync();
                });
            }));
        });
    }

    /// Lead the user through adding a machine with the remote plugin at `ix`.
    fn add_machine(&mut self, ix: usize) {
        let flow = {
            let ide = self.ide.read();
            ide.plugins().remotes().iter().nth(ix).map(|plugin| (plugin.kind(), plugin.add_flow(ide.events())))
        };
        if let Some((plugin, flow)) = flow {
            Flow::start(self, plugin, flow);
        }
    }

    /// Lead the user through changing how the machine added as `name` is reached.
    fn edit_machine(&mut self, name: &str) {
        let flow = {
            let ide = self.ide.read();
            let plugin = ide.machines().iter().find(|entry| entry.name() == name).and_then(|entry| ide.plugins().remotes().by_kind(entry.plugin()));
            plugin.map(|plugin| (plugin.kind(), plugin.edit_flow(name, ide.events())))
        };
        if let Some((plugin, flow)) = flow {
            Flow::start(self, plugin, flow);
        }
    }

    fn remove_machine(&mut self, name: &str) {
        let (removing, name) = (self.ide.update(|ide| ide.remove_machine(name)), name.to_string());
        self.after(removing, move |app, removed| {
            if let Err(error) = removed {
                app.toasts.show(format!("Could not remove {name}"), format!("{error:#}"));
            }
            app.sync();
        });
    }

    fn disconnect_machine(&mut self, name: &str) {
        let disconnected = self.ide.update(|ide| ide.disconnect_machine(name));
        if let Err(error) = disconnected {
            self.toasts.show(format!("Could not disconnect from {name}"), format!("{error:#}"));
        }
        self.sync();
    }

    fn set_test_machine(&mut self, machine: Option<&str>, on: bool) {
        let changing = self.ide.update(|ide| ide.set_test_machine(machine, on));
        self.after(changing, |app, changed| {
            if let Err(error) = changed {
                app.toasts.show("The test machine was not changed", format!("{error:#}"));
            }
        });
    }

    /// Open item `id` of the plugin's tree, its children read the first time, or close it.
    fn toggle_item(&mut self, id: String) {
        if let Some(view) = self.view() {
            view.plugin_tree.toggle(&id);
        }
        self.send(Command::ExpandTreeItem { item: id });
    }

    /// Do the default action of item `id` of the plugin's tree, or else open it.
    fn open_item(&mut self, id: String) {
        let action = self.view().and_then(|view| plugin_tree::default_action(view.handle.read().plugin_tree()?, &id));
        match action {
            Some(action) => self.send(action),
            None => self.toggle_item(id),
        }
    }

    /// List what the text of document `id` can run in, to choose one.
    fn choose_context(&mut self, id: DocumentId) {
        let title = self.view().and_then(|view| view.handle.read().text_runner()).map(|runner| runner.context_label.to_string());
        self.send_then(Command::Contexts, move |app, reply| {
            let Reply::Words(contexts) = reply else {
                return;
            };
            let choices = contexts.into_iter().map(|context| {
                let choose = Action::send(Command::SetDocumentContext { id, context: Some(context.clone()) });
                (context, String::new(), choose)
            });
            app.open_palette(Palette::choices(&title.unwrap_or_default(), choices.collect()));
        });
    }

    pub(super) fn show_right_tab(&mut self, tab: RightPanelTab) {
        self.ide.update(|ide| ide.change_window(|window| window.show_right_panel_tab(tab)));
        self.focus_panel(Panel::Right);
        if tab == RightPanelTab::Changes {
            self.refresh_changes();
        }
    }

    /// Show the Search panel, looking for what the editor has selected, if anything.
    fn find_in_files(&mut self) {
        self.show_right_tab(RightPanelTab::Search);
        if let Some(view) = self.view() {
            let selected = view.documents.selected_text(&*view.handle.read());
            view.search.focus(selected);
        }
        self.search();
    }

    /// Search the files for what the Search panel says, once typing pauses.
    pub(super) fn search(&mut self) {
        let Some(id) = self.shown else {
            return;
        };
        let Some(searching) = self.view().map(|view| view.search.searching(&view.handle)) else {
            return;
        };
        self.after(searching, move |app, (generation, found)| {
            if let Some(view) = app.workspaces.get_mut(&id) {
                view.search.take(generation, found);
            }
        });
    }

    fn open_place(&mut self, place: Option<(PathBuf, usize, usize)>) {
        if let Some((path, line, column)) = place {
            self.send(Command::OpenAt { path, line, column });
        }
    }

    /// Read the changes of the workspace shown again, unless they are being read.
    pub(super) fn refresh_changes(&mut self) {
        let Some(id) = self.shown else {
            return;
        };
        let Some(reading) = self.view().and_then(|view| view.changes.reading(&view.handle)) else {
            return;
        };
        self.after(reading, move |app, answer| {
            if let Some(view) = app.workspaces.get_mut(&id) {
                view.changes.take(answer);
            }
        });
    }

    fn ask_for_new_path(&mut self, dir: PathBuf, folder: bool) {
        let title = match folder {
            true => "New Folder",
            false => "New File",
        };
        self.ask(Prompt::text(title, "", move |app, name| {
            app.send_then(Command::CreatePath { dir, name, folder }, move |app, reply| {
                if let (Reply::Path(path), false) = (reply, folder) {
                    app.send(Command::OpenFile { path, focus: true });
                }
            });
        }));
    }

    fn ask_for_new_name(&mut self, path: PathBuf) {
        let name = code_code_core::paths::file_name(&path);
        self.ask(Prompt::text(format!("Rename {name}"), &name, move |app, name| app.send(Command::RenamePath { from: path, name })));
    }

    fn ask_to_delete(&mut self, path: PathBuf) {
        let title = format!("Delete '{}'?", code_code_core::paths::file_name(&path));
        self.ask(Prompt::confirm(title, "It is deleted permanently.", &["Delete", "Cancel"], move |app, button| {
            if button == 0 {
                if let Some(view) = app.view() {
                    view.explorer.copied.take_if(|copied| copied.starts_with(&path));
                }
                app.send(Command::DeletePath { path });
            }
        }));
    }

    fn ask_to_revert(&mut self, changes: Vec<Change>) {
        let what = match changes.as_slice() {
            [] => return,
            [change] => change.rel.clone(),
            several => format!("{} files", several.len()),
        };
        let detail = "They are lost: the files go back to their last commit, and new files are deleted.";
        self.ask(Prompt::confirm(format!("Revert the changes to {what}?"), detail, &["Revert", "Cancel"], move |app, button| {
            if button == 0 {
                app.send_then(Command::RevertGitChanges { changes }, |app, _| app.refresh_changes());
            }
        }));
    }

    fn shown_document(&mut self) -> Option<DocumentId> {
        self.view()?.handle.read().docs().active().map(Document::id)
    }

    /// Save document `id`, then run `then` once it is saved. When something else wrote its
    /// file since it was read, the user chooses: save over it, take the file's text, or
    /// neither.
    fn save_then(&mut self, id: DocumentId, then: impl FnOnce(&mut App) + 'static) {
        self.send_then(Command::SaveDocument { id, overwrite: false }, move |app, reply| match reply {
            Reply::Saved(Ok(())) => then(app),
            Reply::Saved(Err(SaveError::ChangedOnDisk)) => {
                let detail = "Saving replaces what was written there. Reloading takes the file as it is now, and your unsaved changes are lost.";
                app.ask(Prompt::confirm("The file changed on disk since it was opened.", detail, &["Save Over It", "Reload", "Cancel"], move |app, button| match button {
                    0 => app.send_then(Command::SaveDocument { id, overwrite: true }, |app, reply| {
                        if matches!(reply, Reply::Saved(Ok(()))) {
                            then(app);
                        }
                    }),
                    1 => app.send(Command::ReloadDocument { id }),
                    _ => {}
                }));
            }
            _ => {}
        });
    }

    /// Close document `id`, asking first what to do with its unsaved changes.
    fn close_document(&mut self, id: DocumentId) {
        let Some((dirty, title, version)) =
            self.view().and_then(|view| view.handle.read().document(id).map(|doc| (doc.is_dirty(), doc.title.clone(), doc.changes().version())))
        else {
            return;
        };
        if !dirty {
            return self.send(Command::CloseDocument { id, unsaved: Unsaved::Keep });
        }
        self.ask(Prompt::confirm(format!("Save changes to {title}?"), "", &["Save", "Don't Save", "Cancel"], move |app, button| match button {
            0 => app.save_then(id, move |app| app.send(Command::CloseDocument { id, unsaved: Unsaved::Keep })),
            1 => app.send(Command::CloseDocument { id, unsaved: Unsaved::Discard { version } }),
            _ => {}
        }));
    }

    /// Close the terminal shown.
    fn close_terminal(&mut self) {
        let shown = self.view().and_then(|view| view.handle.read().terminal_tabs().active().map(|terminal| terminal.id));
        if let Some(id) = shown {
            self.send(Command::CloseTerminal { id });
        }
    }

    /// Show the tab `by` tabs further: of the right panel or of the terminals while they
    /// have the keyboard, else of the documents.
    fn step_tab(&mut self, by: isize) {
        if self.focus == Panel::Right {
            let shown = self.ide.read().window().right_panel_tab();
            return self.show_right_tab(shown.stepped(by));
        }
        let terminals = self.focus == Panel::Bottom;
        let Some((active, len)) = self.view().and_then(|view| {
            let state = view.handle.read();
            match terminals {
                true => state.terminal_tabs().active_index().map(|ix| (ix, state.terminal_tabs().len())),
                false => state.docs().active_index().map(|ix| (ix, state.docs().len())),
            }
        }) else {
            return;
        };
        let ix = (active as isize + by).rem_euclid(len as isize) as usize;
        self.send(match terminals {
            true => Command::SelectTerminalTab { ix },
            false => Command::ActivateDocument { ix, focus: true },
        });
    }

    fn ask_for_line(&mut self) {
        let Some(path) = self.view().and_then(|view| view.handle.read().docs().active().filter(|doc| doc.text().is_some()).map(|doc| doc.path.clone())) else {
            return;
        };
        self.ask(Prompt::text("Go to line", "", move |app, line| {
            let mut parts = line.splitn(2, ':').map(|part| part.trim().parse::<usize>().unwrap_or(1).max(1));
            let (line, column) = (parts.next().unwrap_or(1), parts.next().unwrap_or(1));
            app.send(Command::OpenAt { path, line, column });
        }));
    }

    /// Go to the line of the changed file that row `row` of its diff shows.
    fn open_diff_line(&mut self, row: usize) {
        let place = self.view().and_then(|view| {
            let state = view.handle.read();
            let line = view.documents.diff_line(&*state, row)?;
            Some((state.docs().active()?.path.clone(), line, 1))
        });
        self.open_place(place);
    }

    fn go_to_definition(&mut self) {
        let Some((path, position)) = self.view().and_then(|view| view.caret_for_server()) else {
            return;
        };
        self.send_then(Command::Definitions { path, position }, |app, reply| {
            let Reply::Definitions(links) = reply else {
                return;
            };
            match links.into_iter().next() {
                Some(link) => app.send(Command::OpenUri { uri: link.target_uri, position: link.target_selection_range.start }),
                None => app.send(Command::SetStatus { status: "No definition found".into() }),
            }
        });
    }

    /// List the places of the symbol at the caret, to go to one.
    fn show_where(&mut self, places: Places) {
        let Some((path, position)) = self.view().and_then(|view| view.caret_for_server()) else {
            return;
        };
        let command = match places {
            Places::References => Command::References { path, position },
            Places::Implementations => Command::Implementations { path, position },
        };
        self.send_then(command, |app, reply| {
            let (Reply::References(found) | Reply::Implementations(found)) = reply else {
                return;
            };
            match found.is_empty() {
                true => app.send(Command::SetStatus { status: "Nothing found".into() }),
                false => app.open_palette(Palette::places(&found)),
            }
        });
    }

    /// Show `view` of the project list in the Projects panel.
    pub(super) fn search_projects(&mut self, search: String) {
        let view = ProjectsView { search, ..self.ide.read().projects_view().clone() };
        self.ide.update(|ide| ide.set_projects_view(view));
    }

    /// Show `panel`, or hide it.
    fn toggle(&mut self, panel: Panel) {
        if panel == Panel::Bottom {
            self.send(Command::ToggleTerminalPanel);
            return;
        }
        if panel == Panel::Chat {
            return self.toggle_chat();
        }
        self.ide.update(|ide| {
            ide.change_window(|window| {
                match panel {
                    Panel::Lead => window.toggle_lead_panel(),
                    Panel::Projects => window.toggle_projects_panel(),
                    Panel::Right => window.toggle_right_panel(),
                    Panel::Editor => window.toggle_editor_area(),
                    Panel::Chat | Panel::Bottom => return false,
                }
                true
            })
        });
        // The Lead's chat opens the first time its panel shows.
        self.sync();
        let is_visible = panel.is_visible(&self.ide.read().window());
        match is_visible {
            true => self.focus_panel(panel),
            false => self.leave_hidden_panel(),
        }
    }

    /// Hide the Chat panel, or show the chat of the project shown ([`Ide::resume_chat`]).
    fn toggle_chat(&mut self) {
        let (shown, active) = {
            let ide = self.ide.read();
            (ide.chat_shown().is_some(), ide.active())
        };
        match (shown, active) {
            (true, _) => {
                self.show_chat(None);
                self.leave_hidden_panel();
            }
            (false, Some(active)) => {
                self.resume_chat(active);
                self.focus_panel(Panel::Chat);
            }
            (false, None) => self.toasts.show("No chat to show", "Open a project first: its chat's agents work in its folder."),
        }
    }

    /// The panels that show or would with more room, from left to right.
    fn panels(&mut self) -> Vec<Panel> {
        let bottom = self.view().is_some_and(|view| view.handle.read().bottom_panel_visible());
        Panel::visible(&self.ide.read().window(), bottom)
    }

    /// Give the keyboard to a panel that shows, when the one that had it was hidden.
    pub(super) fn leave_hidden_panel(&mut self) {
        let panels = self.panels();
        if panels.contains(&self.focus) {
            return;
        }
        self.focus = self.focus.after_hidden(&panels).unwrap_or(self.focus);
    }

    /// Give the keyboard to `panel`, showing it; hide it when it has the keyboard already.
    fn go_to_panel(&mut self, panel: Panel) {
        let shows = self.panels().contains(&panel);
        if shows && self.focus != panel {
            return self.focus_panel(panel);
        }
        if !shows && panel == Panel::Bottom {
            return self.show_terminals();
        }
        self.toggle(panel);
    }

    /// Show the bottom panel, and the editor area it is in, with the keyboard.
    fn show_terminals(&mut self) {
        self.ide.update(|ide| ide.change_window(|window| window.show_editor_area_for_tabs()));
        match self.panels().contains(&Panel::Bottom) {
            true => self.focus_panel(Panel::Bottom),
            false => self.send(Command::ToggleTerminalPanel),
        }
    }

    pub(super) fn focus_panel(&mut self, panel: Panel) {
        if panel == Panel::Projects && self.focus != panel {
            self.projects.select_shown();
        }
        self.focus = panel;
        if panel != Panel::Projects {
            self.projects.is_searching = false;
        }
    }

    /// Give the keyboard to the panel beside the one that has it.
    fn move_focus(&mut self, side: Side) {
        let panels = self.panels();
        if let Some(panel) = self.focus.beside(side, &panels) {
            self.focus_panel(panel);
        }
    }

    /// Resize the panel that has the keyboard, its edge moving towards `side`.
    fn move_edge(&mut self, side: Side) {
        let ide = self.ide.read();
        self.layout.move_edge(self.focus, side, &mut ide.state().borrow_mut().window);
        ide.persist();
    }
}
