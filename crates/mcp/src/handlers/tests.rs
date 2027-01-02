//! Where calls go and what they may touch: projects of several machines, the workspace a
//! thread's agent works in, and files outside it.

mod data;
mod window;

use std::path::{Path, PathBuf};

use code_code_chat::bindings::ThreadRecord;
use code_code_chat::test_runs::{PROJECT_TESTS, TestsPage, TestsQuestion};
use code_code_core::Ide;
use code_code_core::ide::{BindingState, ThreadBinding, ThreadCheckout, WorkspaceKey};
use code_code_core::plugin::remote::{AgentTools as _, RemoteProject};
use code_code_core::plugin::{Plugins, Provisioning};
use code_code_core::runtime::{self, Model};
use code_code_core::testing::{RemoteStub, Scratch, git};
use serde_json::{Value, json};

use loft_protocol::ChatRole;

use super::{Asker, RemoteCalls, answer, call_tool};
use crate::caller::{Origin, Threads};
use crate::{Tool, ToolArgs, ToolId};

/// Where `write_file` of `path`, naming no project, runs.
fn write_file(ide: &Model<Ide>, path: &str) -> anyhow::Result<Value> {
    let args = ToolArgs::new(json!({ "path": path, "text": "example" }));
    runtime::block_on(call_tool(ide, ToolId::Server(Tool::WriteFile), &args, Asker::Free { home: None }, None))
}

#[test]
fn a_path_in_projects_of_several_machines_needs_the_call_to_say_which() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let projects = vec![RemoteStub::project("alpha", "/src/project"), RemoteStub::project("beta", "/src/project"), RemoteStub::project("beta", "/src/beta-only")];
    ide.update(|ide| ide.add_remote_projects("sample", projects)).unwrap();
    assert_eq!(ide.read().active(), Some(0));
    let ambiguous = write_file(&ide, "/src/project/main.rs").unwrap_err().to_string();
    assert!(ambiguous.contains("alpha") && ambiguous.contains("beta"), "{ambiguous}");
    assert_eq!(write_file(&ide, "/src/beta-only/main.rs").unwrap(), json!({ "ran_on": "beta" }));
    ide.update(|ide| ide.move_project(2, 0));
    assert!(write_file(&ide, "/src/project/main.rs").is_err());
    assert_eq!(write_file(&ide, "/src/beta-only/main.rs").unwrap(), json!({ "ran_on": "beta" }));
}

#[test]
fn a_file_opened_on_another_machine_shows_its_project_first() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let projects = vec![RemoteStub::project("alpha", "/src/shown"), RemoteStub::project("beta", "/src/other")];
    ide.update(|ide| ide.add_remote_projects("sample", projects)).unwrap();
    assert_eq!(ide.read().active(), Some(0));
    let args = ToolArgs::new(json!({ "path": "/src/other/main.rs" }));
    let opened = runtime::block_on(call_tool(&ide, ToolId::Server(Tool::OpenFile), &args, Asker::Free { home: None }, None)).unwrap();
    assert_eq!(opened, json!({ "ran_on": "beta" }));
    assert_eq!(ide.read().active(), Some(1));
}

#[test]
fn a_call_from_a_projects_folder_acts_on_that_project() {
    let scratch = Scratch::new("caller");
    let (chat, shown) = (scratch.0.join("chat"), scratch.0.join("shown"));
    std::fs::create_dir_all(chat.join("src")).unwrap();
    std::fs::create_dir_all(&shown).unwrap();
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let chat = ide.update(|ide| ide.add_project(chat)).unwrap().index;
    let shown = ide.update(|ide| ide.open_project(shown)).unwrap().index;
    let (chat, shown) = (ide.read().projects()[chat].path().to_path_buf(), ide.read().projects()[shown].path().to_path_buf());
    let threads = Threads::kept(Vec::new());
    let status_of = |args: Value, folder: &PathBuf| {
        let origin = Origin { thread: None, folder: Some(folder.clone()) };
        runtime::block_on(answer(&ide, &threads, ToolId::Server(Tool::GetStatus), ToolArgs::new(args), &origin)).map(|status| PathBuf::from(status["project"].as_str().unwrap()))
    };
    let in_chat = chat.join("src");
    assert_eq!(status_of(json!({}), &in_chat).unwrap(), chat);
    assert!(status_of(json!({ "project": "@lead" }), &in_chat).unwrap_err().to_string().contains("The Lead is a chat"));
    assert_eq!(status_of(json!({ "path": "/elsewhere/file.rs" }), &in_chat).unwrap(), shown);
    assert_eq!(status_of(json!({}), &scratch.0).unwrap(), shown);
}

#[test]
fn only_a_leads_messages_start_threads_in_auto_on_other_machines_too() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let machine = RemoteStub::new("beta");
    let project = RemoteProject { workspace: machine.clone(), ..RemoteStub::project("beta", "/src/app") };
    ide.update(|ide| ide.add_remote_projects("sample", vec![project])).unwrap();
    let record = |thread: &str, role| ThreadRecord { thread: thread.into(), role, cwd: "/home/me".into(), binding: None, spawned_by: None };
    let threads = Threads::kept(vec![record("lead", Some(ChatRole::Lead)), record("project", Some(ChatRole::Project)), record("old", None)]);
    let sent_by = |thread: Option<&str>, tool: Tool| {
        let origin = Origin { thread: thread.map(str::to_string), folder: None };
        let args = ToolArgs::new(json!({ "project": "/src/app", "text": "go" }));
        runtime::block_on(answer(&ide, &threads, ToolId::Server(tool), args, &origin)).unwrap();
        machine.called_with()
    };
    let sent = sent_by(Some("lead"), Tool::SendChatMessage);
    assert_eq!((&sent["new_thread_permission_mode"], &sent["permission_mode"]), (&json!("auto"), &Value::Null), "{sent}");
    assert_eq!(sent_by(Some("lead"), Tool::GetChatThread)["new_thread_permission_mode"], Value::Null);
    for caller in [Some("project"), Some("old"), None] {
        assert_eq!(sent_by(caller, Tool::SendChatMessage)["new_thread_permission_mode"], Value::Null, "{caller:?}");
    }
}

#[test]
fn a_message_says_which_thread_sent_it_to_the_machine_that_runs_it() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let machine = RemoteStub::new("beta");
    let project = RemoteProject { workspace: machine.clone(), ..RemoteStub::project("beta", "/src/app") };
    ide.update(|ide| ide.add_remote_projects("sample", vec![project])).unwrap();
    let record = ThreadRecord { thread: "t1".into(), role: Some(ChatRole::Project), cwd: "/home/me".into(), binding: None, spawned_by: None };
    let threads = Threads::kept(vec![record]);
    for (thread, said) in [(Some("t1"), json!("t1")), (None, Value::Null)] {
        let origin = Origin { thread: thread.map(str::to_string), folder: None };
        let args = ToolArgs::new(json!({ "project": "/src/app", "text": "go" }));
        runtime::block_on(answer(&ide, &threads, ToolId::Server(Tool::SendChatMessage), args, &origin)).unwrap();
        assert_eq!(machine.called_with()["started_by_thread"], said);
    }
}

/// What a call of `tool` with `args` by the agent of `t1`, a thread `lead` started, does to
/// what it follows, answered `result` on `machine`.
fn after(ide: &Model<Ide>, tool: Tool, args: Value, machine: Option<&str>, mut result: Value) -> Value {
    let origin = Origin { thread: Some("t1".into()), folder: None };
    let following = super::following::Following::of(ide, &ToolId::Server(tool), &ToolArgs::new(args), &origin, Some("lead"), machine.map(str::to_string)).unwrap();
    following.after(ide, &mut result);
    result
}

#[test]
fn an_agent_follows_what_it_sends_until_it_reads_or_stops_it() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    ide.update(|ide| ide.reach_chat_here(|| anyhow::bail!("no host in this test")));
    let followed = || -> Vec<(Option<String>, String)> { ide.read().followed_threads().into_iter().map(|followed| (followed.machine, followed.thread)).collect() };
    let sent = |thread: &str| json!({ "thread_id": thread, "started": true, "after_turn": null });

    let answer = after(&ide, Tool::SendChatMessage, json!({ "text": "go" }), Some("beta"), sent("t2"));
    assert_eq!(answer, json!({ "thread_id": "t2", "started": true, "wakes_you": true }));
    assert_eq!(followed(), [(Some("beta".into()), "t2".into())]);
    for (args, thread) in [(json!({ "wake_when_done": false }), "t3"), (json!({ "thread": "lead" }), "lead"), (json!({ "thread": "t1" }), "t1")] {
        assert_eq!(after(&ide, Tool::SendChatMessage, args, None, sent(thread))["wakes_you"], false, "{thread}");
    }
    assert_eq!(followed().len(), 1);

    let outcome = |status: &str| json!({ "thread_id": "t2", "status": status, "last_turn": { "turn_id": "a", "status": "completed" } });
    after(&ide, Tool::GetChatThread, json!({}), None, outcome("idle"));
    after(&ide, Tool::GetChatThread, json!({}), Some("beta"), outcome("running"));
    assert_eq!(followed().len(), 1, "neither another machine's thread nor work going on ends it");
    after(&ide, Tool::GetChatThread, json!({}), Some("beta"), outcome("idle"));
    assert!(followed().is_empty());

    after(&ide, Tool::SendChatMessage, json!({}), None, sent("t2"));
    after(&ide, Tool::CloseChatThread, json!({}), None, json!({ "thread_id": "t2", "closed": false }));
    assert_eq!(followed().len(), 1, "it runs on");
    after(&ide, Tool::StopChat, json!({}), None, json!({ "thread_id": "t2", "stopped": true }));
    assert!(followed().is_empty());
}

#[test]
fn a_wait_hears_of_its_projects_threads_when_it_asks_and_the_lead_of_every_one() {
    use code_code_core::ide::{HappenedThread, What};

    let scratch = Scratch::new("thread-events");
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    ide.update(|ide| ide.reach_chat_here(|| anyhow::bail!("no host in this test")));
    std::fs::create_dir_all(&scratch.0).unwrap();
    let ix = ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap().index;
    let project = ide.read().projects()[ix].path().to_path_buf();
    let finished = |id: &str| What::ThreadFinished { thread: HappenedThread { id: id.into(), title: "Work".into(), spawned_by: None }, outcome: Some("done".into()), stopped: false };
    ide.read().activity().update(|activity| {
        activity.log(None, Some(project.clone()), finished("mine"));
        activity.log(None, Some("/elsewhere".into()), finished("theirs"));
    });
    let heard = |args: Value| -> Vec<String> {
        let args = ToolArgs::new(args);
        let answer = runtime::block_on(call_tool(&ide, ToolId::Server(Tool::WaitForEvents), &args, Asker::Free { home: None }, None)).unwrap();
        answer["events"].as_array().unwrap().iter().filter_map(|event| event["thread_id"].as_str()).map(str::to_string).collect()
    };
    let asked = json!(["thread_finished"]);
    assert_eq!(heard(json!({ "project": project, "since": 0, "events": asked, "timeout_seconds": 1 })), ["mine"]);
    assert_eq!(heard(json!({ "project": "@lead", "since": 0, "events": asked, "timeout_seconds": 1 })), ["mine", "theirs"]);
    assert!(heard(json!({ "project": project, "since": 0, "timeout_seconds": 0 })).is_empty());
}

#[test]
fn the_lead_has_no_project_memory_and_only_a_threads_agent_reports() {
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    let call = |tool: Tool, args: Value| runtime::block_on(call_tool(&ide, ToolId::Server(tool), &ToolArgs::new(args), Asker::Free { home: None }, None)).unwrap_err().to_string();
    for tool in [Tool::GetProjectMemory, Tool::SaveProjectMemory, Tool::DeleteProjectMemory] {
        let refused = call(tool, json!({ "project": "@lead", "title": "a", "text": "b" }));
        assert!(refused.contains("The Lead is in no project"), "{refused}");
    }
    let refused = call(Tool::ReportResult, json!({ "outcome": "done", "summary": "All of it" }));
    assert!(refused.contains("Only the agent of a chat's thread"), "{refused}");
}

/// The project `app` of a Git repository, open beside the project shown, and the agent
/// of its thread `t1`, which works in a worktree of its own.
struct WorktreeAgent {
    ide: Model<Ide>,
    threads: Threads,
    origin: Origin,
    /// The original project's folder.
    app: PathBuf,
    /// The project shown, which the thread's agent never acts on unless it names it.
    shown: PathBuf,
    /// The project's folder in the thread's worktree.
    mine: PathBuf,
    _scratch: Scratch,
}

impl WorktreeAgent {
    fn new() -> Self {
        let scratch = Scratch::new("thread-calls");
        let (repo, shown) = (scratch.0.join("repo"), scratch.0.join("shown"));
        std::fs::create_dir_all(repo.join("app")).unwrap();
        std::fs::create_dir_all(&shown).unwrap();
        std::fs::write(repo.join("app").join("lib.rs"), "original\n").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        let worktree = scratch.0.join("worktrees").join("cedar");
        git(&repo, &["worktree", "add", "-q", "-b", "code-code/cedar", worktree.to_str().unwrap()]);
        let worktree = code_code_core::paths::canonical(&worktree).unwrap();

        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let app = ide.update(|ide| ide.add_project(repo.join("app"))).unwrap().index;
        let app = ide.read().projects()[app].path().to_path_buf();
        let shown = ide.update(|ide| ide.open_project(shown)).unwrap().index;
        let shown = ide.read().projects()[shown].path().to_path_buf();

        let checkout = ThreadCheckout { name: "cedar".into(), worktree: worktree.clone(), branch: "code-code/cedar".into(), base_branch: "main".into(), base_oid: String::new() };
        let binding = ThreadBinding {
            thread: "t1".into(),
            project: app.clone(),
            kind: "folder".into(),
            choice: "worktree".into(),
            provisioning: Provisioning::MappedCheckout,
            settings: None,
            label: None,
            cwd: worktree.join("app"),
            checkout: Some(checkout),
            state: BindingState::Ready,
            revision: 1,
        };
        let threads = Threads::kept(vec![ThreadRecord { thread: "t1".into(), role: Some(ChatRole::Project), cwd: worktree.join("app"), binding: Some(binding), spawned_by: None }]);
        let origin = Origin { thread: Some("t1".into()), folder: Some(worktree.join("app")) };
        Self { ide, threads, origin, app, shown, mine: worktree.join("app"), _scratch: scratch }
    }

    /// A call of `tool` with `args` by the thread's agent.
    fn call(&self, tool: Tool, args: Value) -> anyhow::Result<Value> {
        runtime::block_on(answer(&self.ide, &self.threads, ToolId::Server(tool), ToolArgs::new(args), &self.origin))
    }

    /// A call of `tool` with `args` by a client of no thread.
    fn call_as_another(&self, tool: Tool, args: Value) -> anyhow::Result<Value> {
        runtime::block_on(call_tool(&self.ide, ToolId::Server(tool), &ToolArgs::new(args), Asker::Free { home: None }, None))
    }

    /// The files of `folder`, by name.
    fn listing(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }
}

#[test]
fn a_threads_agent_works_in_its_own_worktree_while_another_project_shows() {
    let agent = WorktreeAgent::new();
    let shown_before = agent.ide.read().current().unwrap().id();
    let status = agent.call(Tool::GetStatus, json!({})).unwrap();
    assert!(code_code_core::paths::same_path(Path::new(status["project"].as_str().unwrap()), &agent.mine), "{status}");
    let mine = agent.mine.join("lib.rs");
    agent.call(Tool::WriteFile, json!({ "path": mine, "text": "the thread's\n" })).unwrap();
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "the thread's\n");
    let theirs = agent.call(Tool::WriteFile, json!({ "path": agent.app.join("lib.rs"), "text": "not the thread's\n" })).unwrap_err();
    assert!(format!("{theirs:#}").contains("not in the worktree"), "{theirs:#}");
    assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");

    assert_eq!(agent.ide.read().current().unwrap().id(), shown_before);
    assert_eq!(agent.ide.read().projects().len(), 2);
    let explicit = agent.call(Tool::GetStatus, json!({ "project": agent.shown })).unwrap();
    assert_eq!(Path::new(explicit["project"].as_str().unwrap()), agent.shown);
}

#[test]
fn a_remote_thread_call_writes_only_in_its_bound_workspace() {
    let agent = WorktreeAgent::new();
    let tools = RemoteCalls::new(&agent.ide, Vec::new());
    let record = runtime::block_on(agent.threads.of(&agent.origin)).unwrap().unwrap();
    let binding = record.binding.unwrap();
    let write = |args| runtime::block_on(tools.call_in_thread(binding.clone(), Tool::WriteFile.name().into(), args));
    let mine = agent.mine.join("lib.rs");
    write(json!({ "project": agent.app, "path": mine, "text": "remote" })).unwrap();
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "remote");
    assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");
    let other = agent.shown.join("other.rs");
    let refused = write(json!({ "project": agent.shown, "path": other, "text": "wrong" })).unwrap_err();
    assert!(refused.contains("another project"), "{refused}");
    let refused = write(json!({ "machine": "other", "path": other, "text": "wrong" })).unwrap_err();
    assert!(refused.contains("cannot name a machine"), "{refused}");
    assert!(!other.exists());
}

#[test]
fn a_device_asks_for_the_tests_of_a_project_or_of_a_thread_s_workspace() {
    let agent = WorktreeAgent::new();
    let tools = RemoteCalls::new(&agent.ide, Vec::new());
    let binding = runtime::block_on(agent.threads.of(&agent.origin)).unwrap().unwrap().binding.unwrap();
    let args = || json!({ "project": agent.app, "question": TestsQuestion::Page });
    let in_thread = || serde_json::from_value::<TestsPage>(runtime::block_on(tools.call_in_thread(binding.clone(), PROJECT_TESTS.into(), args())).unwrap()).unwrap();
    assert_eq!(in_thread().tests.runs, []);
    runtime::block_on(tools.call_in_thread(binding.clone(), Tool::RunTests.name().into(), json!({ "project": agent.app, "command": "true" }))).unwrap();
    assert_eq!(in_thread().tests.runs.len(), 1);
    let of_project: TestsPage = serde_json::from_value(runtime::block_on(tools.call(PROJECT_TESTS.into(), args())).unwrap()).unwrap();
    assert_eq!(of_project.tests.runs, [], "the thread's run is of its own workspace");
}

#[test]
fn exporting_a_view_checks_the_destination_before_reading_the_grid() {
    let agent = WorktreeAgent::new();
    let args = json!({ "project": agent.app, "path": agent.app.join("rows.csv"), "format": "csv", "view": "rows" });
    let binding = runtime::block_on(agent.threads.of(&agent.origin)).unwrap().unwrap().binding;
    let args = ToolArgs::new(args);
    let route = runtime::block_on(super::Route::of(&agent.ide, &ToolId::Server(Tool::ExportView), &args, Asker::of(binding, None))).unwrap();
    let super::Route::Here(target) = route else {
        panic!("the view must be read here");
    };
    let refused = runtime::block_on(super::views::export_view(&target, &args)).unwrap_err();
    assert!(refused.to_string().contains("not in the worktree"), "{refused:#}");
}

#[test]
fn a_thread_whose_project_closed_acts_on_no_other() {
    let agent = WorktreeAgent::new();
    agent.call(Tool::GetStatus, json!({})).unwrap();
    agent.ide.update(|ide| ide.close_local_project(0, false)).unwrap();
    for tool in [Tool::GetStatus, Tool::Build, Tool::Stop, Tool::ReadFile] {
        let refused = agent.call(tool, json!({ "path": agent.mine.join("lib.rs") })).unwrap_err();
        assert!(format!("{refused:#}").contains("which is not open in code-code"), "{}: {refused:#}", tool.name());
    }
    let shown = agent.call_as_another(Tool::GetStatus, json!({})).unwrap();
    assert_eq!(Path::new(shown["project"].as_str().unwrap()), agent.shown);
    assert_eq!(shown["status"], json!("Ready"));
}

#[test]
fn image_reads_preserve_binary_bytes_and_respect_the_threads_worktree() {
    let agent = WorktreeAgent::new();
    let mine = agent.mine.join("icon.PNG");
    std::fs::write(&mine, [0x89, 0x50, 0x4e, 0x47, 0, 0xff]).unwrap();
    let read = |path| agent.call(Tool::ReadFile, json!({ "path": path, "image": true }));
    assert_eq!(read(mine.clone()).unwrap()["image_base64"], "iVBORwD/");
    assert!(read(agent.mine.join("lib.rs")).is_err());
    let refused = read(agent.app.join("icon.png")).unwrap_err();
    assert!(format!("{refused:#}").contains("not in the worktree"), "{refused:#}");
    std::fs::File::create(&mine).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(read(mine).unwrap_err().to_string().contains("16 MiB"));
}

#[test]
fn a_threads_unsaved_change_is_what_its_project_reads_and_nothing_else_changes() {
    let agent = WorktreeAgent::new();
    let mine = agent.mine.join("lib.rs");
    agent.call(Tool::WriteFile, json!({ "path": mine, "text": "edited", "save": false })).unwrap();
    let qualified = agent.call(Tool::ReadFile, json!({ "project": agent.app, "path": mine })).unwrap();
    let unqualified = agent.call(Tool::ReadFile, json!({ "path": mine })).unwrap();
    assert_eq!((&qualified["text"], &qualified["unsaved"]), (&json!("edited"), &json!(true)));
    assert_eq!(qualified, unqualified);
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "original\n");
    assert_eq!(std::fs::read_to_string(agent.app.join("lib.rs")).unwrap(), "original\n");

    let status = agent.call(Tool::GetStatus, json!({ "project": agent.mine })).unwrap();
    assert_eq!(status["open_files"], json!([{ "path": mine, "unsaved": true }]));
    let original = agent.ide.update(|ide| ide.loaded_workspace(0)).unwrap().read().id();
    assert_eq!(agent.ide.read().owner_of(original), Some((0, WorkspaceKey::Original)));
    let original = agent.call_as_another(Tool::GetStatus, json!({ "project": agent.app })).unwrap();
    assert_eq!(original["open_files"], json!([]));
    let shown = agent.call_as_another(Tool::GetStatus, json!({ "project": agent.shown })).unwrap();
    assert_eq!(shown["open_files"], json!([]));
    assert_eq!(agent.ide.read().selected_thread(), None);
}

#[test]
fn copying_or_moving_out_of_a_threads_worktree_is_refused_before_anything_changes() {
    let agent = WorktreeAgent::new();
    let mine = agent.mine.join("lib.rs");
    let (theirs, ours) = (WorktreeAgent::listing(&agent.app), WorktreeAgent::listing(&agent.mine));
    for tool in [Tool::CopyFile, Tool::Move] {
        let refused = agent.call(tool, json!({ "project": agent.app, "path": mine, "to_folder": agent.app })).unwrap_err();
        assert!(format!("{refused:#}").contains("not in the worktree"), "{}: {refused:#}", tool.name());
    }
    #[cfg(unix)]
    {
        let escape = agent.mine.join("escape");
        std::os::unix::fs::symlink(&agent.app, &escape).unwrap();
        let refused = agent.call(Tool::CopyFile, json!({ "path": mine, "to_folder": escape })).unwrap_err();
        assert!(format!("{refused:#}").contains("not in the worktree"), "{refused:#}");
        std::fs::remove_file(&escape).unwrap();
    }
    let climbing = format!("{}/../../../repo/app", agent.mine.display());
    assert!(agent.call(Tool::CopyFile, json!({ "path": mine, "to_folder": climbing })).is_err());
    assert_eq!((WorktreeAgent::listing(&agent.app), WorktreeAgent::listing(&agent.mine)), (theirs, ours));
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), "original\n");
}

#[test]
fn opening_a_file_of_a_threads_worktree_shows_its_project_with_the_thread() {
    let agent = WorktreeAgent::new();
    let mine = agent.mine.join("lib.rs");
    agent.call(Tool::WriteFile, json!({ "path": mine, "text": "edited", "save": false })).unwrap();
    assert_eq!((agent.ide.read().active(), agent.ide.read().selected_thread()), (Some(1), None));
    let opened = agent.call(Tool::OpenFile, json!({ "path": mine })).unwrap();
    assert_eq!(opened["project"], json!("app"));
    assert_eq!((agent.ide.read().active(), agent.ide.read().selected_thread()), (Some(0), Some("t1")));
    let status = agent.call(Tool::GetStatus, json!({})).unwrap();
    assert_eq!(status["active_file"], json!(mine));
}

#[test]
fn a_threads_wait_hears_of_its_own_workspace_only() {
    let agent = WorktreeAgent::new();
    let (mine, theirs) = (agent.mine.join("lib.rs"), agent.app.join("lib.rs"));
    agent.call_as_another(Tool::GetStatus, json!({ "project": agent.app })).unwrap();
    let next = agent.call(Tool::WaitForEvents, json!({ "timeout_seconds": 1 })).unwrap()["next"].clone();
    agent.call_as_another(Tool::WriteFile, json!({ "path": theirs, "text": "theirs", "save": false })).unwrap();
    agent.call(Tool::WriteFile, json!({ "path": mine, "text": "mine", "save": false })).unwrap();
    let edited = |events: &Value| -> Vec<PathBuf> { events["events"].as_array().unwrap().iter().filter_map(|event| event["path"].as_str()).map(PathBuf::from).collect() };
    let heard = agent.call(Tool::WaitForEvents, json!({ "since": next, "events": ["file_edited"], "timeout_seconds": 5 })).unwrap();
    assert_eq!(edited(&heard), vec![mine.clone()], "{heard}");
    assert_eq!(heard["closed"], json!(false));
    let heard = agent.call_as_another(Tool::WaitForEvents, json!({ "project": agent.app, "since": next, "events": ["file_edited"], "timeout_seconds": 5 })).unwrap();
    assert_eq!(edited(&heard), vec![theirs], "{heard}");
}

#[test]
fn a_wait_distinguishes_two_plugin_instances_at_the_same_path() {
    use code_code_core::plugin::fixture::{self, NotebookPlugin};

    let scratch = Scratch::new("notebook-events");
    std::fs::create_dir_all(&scratch.0).unwrap();
    let dir = code_code_core::paths::canonical(&scratch.0).unwrap();
    std::fs::write(dir.join(fixture::MARKER), "").unwrap();
    let ide = Ide::in_memory(Plugins::new(vec![Box::new(NotebookPlugin)], Vec::new()));
    ide.update(|ide| ide.open_project(dir.clone())).unwrap();
    let tools = RemoteCalls::new(&ide, Vec::new());
    let call = |thread: &str, tool: Tool, args| {
        let binding = ThreadBinding {
            thread: thread.into(),
            project: dir.clone(),
            kind: fixture::KIND.into(),
            choice: fixture::SCRATCH.into(),
            provisioning: Provisioning::NewInstance,
            settings: None,
            label: None,
            cwd: dir.clone(),
            checkout: None,
            state: BindingState::Ready,
            revision: 1,
        };
        runtime::block_on(tools.call_in_thread(binding, tool.name().into(), args)).unwrap()
    };
    let file = dir.join("note.txt");
    std::fs::write(&file, "original").unwrap();
    let since = ide.read().activity().read().next_seq();
    for thread in ["a", "b"] {
        call(thread, Tool::WriteFile, json!({ "path": file, "text": thread, "save": false }));
    }
    let wait = json!({ "since": since, "events": ["file_edited"], "timeout_seconds": 2 });
    let a = call("a", Tool::WaitForEvents, wait.clone());
    let b = call("b", Tool::WaitForEvents, wait);
    assert_eq!(a["events"].as_array().unwrap().len(), 1, "{a}");
    assert_eq!(b["events"].as_array().unwrap().len(), 1, "{b}");
    assert_ne!(a["events"], b["events"]);
}

#[test]
fn opening_a_file_from_another_thread_also_routes_its_chat() {
    let agent = WorktreeAgent::new();
    agent.ide.update(|ide| ide.show_chat(Some(0), Some("t2".into()))).unwrap();
    assert_eq!(agent.ide.update(Ide::take_chat_selection), Some(code_code_core::ide::ChatSelection::Open("t2".into())));
    agent.call(Tool::OpenFile, json!({"path":agent.mine.join("lib.rs")})).unwrap();
    assert_eq!(agent.ide.read().selected_thread(), Some("t1"));
    assert_eq!(agent.ide.update(Ide::take_chat_selection), Some(code_code_core::ide::ChatSelection::Reveal("t1".into())));
}

#[cfg(unix)]
#[test]
fn a_caller_of_no_thread_runs_tests_and_waits_for_their_report() {
    let scratch = Scratch::new("run-tests");
    let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
    ide.update(|ide| ide.open_project(scratch.0.clone())).unwrap();
    let call = |tool: Tool, args: Value| runtime::block_on(call_tool(&ide, ToolId::Server(tool), &ToolArgs::new(args), Asker::Free { home: None }, None));
    assert!(call(Tool::GetTestRun, json!({})).is_err() && call(Tool::RunTests, json!({})).is_err(), "a folder has no usual command");
    assert!(call(Tool::FindTests, json!({})).is_err(), "nothing finds the tests of a folder");
    let asked = call(Tool::RunTests, json!({ "command": "echo one; echo two; exit 2" })).unwrap();
    assert_eq!(asked["wakes_you"], json!(false));
    let report = call(Tool::GetTestRun, json!({ "run_id": asked["run_id"], "wait": true, "timeout_seconds": 20, "lines": 1 })).unwrap();
    assert_eq!((&report["state"], &report["exit_code"], &report["output"]), (&json!("failed"), &json!(2), &json!("two")));
    let listed = call(Tool::ListTestRuns, json!({})).unwrap();
    assert_eq!((&listed["runs"][0]["run_id"], &listed["commands"]), (&asked["run_id"], &json!([])));
    assert!(call(Tool::StopTestRun, json!({})).is_err(), "it ended");
    assert!(call(Tool::OpenTest, json!({ "test": "one" })).is_err(), "no test of that name was read");
    assert_eq!(call(Tool::OpenTestOutput, json!({})).unwrap(), json!({ "run_id": asked["run_id"] }));
    assert!(call(Tool::RunTests, json!({ "again": asked["run_id"], "failed": true })).is_err(), "no test of it failed");
    let heard = call(Tool::WaitForEvents, json!({ "events": ["test_run_ended"], "since": 0, "timeout_seconds": 10 })).unwrap();
    assert_eq!((&heard["events"][0]["run_id"], &heard["events"][0]["state"]), (&asked["run_id"], &json!("failed")));
    let again = call(Tool::RunTests, json!({ "again": asked["run_id"] })).unwrap();
    assert!(again["run_id"] != asked["run_id"] && again["command"] == "echo one; echo two; exit 2", "{again}");
    assert!(call(Tool::ChooseTestMachine, json!({ "on": "box" })).is_err(), "no such machine is added");
    let elsewhere = call(Tool::RunTests, json!({ "command": "true", "on": "box" })).unwrap();
    let report = call(Tool::GetTestRun, json!({ "run_id": elsewhere["run_id"], "wait": true, "timeout_seconds": 20 })).unwrap();
    assert_eq!((&report["state"], &report["on"]), (&json!("not_started"), &json!("box")), "it ran here in place of there");
    assert_eq!(call(Tool::ChooseTestMachine, json!({ "on": "here" })).unwrap(), json!({ "tests_run_on": "here" }));
    assert_eq!(call(Tool::ChooseTestCommand, json!({ "command": "echo ok" })).unwrap(), json!({ "command": "echo ok", "commands": ["echo ok"] }));
    assert_eq!(call(Tool::ChooseTestCommand, json!({ "command": "echo fine", "replaces": "echo ok" })).unwrap()["commands"], json!(["echo fine"]));
    assert_eq!(call(Tool::RunTests, json!({})).unwrap()["command"], json!("echo fine"), "the one chosen runs when none is named");
    assert!(call(Tool::RemoveTestCommand, json!({ "command": "echo ok" })).is_err(), "it was replaced");
    assert_eq!(call(Tool::RemoveTestCommand, json!({ "command": "echo fine" })).unwrap(), json!({ "command": null, "commands": [] }));
}
