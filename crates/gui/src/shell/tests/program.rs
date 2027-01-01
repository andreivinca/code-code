//! A small file project for exercising the real window shortcuts and terminal processes.
//! Its build and run steps leave files in their working directories. Debugging stops
//! at the plugin boundary so the test needs no debugger installation. Its tests are found at once,
//! and running them says which.

use std::path::Path;

use code_code_core::plugin::{App, BuildPlan, BuildScope, CommandLine, DebugSetup, Plugins, ProjectFolder, ProjectModel, ProjectPlugin, RunMenu, Scan, StartPlan, TestGroup, TestName, TestSearch, TestSearchBy, TestSearchNeeds, ToolInstall};
use code_code_core::workspace::RunState;
use gpui_kit::{AppContext as _, Keystroke, TestAppContext};

use super::Fixture;

pub struct ProgramPlugin;

impl ProjectPlugin for ProgramPlugin {
    fn kind(&self) -> &'static str {
        "program"
    }

    fn open_label(&self) -> Option<&'static str> {
        None
    }

    fn claims(&self, path: &Path) -> bool {
        path.join("lib.rs").is_file()
    }

    fn open(&self, path: &Path) -> anyhow::Result<Box<dyn ProjectModel>> {
        Ok(Box::new(Program(ProjectFolder::open(path)?)))
    }

    fn icon(&self) -> &'static str {
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#
    }

    fn missing_tools(&self) -> Option<ToolInstall> {
        None
    }
}

struct Program(ProjectFolder);

/// Use the Git executable already required by the fixture to write a diff in cwd. Its
/// pager, which it starts in a terminal, may wait for a key.
fn diff(file: &str) -> CommandLine {
    CommandLine::new("git", vec!["--no-pager".into(), "diff".into(), format!("--output={file}"), "--".into(), "lib.rs".into()])
}

impl ProjectModel for Program {
    fn path(&self) -> &Path {
        &self.0.dir
    }

    fn dir(&self) -> &Path {
        &self.0.dir
    }

    fn name(&self) -> &str {
        &self.0.name
    }

    fn noun(&self) -> &'static str {
        "Program"
    }

    fn explorer_title(&self) -> &'static str {
        "Explorer"
    }

    fn scanner(&self) -> Box<dyn FnOnce() -> Scan + Send> {
        let dir = self.0.dir.clone();
        Box::new(move || Scan::of_folder(&dir, Vec::new()))
    }

    fn run_menu(&self) -> Option<RunMenu> {
        Some(RunMenu { label: "Program".into(), detail: String::new(), sections: vec![] })
    }

    fn build_plan(&self, _: &BuildScope, _: bool) -> anyhow::Result<BuildPlan> {
        Ok(BuildPlan { command: diff("build.diff"), dir: self.0.dir.clone() })
    }

    fn start_plan(&self) -> anyhow::Result<StartPlan> {
        let dir = self.0.dir.clone();
        let marker = dir.join("debug-requested");
        let debug = DebugSetup {
            notice: None,
            prepare: Box::new(move || {
                std::fs::write(marker, "F5")?;
                anyhow::bail!("Test project has no debug adapter")
            }),
        };
        let app = App { name: "Program".into(), dir, run: diff("run.diff"), browser_url: None, debug };
        Ok(StartPlan { build: Some(self.build_plan(&BuildScope::Startup, false)?), apps: vec![app] })
    }

    fn test_commands(&self) -> Vec<String> {
        vec!["echo all".into()]
    }

    fn command_for_tests(&self, command: &str, tests: &[TestName]) -> Option<String> {
        Some(format!("{command} but only {}", tests.iter().map(|test| test.name.as_str()).collect::<Vec<_>>().join(" ")))
    }

    fn test_search(&self) -> Option<TestSearch> {
        let found = || vec![TestGroup { name: "lib".into(), tests: vec!["adds".into(), "removes".into()] }];
        Some(TestSearch { needs: TestSearchNeeds::Nothing, by: TestSearchBy::Look(Box::new(found)) })
    }
}

/// Send the same keystroke as the window receives from the keyboard.
fn press(fixture: &Fixture, key: &'static str, cx: &mut TestAppContext) -> bool {
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx)).unwrap()
}

#[gpui_kit::test]
fn build_run_and_debug_follow_the_worktree(cx: &mut TestAppContext) {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(ProgramPlugin)], vec![]), cx);
    let id = fixture.new_thread(cx);
    let worktree = fixture.move_to_new_worktree(&id, cx);
    fixture.until_both_show(&id, &worktree, cx);
    std::fs::write(worktree.join("lib.rs"), "fn worktree_only() {}").unwrap();
    let build = if cfg!(target_os = "macos") {
        "cmd-shift-b"
    } else {
        "ctrl-shift-b"
    };
    for (key, file) in [(build, "build.diff"), ("ctrl-f5", "run.diff"), ("f5", "debug-requested")] {
        assert!(press(&fixture, key, cx), "{key} did not reach the workspace");
        fixture.until(file, cx, |this, _| {
            worktree.join(file).exists() && this.ide.read().current().is_some_and(|handle| handle.read().run_state() == RunState::Idle)
        });
        assert!(!fixture.app.join(file).exists());
    }
    for file in ["build.diff", "run.diff"] {
        assert!(std::fs::read_to_string(worktree.join(file)).unwrap().contains("worktree_only"));
    }
}

#[gpui_kit::test]
fn an_unavailable_worktree_blocks_f5_in_the_previous_checkout(cx: &mut TestAppContext) {
    let fixture = Fixture::with_plugins(Plugins::new(vec![Box::new(ProgramPlugin)], vec![]), cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.remove_worktree(&worktree);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until("worktree unavailable", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    assert!(!press(&fixture, "f5", cx));
    assert!(!press(&fixture, "ctrl-f5", cx));
    assert!(!fixture.app.join("build.diff").exists());
}
