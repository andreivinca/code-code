//! The workspace's actions: their names, their keys, and the handlers that
//! pass each one on to the part of the workspace that does the work.

use std::path::PathBuf;

use agent_chat_ui::workspace::ShowActiveThreads;
use code_code_core::agent_instructions;
use code_code_core::ide::test_machine_label;
use code_code_core::plugin::BuildScope;
use code_code_core::plugin::remote::Opening;
use code_code_core::state::{RightPanelTab, Side};
use code_code_core::workspace::{Command, Document, Step};
use gpui_kit::component::input::{Escape, GoToDefinition, Search};
use gpui_kit::*;

use super::panel_focus::{self, MoveEdge, alt_binding};
use super::{KEY_CONTEXT, WorkspaceEvent, WorkspaceView, editor_area, query_bar};
use crate::palettes::commands::{CommandChoice, CommandPalette};
use crate::palettes::quick_open::QuickOpen;
use crate::terminal;
use crate::ui::prompts;

gpui_kit::actions!(
    code_code,
    [
        ShowCommands,
        OpenProjectFile,
        OpenFile,
        GoToFile,
        FindInFiles,
        NextSearchResult,
        PreviousSearchResult,
        ShowExplorer,
        ShowChanges,
        ShowDebug,
        CloseProject,
        Save,
        SaveAll,
        CloseTab,
        NextTab,
        PreviousTab,
        NavigateBack,
        NavigateForward,
        Start,
        StartWithoutDebugging,
        Stop,
        Restart,
        BreakAll,
        StepOver,
        StepInto,
        StepOut,
        ToggleBreakpoint,
        BuildAll,
        RebuildAll,
        BuildStartup,
        ToggleTerminal,
        NewTerminal,
        ToggleLead,
        ToggleProjects,
        ToggleChat,
        NewChatThread,
        ToggleRightPanel,
        ToggleEditorArea,
        RevealInExplorer,
        OpenInExplorer,
        RenameInExplorer,
        CopyInExplorer,
        PasteInExplorer,
        DeleteInExplorer,
        OpenAgentInstructions,
        OpenProjectMemory,
        OpenPhoneNotifications,
        FindAllReferences,
        GoToImplementation,
        ExecuteQuery,
    ]
);

/// The key context of a focused tree (gpui-kit's `Tree`), for the Solution Explorer's keys.
const TREE: &str = "Tree";

/// The key context of a focused editor (gpui-kit's `Input`), for the actions it handles itself.
const EDITOR: &str = "Input";

/// The key context of a focused diff (gpui-kit's `Diff`), a file's changes.
const DIFF: &str = "Diff";

/// `m!("s")` is Cmd+S on macOS and Ctrl+S elsewhere (like Visual Studio).
macro_rules! m {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

pub fn bind_keys(cx: &mut App) {
    panel_focus::bind_keys(cx);
    let document_editor = format!("{} > {EDITOR}", editor_area::KEY_CONTEXT);
    let document_diff = format!("{} > {DIFF}", editor_area::KEY_CONTEXT);
    let letters = [alt_binding('x', ShowCommands, cx), alt_binding('n', NewChatThread, cx), alt_binding('s', ShowActiveThreads, cx)];
    cx.bind_keys(letters);
    cx.bind_keys([
        KeyBinding::new("f1", ShowCommands, None),
        KeyBinding::new("alt-shift-t", NewTerminal, None),
        KeyBinding::new("ctrl-pagedown", NextTab, None),
        KeyBinding::new("ctrl-pageup", PreviousTab, None),
        KeyBinding::new(m!("shift-p"), ShowCommands, None),
        KeyBinding::new(m!("shift-o"), OpenProjectFile, None),
        KeyBinding::new(m!("o"), OpenFile, None),
        KeyBinding::new(m!("p"), GoToFile, None),
        KeyBinding::new(m!("n"), NewChatThread, None),
        KeyBinding::new(m!("shift-f"), FindInFiles, None),
        KeyBinding::new("f4", NextSearchResult, None),
        KeyBinding::new("shift-f4", PreviousSearchResult, None),
        KeyBinding::new(m!("shift-e"), ShowExplorer, None),
        KeyBinding::new("ctrl-shift-g", ShowChanges, None),
        KeyBinding::new(m!("s"), Save, None),
        KeyBinding::new(m!("shift-s"), SaveAll, None),
        KeyBinding::new("ctrl-f4", CloseTab, None),
        KeyBinding::new("alt-left", NavigateBack, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-right", NavigateForward, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-left", NavigateBack, Some(document_editor.as_str())),
        KeyBinding::new("alt-right", NavigateForward, Some(document_editor.as_str())),
        KeyBinding::new(m!("f"), Search, Some(document_diff.as_str())),
        KeyBinding::new("escape", Escape, Some(document_diff.as_str())),
        KeyBinding::new("f5", Start, None),
        KeyBinding::new("ctrl-f5", StartWithoutDebugging, None),
        KeyBinding::new("shift-f5", Stop, None),
        KeyBinding::new("ctrl-shift-f5", Restart, None),
        KeyBinding::new("f10", StepOver, None),
        KeyBinding::new("f11", StepInto, None),
        KeyBinding::new("shift-f11", StepOut, None),
        KeyBinding::new("f9", ToggleBreakpoint, None),
        KeyBinding::new("f5", ExecuteQuery, Some(query_bar::KEY_CONTEXT)),
        KeyBinding::new(m!("enter"), ExecuteQuery, Some(query_bar::KEY_CONTEXT)),
        KeyBinding::new("f12", GoToDefinition, Some(EDITOR)),
        KeyBinding::new("shift-f12", FindAllReferences, Some(EDITOR)),
        KeyBinding::new("ctrl-f12", GoToImplementation, Some(EDITOR)),
        KeyBinding::new(m!("shift-b"), BuildAll, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-shift-`", NewTerminal, None),
        KeyBinding::new("ctrl-alt-`", ToggleLead, None),
        KeyBinding::new("ctrl-alt-b", ToggleRightPanel, None),
        KeyBinding::new("ctrl-[", RevealInExplorer, None),
        KeyBinding::new("enter", OpenInExplorer, Some(TREE)),
        KeyBinding::new("f2", RenameInExplorer, Some(TREE)),
        KeyBinding::new(m!("c"), CopyInExplorer, Some(TREE)),
        KeyBinding::new(m!("v"), PasteInExplorer, Some(TREE)),
        KeyBinding::new("delete", DeleteInExplorer, Some(TREE)),
        KeyBinding::new("tab", NoAction, Some(terminal::KEY_CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(terminal::KEY_CONTEXT)),
    ]);
}

/// What passes the command `of` makes of an action on to the workspace.
fn sends<A: Action>(of: fn(&A) -> Command, cx: &mut Context<WorkspaceView>) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |this, action, window, cx| this.send(of(action), window, cx))
}

/// The commands the command palette lists: a title for each action that does not
/// need a particular row or editor to act on.
fn palette_commands() -> Vec<(&'static str, Box<dyn Action>)> {
    vec![
        ("File: Open Project File...", Box::new(OpenProjectFile)),
        ("File: Open File...", Box::new(OpenFile)),
        ("File: Save", Box::new(Save)),
        ("File: Save All", Box::new(SaveAll)),
        ("File: Close Project", Box::new(CloseProject)),
        ("Go to File...", Box::new(GoToFile)),
        ("Go: Back", Box::new(NavigateBack)),
        ("Go: Forward", Box::new(NavigateForward)),
        ("Search: Find in Files", Box::new(FindInFiles)),
        ("Search: Next Result", Box::new(NextSearchResult)),
        ("Search: Previous Result", Box::new(PreviousSearchResult)),
        ("View: Show Explorer", Box::new(ShowExplorer)),
        ("View: Show Changes", Box::new(ShowChanges)),
        ("View: Show Debug", Box::new(ShowDebug)),
        ("View: Reveal Active File in Explorer", Box::new(RevealInExplorer)),
        ("Chat: New Thread", Box::new(NewChatThread)),
        ("View: Switch Threads...", Box::new(ShowActiveThreads)),
        ("View: Close Tab", Box::new(CloseTab)),
        ("View: Next Tab", Box::new(NextTab)),
        ("View: Previous Tab", Box::new(PreviousTab)),
        ("Build: Build All", Box::new(BuildAll)),
        ("Build: Rebuild All", Box::new(RebuildAll)),
        ("Build: Build Startup Projects", Box::new(BuildStartup)),
        ("Debug: Start Debugging", Box::new(Start)),
        ("Debug: Start Without Debugging", Box::new(StartWithoutDebugging)),
        ("Debug: Stop", Box::new(Stop)),
        ("Debug: Restart", Box::new(Restart)),
        ("Debug: Break All", Box::new(BreakAll)),
        ("Debug: Step Over", Box::new(StepOver)),
        ("Debug: Step Into", Box::new(StepInto)),
        ("Debug: Step Out", Box::new(StepOut)),
        ("Debug: Toggle Breakpoint", Box::new(ToggleBreakpoint)),
        ("Terminal: Toggle Panel", Box::new(ToggleTerminal)),
        ("Terminal: New Terminal", Box::new(NewTerminal)),
        ("View: Move Panel Edge Left", Box::new(MoveEdge(Side::Left))),
        ("View: Move Panel Edge Down", Box::new(MoveEdge(Side::Down))),
        ("View: Move Panel Edge Up", Box::new(MoveEdge(Side::Up))),
        ("View: Move Panel Edge Right", Box::new(MoveEdge(Side::Right))),
        ("View: Toggle Lead", Box::new(ToggleLead)),
        ("View: Toggle Projects", Box::new(ToggleProjects)),
        ("View: Toggle Chat", Box::new(ToggleChat)),
        ("View: Toggle Right Panel", Box::new(ToggleRightPanel)),
        ("View: Toggle Editor Area", Box::new(ToggleEditorArea)),
        ("MCP: Open Agent Instructions", Box::new(OpenAgentInstructions)),
        ("MCP: Open Project Memory", Box::new(OpenProjectMemory)),
        ("Phone: Open Notification Settings", Box::new(OpenPhoneNotifications)),
    ]
}

impl WorkspaceView {
    /// Route the workspace's actions to their handlers. While a notice shows in place
    /// of the editors, only the window's act: nothing reaches the workspace behind it.
    pub(super) fn handle_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        let root = root
            .on_action(cx.listener(Self::on_show_commands))
            .on_action(cx.listener(Self::on_new_chat_thread))
            .on_action(cx.listener(|this, _: &ShowActiveThreads, window, cx| this.show_threads(None, window, cx)))
            .capture_key_down(cx.listener(Self::on_thread_tab))
            .on_action(cx.listener(Self::on_go_to_panel))
            .on_action(cx.listener(Self::on_go_beside))
            .on_action(cx.listener(Self::on_move_edge))
            .on_action(cx.listener(Self::on_open_project_file))
            .on_action(cx.listener(Self::on_close_project))
            .on_action(cx.listener(|this, _: &ToggleLead, _, cx| this.toggle_lead(cx)))
            .on_action(cx.listener(|this, _: &ToggleProjects, _, cx| this.toggle_projects(cx)))
            .on_action(cx.listener(|this, _: &ToggleChat, _, cx| this.toggle_chat(cx)));
        if self.notice.is_some() {
            return root;
        }
        root.on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_go_to_file))
            .on_action(cx.listener(|this, _: &FindInFiles, window, cx| this.find_in_files(window, cx)))
            .on_action(cx.listener(|this, _: &NextSearchResult, _, cx| this.step_search_result(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousSearchResult, _, cx| this.step_search_result(false, cx)))
            .on_action(cx.listener(Self::on_show_explorer))
            .on_action(cx.listener(|this, _: &ShowChanges, window, cx| this.show_right_tab(RightPanelTab::Changes, window, cx)))
            .on_action(sends(|_: &ShowDebug| Command::ShowDebugTab, cx))
            .on_action(cx.listener(Self::on_save))
            .on_action(sends(|_: &SaveAll| Command::SaveAll, cx))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| this.step_tab(-1, window, cx)))
            .on_action(sends(|_: &NavigateBack| Command::NavigateHistory { backward: true }, cx))
            .on_action(sends(|_: &NavigateForward| Command::NavigateHistory { backward: false }, cx))
            .on_action(sends(|_: &Start| Command::StartOrContinue, cx))
            .on_action(sends(|_: &StartWithoutDebugging| Command::Start { debug: false }, cx))
            .on_action(sends(|_: &Stop| Command::Stop, cx))
            .on_action(sends(|_: &Restart| Command::Restart, cx))
            .on_action(sends(|_: &BreakAll| Command::PauseDebugging, cx))
            .on_action(sends(|_: &StepOver| Command::ContinueDebugging { step: Some(Step::Over) }, cx))
            .on_action(sends(|_: &StepInto| Command::ContinueDebugging { step: Some(Step::Into) }, cx))
            .on_action(sends(|_: &StepOut| Command::ContinueDebugging { step: Some(Step::Out) }, cx))
            .on_action(sends(|_: &ToggleBreakpoint| Command::ToggleBreakpointAtCaret, cx))
            .on_action(sends(|_: &BuildAll| Command::Build { scope: BuildScope::All, rebuild: false }, cx))
            .on_action(sends(|_: &RebuildAll| Command::Build { scope: BuildScope::All, rebuild: true }, cx))
            .on_action(sends(|_: &BuildStartup| Command::Build { scope: BuildScope::Startup, rebuild: false }, cx))
            .on_action(sends(|_: &ToggleTerminal| Command::ToggleTerminalPanel, cx))
            .on_action(sends(|_: &NewTerminal| Command::NewTerminalTab, cx))
            .on_action(cx.listener(|this, _: &ToggleRightPanel, _, cx| this.toggle_right_panel(cx)))
            .on_action(cx.listener(|this, _: &ToggleEditorArea, _, cx| this.toggle_editor_area(cx)))
            .on_action(sends(|_: &RevealInExplorer| Command::RevealInExplorer { path: None }, cx))
            .on_action(cx.listener(Self::on_open_agent_instructions))
            .on_action(cx.listener(Self::on_open_project_memory))
            .on_action(cx.listener(|_, _: &OpenPhoneNotifications, _, cx| cx.emit(WorkspaceEvent::OpenPhoneNotifications)))
            .on_action(cx.listener(|this, _: &FindAllReferences, window, cx| this.find_all_references(window, cx)))
            .on_action(cx.listener(|this, _: &GoToImplementation, window, cx| this.go_to_implementation(window, cx)))
    }

    /// Open the command palette. A command chosen there runs as its key would in the
    /// active document.
    fn on_show_commands(&mut self, _: &ShowCommands, window: &mut Window, cx: &mut Context<Self>) {
        if self.refocus_palette::<CommandPalette>(window, cx) {
            return;
        }
        let adding = self.remote_commands.iter().map(|remote| (format!("Projects: {}", remote.label).into(), WorkspaceEvent::StartRemoteFlow(remote.kind)));
        let switching = self.ide.read().is_test_machine(None).map(|is_one| (format!("Tests: {}", test_machine_label(is_one)).into(), WorkspaceEvent::SetTestMachine(!is_one)));
        let (others, asked): (Vec<SharedString>, Vec<WorkspaceEvent>) = adding.chain(switching).unzip();
        let commands = CommandPalette::new(palette_commands(), others, window);
        self.show_palette(
            commands,
            move |this, choice, window, cx| {
                this.focus_default(window, cx);
                match choice {
                    CommandChoice::Action(action) => window.dispatch_action(action.boxed_clone(), cx),
                    CommandChoice::Other(ix) => cx.emit(asked[*ix].clone()),
                }
            },
            window,
            cx,
        );
    }

    /// The first plugin's open command (`Open .net Solution...`), for its key.
    fn on_open_project_file(&mut self, _: &OpenProjectFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(opening) = self.open_commands.first().cloned() {
            self.prompt_open_project_file(&opening, window, cx);
        }
    }

    /// Ask for a project file to open, for the open command `opening` of a plugin.
    pub(super) fn prompt_open_project_file(&mut self, opening: &Opening, window: &mut Window, cx: &mut Context<Self>) {
        let picked = prompts::pick_paths(&prompts::dialog_title(opening.label()), false, false, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(path) = picked.await.into_iter().next() {
                let _ = this.update(cx, |this, cx| this.open_project(path, cx));
            }
        })
        .detach();
    }

    fn on_go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.model.read().project_info().map(|p| p.dir.clone()) else {
            return;
        };
        if self.refocus_palette::<QuickOpen>(window, cx) {
            return;
        }
        let files = {
            let workspace = self.model.read();
            // Open documents first, the active one last (VS Code offers the previous file on top).
            let mut recent: Vec<PathBuf> = workspace.docs().iter().map(|d| d.path.clone()).collect();
            if let Some(active) = workspace.docs().active_index() {
                let path = recent.remove(active);
                recent.push(path);
            }
            QuickOpen::new(workspace.explorer(), &dir, recent)
        };
        self.show_palette(files, |this, path, window, cx| this.open_file(path.clone(), window, cx), window, cx);
    }

    fn on_open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let picked = prompts::pick_paths("Open File", false, true, cx);
        cx.spawn_in(window, async move |this, cx| {
            let paths = picked.await;
            if paths.is_empty() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                for path in paths {
                    this.open_file(path, window, cx);
                }
            });
        })
        .detach();
    }

    /// Open the suggestions the MCP server gives agents, a file of the code-code app.
    fn on_open_agent_instructions(&mut self, _: &OpenAgentInstructions, window: &mut Window, cx: &mut Context<Self>) {
        match agent_instructions::ensure() {
            Ok(path) => self.open_file(path, window, cx),
            Err(error) => self.report(&error),
        }
    }

    /// Open the notes the project's agents share, a file on the project's machine.
    fn on_open_project_memory(&mut self, _: &OpenProjectMemory, _: &mut Window, cx: &mut Context<Self>) {
        if self.model.read().project_info().is_some() {
            cx.emit(WorkspaceEvent::OpenProjectMemory);
        }
    }

    fn on_close_project(&mut self, _: &CloseProject, _: &mut Window, cx: &mut Context<Self>) {
        if self.model.read().project_info().is_some() {
            cx.emit(WorkspaceEvent::CloseProject);
        }
    }

    fn on_save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.model.read().docs().active().map(Document::id);
        if let Some(id) = active {
            self.save_doc_then(id, window, cx, |_, _, _| {});
        }
    }

    /// Close the tab the editor area shows: a subagent's, or the active document's.
    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.shown_agent {
            self.close_agent_tab(ix, cx);
            return;
        }
        let active = self.model.read().docs().active().map(Document::id);
        if let Some(id) = active {
            self.close_doc(id, window, cx);
        }
    }

    fn on_new_chat_thread(&mut self, _: &NewChatThread, _: &mut Window, cx: &mut Context<Self>) {
        self.panels.threads.update(cx, crate::shell::ProjectThreads::create);
    }

    /// Show the Lead panel, or hide it.
    pub(super) fn toggle_lead(&mut self, cx: &mut Context<Self>) {
        self.panels.lead.update(cx, |panel, cx| panel.toggle(cx));
        cx.notify();
    }

    /// Show the Projects panel, or hide it.
    pub(super) fn toggle_projects(&mut self, cx: &mut Context<Self>) {
        self.panels.projects.update(cx, |panel, cx| panel.toggle(cx));
        cx.notify();
    }

    /// Hide the Chat panel, or show the chat of the project shown.
    pub(super) fn toggle_chat(&mut self, cx: &mut Context<Self>) {
        self.panels.chat.update(cx, |panel, cx| panel.toggle(cx));
    }

    fn on_show_explorer(&mut self, _: &ShowExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.show_right_tab(RightPanelTab::Explorer, window, cx);
        if self.model.read().plugin_tree().is_none() && self.explorer.naming.is_none() {
            self.explorer.state.update(cx, |tree, cx| tree.focus(window, cx));
        }
    }

}
