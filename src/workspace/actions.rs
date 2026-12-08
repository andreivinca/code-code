//! The workspace's actions: their names, their keys, and the handlers that
//! pass each one on to the part of the workspace that does the work.

use std::path::PathBuf;

use gpui_kit::*;

use super::run::BuildScope;
use super::side_panel::RightTab;
use super::{Workspace, WorkspaceEvent};
use crate::panels::quick_open::QuickOpen;

gpui_kit::actions!(
    code_code,
    [
        OpenSolution,
        OpenFile,
        GoToFile,
        FindInFiles,
        NextSearchResult,
        PreviousSearchResult,
        ShowExplorer,
        ShowChanges,
        CloseSolution,
        Save,
        SaveAll,
        CloseTab,
        NextTab,
        PreviousTab,
        Start,
        StartWithoutDebugging,
        Stop,
        Restart,
        BuildSolution,
        RebuildSolution,
        BuildStartup,
        ToggleTerminal,
        NewTerminal,
        RevealInExplorer,
    ]
);

/// `mod!("s")` is Cmd+S on macOS and Ctrl+S elsewhere (like Visual Studio).
macro_rules! m {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(m!("shift-o"), OpenSolution, None),
        KeyBinding::new(m!("o"), OpenFile, None),
        KeyBinding::new(m!("p"), GoToFile, None),
        KeyBinding::new(m!("shift-f"), FindInFiles, None),
        KeyBinding::new("f4", NextSearchResult, None),
        KeyBinding::new("shift-f4", PreviousSearchResult, None),
        KeyBinding::new(m!("shift-e"), ShowExplorer, None),
        KeyBinding::new("ctrl-shift-g", ShowChanges, None),
        KeyBinding::new(m!("s"), Save, None),
        KeyBinding::new(m!("shift-s"), SaveAll, None),
        KeyBinding::new("ctrl-f4", CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("f5", Start, None),
        KeyBinding::new("ctrl-f5", StartWithoutDebugging, None),
        KeyBinding::new("shift-f5", Stop, None),
        KeyBinding::new("ctrl-shift-f5", Restart, None),
        KeyBinding::new(m!("shift-b"), BuildSolution, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-shift-`", NewTerminal, None),
        KeyBinding::new("ctrl-[", RevealInExplorer, None),
    ]);
}

impl Workspace {
    /// Route the workspace's actions to their handlers.
    pub(super) fn handle_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::on_open_solution))
            .on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_go_to_file))
            .on_action(cx.listener(Self::on_find_in_files))
            .on_action(cx.listener(Self::on_next_search_result))
            .on_action(cx.listener(Self::on_previous_search_result))
            .on_action(cx.listener(Self::on_show_explorer))
            .on_action(cx.listener(Self::on_show_changes))
            .on_action(cx.listener(Self::on_close_solution))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_previous_tab))
            .on_action(cx.listener(Self::on_start))
            .on_action(cx.listener(Self::on_start_without_debugging))
            .on_action(cx.listener(Self::on_stop))
            .on_action(cx.listener(Self::on_restart))
            .on_action(cx.listener(Self::on_build_solution))
            .on_action(cx.listener(Self::on_rebuild_solution))
            .on_action(cx.listener(Self::on_build_startup))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_reveal))
    }

    fn on_open_solution(&mut self, _: &OpenSolution, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open Solution".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.open_project(path, cx));
                }
            }
        })
        .detach();
    }

    fn on_go_to_file(&mut self, _: &GoToFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(solution) = self.solution.clone() else { return };
        if self.refocus_palette::<QuickOpen>(window, cx) {
            return;
        }
        // Open documents first, the active one last (VS Code offers the previous file on top).
        let mut recent: Vec<PathBuf> = self.docs.iter().map(|d| d.path.clone()).collect();
        if let Some(active) = self.docs.active_index() {
            let path = recent.remove(active);
            recent.push(path);
        }
        let files = QuickOpen::new(self.explorer.root.as_ref(), &solution.dir, recent);
        self.show_palette(files, |this, path, window, cx| this.open_file(path, true, window, cx), window, cx);
    }

    fn on_open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Open File".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    for path in paths {
                        this.open_file(&path, true, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn on_close_solution(&mut self, _: &CloseSolution, _: &mut Window, cx: &mut Context<Self>) {
        if self.solution.is_some() {
            cx.emit(WorkspaceEvent::CloseProject);
        }
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.active_index() {
            self.save_doc(ix, cx);
        }
    }

    fn on_save_all(&mut self, _: &SaveAll, _: &mut Window, cx: &mut Context<Self>) {
        self.save_all(cx);
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.docs.active_index() {
            self.close_doc(ix, window, cx);
        }
    }

    fn on_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.docs.active_index() {
            let n = self.docs.len();
            self.activate((a + 1) % n, true, window, cx);
        }
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.docs.active_index() {
            let n = self.docs.len();
            self.activate((a + n - 1) % n, true, window, cx);
        }
    }

    fn on_start(&mut self, _: &Start, _: &mut Window, cx: &mut Context<Self>) {
        self.start(cx);
    }

    fn on_start_without_debugging(&mut self, _: &StartWithoutDebugging, _: &mut Window, cx: &mut Context<Self>) {
        self.start(cx);
    }

    fn on_stop(&mut self, _: &Stop, _: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
    }

    fn on_restart(&mut self, _: &Restart, _: &mut Window, cx: &mut Context<Self>) {
        self.restart(cx);
    }

    fn on_build_solution(&mut self, _: &BuildSolution, _: &mut Window, cx: &mut Context<Self>) {
        self.build(BuildScope::Solution, false, cx);
    }

    fn on_rebuild_solution(&mut self, _: &RebuildSolution, _: &mut Window, cx: &mut Context<Self>) {
        self.build(BuildScope::Solution, true, cx);
    }

    fn on_build_startup(&mut self, _: &BuildStartup, _: &mut Window, cx: &mut Context<Self>) {
        self.build(BuildScope::StartupProjects, false, cx);
    }

    fn on_toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_terminal_panel(window, cx);
    }

    fn on_new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.new_terminal_tab(window, cx);
    }

    fn on_reveal(&mut self, _: &RevealInExplorer, _: &mut Window, cx: &mut Context<Self>) {
        self.reveal_active_doc(cx);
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
        self.show_right_tab(RightTab::Explorer, window, cx);
    }

    fn on_show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.show_right_tab(RightTab::Changes, window, cx);
    }
}
