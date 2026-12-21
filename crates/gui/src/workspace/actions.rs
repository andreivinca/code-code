//! The workspace's actions: their names, their keys, and the handlers that
//! pass each one on to the part of the workspace that does the work.

use std::path::PathBuf;

use agent_chat_ui::workspace::ShowActiveThreads;
use code_code_core::agent_instructions;
use code_code_core::plugin::BuildScope;
use code_code_core::plugin::remote::Opening;
use code_code_core::state::RightPanelTab;
use code_code_core::workspace::{Command, Document, Step};
use gpui_kit::component::input::{Escape, GoToDefinition, Search};
use gpui_kit::*;

use super::{KEY_CONTEXT, WorkspaceEvent, WorkspaceView, editor_area, query_bar};
use crate::panels::command_palette::{CommandChoice, CommandPalette};
use crate::panels::quick_open::QuickOpen;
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
    let document_editor = format!("{} > {EDITOR}", editor_area::KEY_CONTEXT);
    let document_diff = format!("{} > {DIFF}", editor_area::KEY_CONTEXT);
    cx.bind_keys([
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
        ("View: Toggle Lead", Box::new(ToggleLead)),
        ("View: Toggle Projects", Box::new(ToggleProjects)),
        ("View: Toggle Chat", Box::new(ToggleChat)),
        ("View: Toggle Right Panel", Box::new(ToggleRightPanel)),
        ("View: Toggle Editor Area", Box::new(ToggleEditorArea)),
        ("MCP: Open Agent Instructions", Box::new(OpenAgentInstructions)),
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
            .on_action(cx.listener(Self::on_open_project_file))
            .on_action(cx.listener(Self::on_close_project))
            .on_action(cx.listener(Self::on_toggle_lead))
            .on_action(cx.listener(Self::on_toggle_projects))
            .on_action(cx.listener(Self::on_toggle_chat));
        if self.notice.is_some() {
            return root;
        }
        root.on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_go_to_file))
            .on_action(cx.listener(Self::on_find_in_files))
            .on_action(cx.listener(Self::on_next_search_result))
            .on_action(cx.listener(Self::on_previous_search_result))
            .on_action(cx.listener(Self::on_show_explorer))
            .on_action(cx.listener(Self::on_show_changes))
            .on_action(cx.listener(Self::on_show_debug))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_previous_tab))
            .on_action(cx.listener(Self::on_navigate_back))
            .on_action(cx.listener(Self::on_navigate_forward))
            .on_action(cx.listener(Self::on_start))
            .on_action(cx.listener(Self::on_start_without_debugging))
            .on_action(cx.listener(Self::on_stop))
            .on_action(cx.listener(Self::on_restart))
            .on_action(cx.listener(Self::on_break_all))
            .on_action(cx.listener(Self::on_step_over))
            .on_action(cx.listener(Self::on_step_into))
            .on_action(cx.listener(Self::on_step_out))
            .on_action(cx.listener(Self::on_toggle_breakpoint))
            .on_action(cx.listener(Self::on_build_all))
            .on_action(cx.listener(Self::on_rebuild_all))
            .on_action(cx.listener(Self::on_build_startup))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_toggle_right_panel))
            .on_action(cx.listener(Self::on_toggle_editor_area))
            .on_action(cx.listener(Self::on_reveal))
            .on_action(cx.listener(Self::on_open_agent_instructions))
            .on_action(cx.listener(Self::on_find_all_references))
            .on_action(cx.listener(Self::on_go_to_implementation))
    }

    /// Open the command palette. A command chosen there runs as its key would in the
    /// active document.
    fn on_show_commands(&mut self, _: &ShowCommands, window: &mut Window, cx: &mut Context<Self>) {
        if self.refocus_palette::<CommandPalette>(window, cx) {
            return;
        }
        let remotes = self.remote_commands.clone();
        let others = remotes.iter().map(|remote| format!("Projects: {}", remote.label).into()).collect();
        let commands = CommandPalette::new(palette_commands(), others, window);
        self.show_palette(
            commands,
            move |this, choice, window, cx| {
                this.focus_default(window, cx);
                match choice {
                    CommandChoice::Action(action) => window.dispatch_action(action.boxed_clone(), cx),
                    CommandChoice::Other(ix) => this.start_remote_flow(remotes[*ix].kind, cx),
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

    fn on_find_all_references(&mut self, _: &FindAllReferences, window: &mut Window, cx: &mut Context<Self>) {
        self.find_all_references(window, cx);
    }

    fn on_go_to_implementation(&mut self, _: &GoToImplementation, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_implementation(window, cx);
    }

    /// Open the suggestions the MCP server gives agents, a file of the code-code app.
    fn on_open_agent_instructions(&mut self, _: &OpenAgentInstructions, window: &mut Window, cx: &mut Context<Self>) {
        match agent_instructions::ensure() {
            Ok(path) => self.open_file(path, window, cx),
            Err(error) => self.report(&error),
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

    fn on_save_all(&mut self, _: &SaveAll, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::SaveAll, window, cx);
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.model.read().docs().active().map(Document::id);
        if let Some(id) = active {
            self.close_doc(id, window, cx);
        }
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        let (active, n) = (self.model.read().docs().active_index(), self.model.read().docs().len());
        if let Some(a) = active {
            self.send(Command::ActivateDocument { ix: (a + 1) % n, focus: true }, window, cx);
        }
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        let (active, n) = (self.model.read().docs().active_index(), self.model.read().docs().len());
        if let Some(a) = active {
            self.send(Command::ActivateDocument { ix: (a + n - 1) % n, focus: true }, window, cx);
        }
    }

    pub(super) fn on_start(&mut self, _: &Start, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::StartOrContinue, window, cx);
    }

    fn on_navigate_back(&mut self, _: &NavigateBack, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::NavigateHistory { backward: true }, window, cx);
    }

    fn on_navigate_forward(&mut self, _: &NavigateForward, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::NavigateHistory { backward: false }, window, cx);
    }

    pub(super) fn on_start_without_debugging(&mut self, _: &StartWithoutDebugging, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Start { debug: false }, window, cx);
    }

    pub(super) fn on_stop(&mut self, _: &Stop, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Stop, window, cx);
    }

    pub(super) fn on_restart(&mut self, _: &Restart, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Restart, window, cx);
    }

    pub(super) fn on_break_all(&mut self, _: &BreakAll, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::PauseDebugging, window, cx);
    }

    fn on_step_over(&mut self, _: &StepOver, window: &mut Window, cx: &mut Context<Self>) {
        self.step(Step::Over, window, cx);
    }

    fn on_step_into(&mut self, _: &StepInto, window: &mut Window, cx: &mut Context<Self>) {
        self.step(Step::Into, window, cx);
    }

    fn on_step_out(&mut self, _: &StepOut, window: &mut Window, cx: &mut Context<Self>) {
        self.step(Step::Out, window, cx);
    }

    /// Take one step from where the app paused; nothing happens while it runs.
    pub(super) fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::ContinueDebugging { step: Some(step) }, window, cx);
    }

    fn on_toggle_breakpoint(&mut self, _: &ToggleBreakpoint, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::ToggleBreakpointAtCaret, window, cx);
    }

    fn on_build_all(&mut self, _: &BuildAll, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Build { scope: BuildScope::All, rebuild: false }, window, cx);
    }

    fn on_rebuild_all(&mut self, _: &RebuildAll, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Build { scope: BuildScope::All, rebuild: true }, window, cx);
    }

    fn on_build_startup(&mut self, _: &BuildStartup, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::Build { scope: BuildScope::Startup, rebuild: false }, window, cx);
    }

    fn on_toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::ToggleTerminalPanel, window, cx);
    }

    pub(super) fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::NewTerminalTab, window, cx);
    }

    fn on_toggle_lead(&mut self, _: &ToggleLead, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_lead(cx);
    }

    fn on_toggle_projects(&mut self, _: &ToggleProjects, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_projects(cx);
    }

    fn on_new_chat_thread(&mut self, _: &NewChatThread, _: &mut Window, cx: &mut Context<Self>) {
        self.panels.projects.update(cx, super::ProjectsPanel::create_thread);
    }

    fn on_toggle_chat(&mut self, _: &ToggleChat, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_chat(cx);
    }

    fn on_toggle_right_panel(&mut self, _: &ToggleRightPanel, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_right_panel(cx);
    }

    fn on_toggle_editor_area(&mut self, _: &ToggleEditorArea, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_editor_area(cx);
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

    pub(super) fn on_reveal(&mut self, _: &RevealInExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::RevealInExplorer { path: None }, window, cx);
    }

    /// The Solution Explorer handles these itself, so the Changes tree leaves them alone.
    pub(super) fn on_rename_in_explorer(&mut self, _: &RenameInExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_selected(window, cx);
    }

    pub(super) fn on_copy_in_explorer(&mut self, _: &CopyInExplorer, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selected(cx);
    }

    pub(super) fn on_paste_in_explorer(&mut self, _: &PasteInExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_selected(window, cx);
    }

    pub(super) fn on_delete_in_explorer(&mut self, _: &DeleteInExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_selected(window, cx);
    }

    fn on_find_in_files(&mut self, _: &FindInFiles, window: &mut Window, cx: &mut Context<Self>) {
        self.find_in_files(window, cx);
    }

    fn on_next_search_result(&mut self, _: &NextSearchResult, _: &mut Window, cx: &mut Context<Self>) {
        self.step_search_result(true, cx);
    }

    fn on_previous_search_result(&mut self, _: &PreviousSearchResult, _: &mut Window, cx: &mut Context<Self>) {
        self.step_search_result(false, cx);
    }

    fn on_show_explorer(&mut self, _: &ShowExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.show_right_tab(RightPanelTab::Explorer, window, cx);
        if self.model.read().plugin_tree().is_none() && self.explorer.naming.is_none() {
            self.explorer.state.update(cx, |tree, cx| tree.focus(window, cx));
        }
    }

    fn on_show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.show_right_tab(RightPanelTab::Changes, window, cx);
    }

    pub(super) fn on_show_debug(&mut self, _: &ShowDebug, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::ShowDebugTab, window, cx);
    }
}
