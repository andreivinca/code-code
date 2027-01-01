//! This engine's window, serving the code-code of this machine that it shows: what that
//! one asks of it, answered.

use std::rc::Rc;

use code_code_core::events::{Event, Question};
use code_code_core::plugin::remote::Window;
use code_code_core::runtime;
use code_code_remote_protocol::{self as protocol, ClientMessage, WindowCall, calls};
use serde_json::Value;

use super::Host;

impl Host {
    /// Have `window` answer what the code-code there asks of a window from now on.
    pub(crate) fn serve_window(&self, window: Rc<dyn Window>) {
        let (attaching, _) = calls::attach_window(window.tools()).split();
        drop(self.request(attaching));
        self.window.borrow_mut().replace(window);
    }

    /// The code-code there asks `asks` of the window, as its call `call`.
    pub(super) fn on_window_call(self: &Rc<Self>, call: u64, asks: WindowCall) {
        let window = self.window.borrow().clone();
        let (host, events) = (Rc::downgrade(self), self.events.clone());
        runtime::spawn(async move {
            let answer = match window {
                Some(window) => answer(window, asks, |question| events.emit(Event::Ask(question))).await,
                None => Err(anyhow::anyhow!("No window is attached")),
            };
            let answer = ClientMessage::WindowAnswer { call, answer: answer.map_err(|error| format!("{error:#}")) };
            if let (Some(host), Ok(message)) = (host.upgrade(), protocol::encode(&answer)) {
                host.send_message(message);
            }
        })
        .detach();
    }
}

/// What `window` answers to `asks`; `ask` puts a question to its user.
async fn answer(window: Rc<dyn Window>, asks: WindowCall, ask: impl Fn(Question)) -> anyhow::Result<Value> {
    match asks {
        WindowCall::Tool { name, args } => window.call(name, args).await,
        WindowCall::Show { project, thread } => window.show(project, thread).await.map(|()| Value::Null),
        WindowCall::OpenFile { project, args } => window.open_file(project, args).await,
        WindowCall::Ask { title, prompt, secret } => {
            let (question, answered) = Question::new(title, prompt, secret);
            ask(question);
            Ok(answered.recv().await.ok().flatten().map_or(Value::Null, Value::from))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    use code_code_core::Ide;
    use code_code_core::events::{Event, Question};
    use code_code_core::ide::{ProjectRef, ProjectsView, WorkspaceRequest};
    use code_code_core::machine_name::HERE;
    use code_code_core::plugin::Plugins;
    use code_code_core::plugin::remote::{AgentTools, Caller, CallerChange, Connection, Flow as _, FlowAnswer, FlowStep, Found, MachineChange, Window};
    use code_code_core::runtime::{self, LocalFuture, Model};
    use code_code_core::state::AppState;
    use code_code_core::testing::Scratch;
    use code_code_remote_protocol::machines::{PLUGIN, edited};
    use code_code_remote_protocol::{self as protocol, ClientMessage, calls};
    use serde_json::{Value, json};

    use super::super::tests::There;
    use crate::RemoteCodeCodePlugin;
    use crate::flow::ReachMachine;
    use crate::hosts::{Hosts, Reach};
    use crate::machine::CodeCodeMachine;
    use crate::server::{Threads, own_notebook, session_in_process};

    /// A window with one tool, which answers its arguments, and that shows nothing.
    struct Echo;

    impl Window for Echo {
        fn tools(&self) -> Vec<String> {
            vec!["echo".into()]
        }

        fn call(&self, name: String, args: Value) -> LocalFuture<anyhow::Result<Value>> {
            Box::pin(async move { Ok(json!({ name: args })) })
        }

        fn show(&self, project: ProjectRef, _: Option<String>) -> LocalFuture<anyhow::Result<()>> {
            Box::pin(async move { anyhow::bail!("{} is not shown", project.path.display()) })
        }

        fn open_file(&self, _: ProjectRef, args: Value) -> LocalFuture<anyhow::Result<Value>> {
            Box::pin(async move { Ok(args) })
        }
    }

    /// The engine of a UI attached to the one there, over a connection in this process.
    fn ui_of(there: &There) -> Model<Ide> {
        ui_with(there, there.tools())
    }

    /// [`ui_of`], whose machine runs the tools `tools`.
    fn ui_with(there: &There, tools: Rc<dyn AgentTools>) -> Model<Ide> {
        let plugin = RemoteCodeCodePlugin::default();
        let hosts = plugin.hosts.clone();
        let ui = Ide::attached_in_memory(Plugins::new(Vec::new(), vec![Box::new(plugin)]), AppState::first().in_memory()).unwrap();
        let events = ui.read().events().clone();
        let host = there.connected_as(HERE, tools, events);
        host.serve_window(Rc::new(Echo));
        hosts.reach_by(HERE, host);
        ui
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            runtime::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what}: it never came");
    }

    fn paths(ide: &Model<Ide>) -> Vec<PathBuf> {
        ide.read().projects().iter().map(|project| project.path().to_path_buf()).collect()
    }

    fn shown(ide: &Model<Ide>) -> Option<PathBuf> {
        let ide = ide.read();
        ide.active().map(|ix| ide.projects()[ix].path().to_path_buf())
    }

    #[test]
    fn a_ui_shows_the_projects_of_the_engine_it_is_attached_to_and_changes_them_there() {
        let (there, second, third) = (There::new("ui-projects"), Scratch::new("ui-second"), Scratch::new("ui-third"));
        let ui = ui_of(&there);
        runtime::block_on(async {
            ui.update(|ide| ide.restore(None)).unwrap();
            until("the project there shows", || shown(&ui).as_ref() == Some(&there.dir)).await;
            assert_eq!(ui.read().projects()[0].machine(), None);
            assert!(ui.read().machines().is_empty());
            until("its workspace is connected", || ui.read().current().is_some_and(|workspace| workspace.connection() == Connection::Online)).await;

            there.ide.update(|ide| ide.add_project(second.0.clone())).unwrap();
            until("a project opened there is listed", || paths(&ui) == paths(&there.ide) && paths(&ui).len() == 2).await;
            ui.update(|ide| ide.move_project(1, 0));
            until("it moved there too", || paths(&there.ide)[1] == there.dir).await;
            assert_eq!((shown(&ui), paths(&ui)), (Some(there.dir.clone()), paths(&there.ide)));

            let opening = ui.update(|ide| ide.open_here(third.0.clone()));
            opening.await.unwrap();
            until("what the UI shows is the project shown there", || shown(&there.ide) == shown(&ui) && paths(&there.ide).len() == 3).await;
            let ix = ui.read().active().unwrap();
            let closing = ui.update(|ide| ide.close_project(ix, false));
            closing.await.unwrap();
            until("a project closed here is closed there", || paths(&there.ide).len() == 2 && paths(&ui).len() == 2).await;
        });
    }

    #[test]
    fn a_ui_shows_the_project_again_once_the_workspace_of_a_closed_thread_ended_there() {
        let there = There::new("ui-closed-thread");
        let binding = own_notebook("t1", &there.dir);
        let ui = ui_with(&there, Rc::new(Threads(vec![binding.clone()])));
        let owner = ProjectRef { path: there.dir.clone(), machine: None };
        let online = || ui.read().current().is_some_and(|workspace| workspace.connection() == Connection::Online);
        runtime::block_on(async {
            ui.update(|ide| ide.restore(None)).unwrap();
            until("the project there shows", online).await;
            let original = ui.read().current().unwrap().id();
            for _ in 0..2 {
                let request = WorkspaceRequest::Bound { owner: owner.clone(), binding: Box::new(binding.clone()) };
                let resolved = Ide::resolve_workspace(&ui, request).await.unwrap();
                ui.update(|ide| ide.present(&resolved)).unwrap();
                until("the thread's workspace shows", online).await;
                assert_eq!((ui.read().current().unwrap().id(), ui.read().loaded().len()), (resolved.handle.id(), 2));
                assert_ne!(resolved.handle.id(), original);

                there.ide.update(|ide| ide.close_thread_workspace(&owner, "t1"));
                until("the project shows in its place", || ui.read().current().is_some_and(|workspace| workspace.id() == original)).await;
                assert_eq!((online(), ui.read().loaded().len()), (true, 1));
            }
        });
    }

    #[test]
    fn a_ui_hears_how_busy_its_own_machine_is() {
        let there = There::new("ui-load");
        let ui = ui_of(&there);
        let load = || ui.read().machine(HERE).unwrap().load();
        assert_eq!(load(), None);
        runtime::block_on(async {
            ui.update(|ide| ide.restore(None)).unwrap();
            until("this machine said how busy it is", || load().is_some()).await;
        });
    }

    #[test]
    fn machines_added_in_a_ui_or_in_its_engine_are_the_same_ones() {
        let there = There::new("ui-machines");
        let ui = ui_of(&there);
        let add = |name: &str| MachineChange::Add { plugin: "code-code".into(), saved: json!({ "host": name }) };
        runtime::block_on(async {
            ui.update(|ide| ide.restore(None)).unwrap();
            ui.update(|ide| ide.change_machines(add("workpc"))).unwrap();
            until("the machine added here is added there", || names(&there.ide) == ["workpc"]).await;
            there.ide.update(|ide| ide.change_machines(add("buildbox"))).unwrap();
            until("the machine added there is listed here", || names(&ui) == ["workpc", "buildbox"]).await;
            let removing = ui.update(|ide| ide.remove_machine("workpc"));
            removing.await.unwrap();
            until("the machine removed here is removed there", || names(&there.ide) == ["buildbox"] && names(&ui) == ["buildbox"]).await;
        });
    }

    /// An engine with the machine there added as `workpc`, which added `buildbox`, once it
    /// knows both; with its connections.
    async fn with_a_machine_of_a_machine(there: &There) -> (Model<Ide>, Hosts) {
        let add = |name: &str| MachineChange::Add { plugin: PLUGIN.into(), saved: json!({ "host": name }) };
        there.ide.update(|ide| ide.change_machines(add("buildbox"))).unwrap();
        let plugin = RemoteCodeCodePlugin::default();
        let hosts = plugin.hosts.clone();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), vec![Box::new(plugin)]));
        ide.update(|ide| ide.change_machines(add("workpc"))).unwrap();
        reach_workpc(there, &ide, &hosts);
        until("the machine added there is listed here", || names(&ide) == ["workpc", "workpc/buildbox"]).await;
        (ide, hosts)
    }

    /// Have `ide` reach the machine there as `workpc`, over a new connection in this process.
    fn reach_workpc(there: &There, ide: &Model<Ide>, hosts: &Hosts) {
        let events = ide.read().events().clone();
        hosts.reach_by("workpc", there.connected_as("workpc", there.tools(), events));
        ide.read().machine("workpc").unwrap().connect();
    }

    fn names(ide: &Model<Ide>) -> Vec<String> {
        ide.read().machines().iter().map(|entry| entry.name()).collect()
    }

    #[test]
    fn a_machine_another_one_added_is_edited_and_removed_there() {
        let there = There::new("nested-edit");
        runtime::block_on(async {
            let (ide, hosts) = with_a_machine_of_a_machine(&there).await;
            let reach = Reach::new(&hosts, ide.read().events());
            let flow = ReachMachine::edit("workpc/buildbox", &reach);
            let FlowStep::Pick(first) = flow.start().await else {
                panic!("the address isn't asked");
            };
            assert_eq!((first.query.as_str(), first.title.as_deref()), ("buildbox", Some("Edit workpc/buildbox")));
            let FlowStep::Pick(again) = flow.answer(FlowAnswer::Typed("me@away.invalid".into())).await else {
                panic!("an address that does not answer was taken");
            };
            assert_eq!(again.query, "me@away.invalid");
            until("the machine is reached where it was", || names(&there.ide) == ["buildbox"] && names(&ide) == ["workpc", "workpc/buildbox"]).await;

            ide.update(|ide| ide.set_projects_view(ProjectsView { expanded: vec!["workpc/buildbox".into()], ..ProjectsView::default() }));
            let adding = ide.read().machine("workpc").unwrap().clone();
            adding.change_machines(edited("buildbox", "me@new.invalid", None)).await.unwrap();
            let machine = CodeCodeMachine::added("workpc/me@new.invalid", &reach);
            ide.update(|ide| ide.add_found(PLUGIN, Found::Edited { was: "workpc/buildbox".into(), machine })).unwrap();
            until("the machine is reached at its new address", || names(&there.ide) == ["me@new.invalid"] && names(&ide) == ["workpc", "workpc/me@new.invalid"]).await;
            assert_eq!(ide.read().projects_view().expanded, ["workpc/me@new.invalid"]);

            let removing = ide.update(|ide| ide.remove_machine("workpc/me@new.invalid"));
            removing.await.unwrap();
            assert_eq!((names(&ide), names(&there.ide)), (vec!["workpc".to_string()], Vec::new()));
        });
    }

    #[test]
    fn a_machine_disconnected_from_stays_so_until_the_user_turns_to_it() {
        let there = There::new("disconnect");
        runtime::block_on(async {
            let (ide, hosts) = with_a_machine_of_a_machine(&there).await;
            let connection = || ide.read().machine("workpc").unwrap().connection();
            until("the project there is listed", || !paths(&ide).is_empty()).await;
            ide.update(|ide| ide.show_lead(Some("workpc"))).unwrap();
            until("the project there is connected", || ide.read().current().is_some_and(|workspace| workspace.connection() == Connection::Online)).await;

            ide.update(|ide| ide.disconnect_machine("workpc")).unwrap();
            assert_eq!(connection(), Connection::Idle);
            assert!(ide.read().lead_machine().is_none());
            runtime::sleep(Duration::from_millis(800)).await;
            let refused = ide.read().machine("workpc").unwrap().open_chat();
            assert!(refused.await.is_err_and(|error| format!("{error:#}").contains("Disconnected")));
            assert_eq!((connection(), names(&ide)), (Connection::Idle, vec!["workpc".to_string(), "workpc/buildbox".to_string()]));

            reach_workpc(&there, &ide, &hosts);
            until("the machine is connected again", || connection() == Connection::Online).await;
        });
    }

    #[test]
    fn a_ui_asks_about_the_files_of_an_engine_that_ends_with_it() {
        let (there, on_its_own) = (There::new("ui-started"), There::new("ui-found"));
        there.ide.update(|ide| ide.end_with_windows(Duration::from_secs(60)));
        let (ui, of_service) = (ui_of(&there), ui_of(&on_its_own));
        let ends = |ui: &Model<Ide>| ui.read().core().is_some_and(|core| core.ends_with_uis());
        let kept = |ui: &Model<Ide>| ui.read().loaded().len() - ui.read().lost_on_quit().len();
        runtime::block_on(async {
            for ui in [&ui, &of_service] {
                ui.update(|ide| ide.restore(None)).unwrap();
                until("the project there shows", || ui.read().current().is_some_and(|workspace| workspace.connection() == Connection::Online)).await;
            }
            assert_eq!((ends(&ui), kept(&ui)), (true, 0));
            assert_eq!((ends(&of_service), kept(&of_service)), (false, 1));
        });
    }

    #[test]
    fn an_engine_a_ui_started_ends_once_the_connection_of_its_window_does() {
        let there = There::new("ui-gone");
        there.ide.update(|ide| ide.end_with_windows(Duration::from_secs(60)));
        let events = there.ide.read().events().subscribe();
        let (client, _answers) = session_in_process(&there.ide, there.tools());
        runtime::block_on(async {
            client.send(protocol::hello(&Caller::named("me@here"))).await.unwrap();
            let attaching = ClientMessage::Request { id: 1, request: calls::attach_window(Vec::new()).split().0 };
            client.send(protocol::encode(&attaching).unwrap()).await.unwrap();
            until("the window is attached", || there.ide.read().window_in_front().is_some()).await;
            drop(client);
            while !matches!(events.recv().await.unwrap(), Event::StopRequested) {}
        });
    }

    #[test]
    fn an_engine_asks_the_window_attached_and_tells_it_when_it_ends() {
        let there = There::new("ui-window");
        let ui = ui_of(&there);
        let events = ui.read().events().subscribe();
        runtime::block_on(async {
            until("the window is attached", || there.ide.read().window_with("echo").is_some()).await;
            assert!(there.ide.read().window_with("open_in_browser").is_none());
            let attached = there.ide.read().window_in_front().cloned().unwrap();
            assert_eq!(attached.window.call("echo".into(), json!(7)).await.unwrap(), json!({ "echo": 7 }));
            let refused = attached.window.show(ProjectRef { path: "/a".into(), machine: None }, None).await.unwrap_err();
            assert_eq!(refused.to_string(), "/a is not shown");

            for said in [Some("secret".to_string()), None] {
                let (question, answered) = Question::new("ssh workpc", "password:", true);
                there.ide.read().events().emit(Event::Ask(question));
                loop {
                    if let Event::Ask(question) = events.recv().await.unwrap() {
                        assert_eq!((question.title.as_str(), question.secret), ("ssh workpc", true));
                        question.answer(said.clone());
                        break;
                    }
                }
                assert_eq!(answered.recv().await.unwrap(), said);
            }

            there.ide.read().request_stop(false).unwrap();
            while !matches!(events.recv().await.unwrap(), Event::StopRequested) {}
        });
    }

    /// The engine of the code-code `own`, with the machine there added as `workpc` once it is
    /// connected; with its connections.
    async fn parent_of(there: &There, own: &Caller) -> (Model<Ide>, Hosts) {
        let plugin = RemoteCodeCodePlugin::of(own.clone());
        let hosts = plugin.hosts.clone();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), vec![Box::new(plugin)]));
        ide.update(|ide| ide.change_machines(MachineChange::Add { plugin: PLUGIN.into(), saved: json!({ "host": "workpc" }) })).unwrap();
        connect_parent(there, own, &ide, &hosts);
        until("the parent is connected", || parents(&there.ide).contains(&own.computer)).await;
        (ide, hosts)
    }

    /// Have `ide`, of the code-code `own`, connect to the machine there, added as `workpc`.
    fn connect_parent(there: &There, own: &Caller, ide: &Model<Ide>, hosts: &Hosts) {
        let events = ide.read().events().clone();
        hosts.reach_by("workpc", there.connected_by(own, "workpc", there.tools(), events));
        ide.read().machine("workpc").unwrap().connect();
    }

    fn parents(ide: &Model<Ide>) -> Vec<String> {
        ide.read().callers().unwrap().parents().iter().map(|parent| parent.caller.computer.clone()).collect()
    }

    fn laptop() -> Caller {
        Caller { identity: Some("laptop".into()), ..Caller::named("me@laptop") }
    }

    #[test]
    fn a_parent_that_is_removed_takes_the_machine_out_of_its_list() {
        let there = There::new("parent-removed");
        runtime::block_on(async {
            let (ide, hosts) = parent_of(&there, &laptop()).await;
            let events = ide.read().events().subscribe();
            let removing = there.ide.update(|ide| ide.change_callers(CallerChange::Remove("me@laptop".into())));
            removing.await.unwrap();
            until("the machine left the parent's list", || names(&ide).is_empty() && parents(&there.ide).is_empty()).await;
            let told = std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event, Event::Error { message, .. } if message.contains("workpc removed this machine")));
            assert!(told, "the parent's user was not told why");
            assert!(hosts.added_machine("workpc").is_none());
        });
    }

    #[test]
    fn a_blocked_parent_is_kept_out_until_it_is_unblocked() {
        let there = There::new("parent-blocked");
        runtime::block_on(async {
            let (ide, hosts) = parent_of(&there, &laptop()).await;
            let kept_out = || matches!(ide.read().machine("workpc").unwrap().connection(), Connection::Offline(reason) if reason.contains("blocked the connection from this machine"));
            let blocking = there.ide.update(|ide| ide.change_callers(CallerChange::Block("me@laptop".into())));
            blocking.await.unwrap();
            until("the parent is disconnected", || kept_out() && parents(&there.ide).is_empty()).await;
            assert!(hosts.get_unless_left("workpc", ide.read().events()).stays_ended(), "it connects again by itself");

            let renamed = Caller { computer: "me@new-name".into(), ..laptop() };
            connect_parent(&there, &renamed, &ide, &hosts);
            until("the parent is refused", kept_out).await;
            assert_eq!((parents(&there.ide), names(&ide)), (Vec::new(), vec!["workpc".to_string()]));

            let unblocking = there.ide.update(|ide| ide.change_callers(CallerChange::Unblock("laptop".into())));
            unblocking.await.unwrap();
            connect_parent(&there, &laptop(), &ide, &hosts);
            until("the parent is let in", || parents(&there.ide) == ["me@laptop"]).await;
        });
    }

    #[test]
    fn a_parent_that_does_not_say_who_it_is_can_only_be_blocked_by_its_name() {
        let there = There::new("parent-old");
        runtime::block_on(async {
            let (ide, _hosts) = parent_of(&there, &Caller::named("me@old")).await;
            let removing = there.ide.update(|ide| ide.change_callers(CallerChange::Remove("me@old".into())));
            assert!(removing.await.is_err());
            assert_eq!((parents(&there.ide), names(&ide)), (vec!["me@old".to_string()], vec!["workpc".to_string()]));
            let blocking = there.ide.update(|ide| ide.change_callers(CallerChange::Block("me@old".into())));
            blocking.await.unwrap();
            until("the parent is disconnected", || parents(&there.ide).is_empty()).await;
        });
    }

    #[test]
    fn a_ui_shows_and_changes_who_connects_to_its_engine() {
        let there = There::new("ui-parents");
        let ui = ui_of(&there);
        runtime::block_on(async {
            ui.update(|ide| ide.restore(None)).unwrap();
            let (_parent, _hosts) = parent_of(&there, &laptop()).await;
            until("the UI knows the parent", || ui.read().callers().is_some_and(|callers| callers.parents().iter().any(|parent| parent.caller == laptop()))).await;
            let blocking = ui.update(|ide| ide.change_callers(CallerChange::Block("laptop".into())));
            blocking.await.unwrap();
            let blocked = |ide: &Model<Ide>| ide.read().callers().is_some_and(|callers| callers.blocked.iter().any(|blocked| blocked.caller == laptop()));
            until("it is blocked in the engine and in the UI", || blocked(&there.ide) && blocked(&ui)).await;
        });
    }
}
