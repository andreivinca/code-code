//! The connections to other machines ([`Hosts`]), and what the plugin's machines,
//! workspaces, flows and tools reach them with ([`Reach`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use anyhow::Context as _;
use code_code_core::events::{Event, Events};
use code_code_core::machine_name::{HERE, own_name, reached_through};
use code_code_core::plugin::remote::{Caller, Callers, Connection, MachineLoad, RemoteMachine as _, RemoteProjectInfo, Window};
use code_code_core::runtime;
use code_code_remote_protocol::machines::edited;
use code_code_remote_protocol::{DEFAULT_PROGRAM, Welcome, calls};

use crate::askpass::KnownPasswords;
use crate::host::{Host, retry_after};
use crate::machine::CodeCodeMachine;

/// How long this machine's own code-code gets to come back after its connection ended (a
/// service that starts again), before a UI starts one.
const STARTS_AGAIN_WITHIN: Duration = Duration::from_secs(15);

/// The connections to other machines, by name, shared by the plugin's machines and projects.
#[derive(Clone, Default)]
pub(crate) struct Hosts {
    /// This code-code, as it says it is to the machines.
    own: Rc<Caller>,
    connections: Rc<RefCell<HashMap<String, Rc<Host>>>>,
    /// Where code-code is on the machines where it is not on the `PATH`.
    programs: Rc<RefCell<HashMap<String, String>>>,
    /// The passwords `ssh` got into the machines with, by machine, for as long as this
    /// code-code runs.
    passwords: Rc<RefCell<HashMap<String, KnownPasswords>>>,
    /// The machines added here, by name: each connection to one follows its list of projects.
    machines: Rc<RefCell<HashMap<String, Weak<CodeCodeMachine>>>>,
    /// This engine's window, which each connection to this machine's own code-code serves it.
    window: Rc<RefCell<Option<Rc<dyn Window>>>>,
}

impl Hosts {
    /// No connections yet, each to be made as `own`.
    pub(crate) fn of(own: Caller) -> Self {
        Self { own: Rc::new(own), ..Self::default() }
    }

    /// This code-code, as it says it is to the machines.
    pub(crate) fn own(&self) -> &Caller {
        &self.own
    }

    /// The machines connected to, live or not.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.connections.borrow().keys().cloned().collect();
        names.sort();
        names
    }

    /// The connection to `machine`, made when there is none (or it ended): through the
    /// connection to the machine that added it, when another one did. It follows the
    /// machine's lists of projects and of machines, who connects to it and how busy it is,
    /// when the machine is added.
    pub(crate) fn get(&self, machine: &str, events: &Events) -> Rc<Host> {
        self.connected(machine, events, true)
    }

    /// The connection to `machine` as [`Self::get`] makes it, except that one the user
    /// ended, or declined to give ssh a password for, stays ended before the user turns to
    /// the machine.
    pub(crate) fn get_unless_left(&self, machine: &str, events: &Events) -> Rc<Host> {
        self.connected(machine, events, false)
    }

    /// The connection to `machine`, made when there is none, or it ended and either
    /// `even_left` or it does not stay so ([`Host::stays_ended`]).
    fn connected(&self, machine: &str, events: &Events, even_left: bool) -> Rc<Host> {
        let kept = self.connections.borrow().get(machine).filter(|host| !host.has_ended() || (host.stays_ended() && !even_left)).cloned();
        let host = match kept {
            Some(host) => host,
            None => {
                let host = match reached_through(machine) {
                    _ if machine == HERE => self.connect_local(events),
                    Some(through) => Host::connect_through(&self.connected(through, events, even_left), machine, own_name(machine), events.clone()),
                    None => Host::connect(&self.own, machine, &self.program_or_default(machine), self.passwords(machine), events.clone()),
                };
                self.connections.borrow_mut().insert(machine.to_string(), host.clone());
                host
            }
        };
        if let Some(added) = self.added_machine(machine) {
            host.follow_projects(added.heard());
            host.follow_machines(added.heard_machines());
            host.follow_removals(added.heard_removals());
            host.watch_callers();
            host.watch_test_machine();
            host.watch_load();
        }
        host
    }

    /// A new connection to this machine's own code-code. One that ran until now may be
    /// starting again, so another one starts only once that had its time.
    fn connect_local(&self, events: &Events) -> Rc<Host> {
        let ran = self.connections.borrow().get(HERE).is_some_and(|host| host.welcome().is_some());
        let patience = match ran {
            true => STARTS_AGAIN_WITHIN,
            false => Duration::ZERO,
        };
        let host = Host::connect_local(&self.own, patience, events.clone());
        if let Some(window) = self.window.borrow().clone() {
            host.serve_window(window);
        }
        host
    }

    /// Reach `machine` by `host` from now on.
    #[cfg(test)]
    pub(crate) fn reach_by(&self, machine: &str, host: Rc<Host>) {
        self.connections.borrow_mut().insert(machine.to_string(), host);
    }

    /// Have `window` serve this machine's own code-code, from the next connection on.
    pub(crate) fn serve_window(&self, window: Rc<dyn Window>) {
        self.window.borrow_mut().replace(window);
    }

    /// Whether `machine` can be reached: not until something connects to it.
    pub(crate) fn connection(&self, machine: &str) -> Connection {
        self.connections.borrow().get(machine).map_or(Connection::Idle, |host| host.connection())
    }

    /// What the code-code of `machine` said of itself when last connected.
    pub(crate) fn welcome(&self, machine: &str) -> Option<Welcome> {
        self.connections.borrow().get(machine)?.welcome().cloned()
    }

    /// Who connects to `machine`, as it last said, while connected.
    pub(crate) fn callers(&self, machine: &str) -> Option<Callers> {
        self.connections.borrow().get(machine)?.callers()
    }

    /// Whether `machine` is a test machine, as it last said, while connected.
    pub(crate) fn is_test_machine(&self, machine: &str) -> Option<bool> {
        self.connections.borrow().get(machine)?.is_test_machine()
    }

    /// How busy `machine` is, as it last said, while connected.
    pub(crate) fn load(&self, machine: &str) -> Option<MachineLoad> {
        self.connections.borrow().get(machine)?.load()
    }

    /// Whether the user is to see that `machine` measures itself again.
    pub(crate) fn is_refreshing_load(&self, machine: &str) -> bool {
        self.connections.borrow().get(machine).is_some_and(|host| host.is_refreshing_load())
    }

    /// Where code-code is on `machine`, when it was given; `None` for the `PATH`.
    pub(crate) fn program(&self, machine: &str) -> Option<String> {
        self.programs.borrow().get(machine).cloned()
    }

    /// The program ssh runs on `machine`: where code-code is there when it was given,
    /// else `code-code` of its `PATH`.
    pub(crate) fn program_or_default(&self, machine: &str) -> String {
        self.program(machine).unwrap_or_else(|| DEFAULT_PROGRAM.to_string())
    }

    /// The passwords `ssh` got into `machine` with, which the connections to it share.
    pub(crate) fn passwords(&self, machine: &str) -> KnownPasswords {
        self.passwords.borrow_mut().entry(machine.to_string()).or_default().clone()
    }

    /// Run `program` on `machine` from the next connection on.
    pub(crate) fn set_program(&self, machine: &str, program: &str) {
        self.programs.borrow_mut().insert(machine.to_string(), program.to_string());
    }

    /// The machine added here as `machine`.
    pub(crate) fn added_machine(&self, machine: &str) -> Option<Rc<CodeCodeMachine>> {
        self.machines.borrow().get(machine).and_then(Weak::upgrade)
    }

    /// Whether `machine` was not reached because it has no code-code where ssh looked for it.
    pub(crate) fn program_missing(&self, machine: &str) -> bool {
        self.connections.borrow().get(machine).is_some_and(|host| host.program_missing())
    }

    /// End the connection to `machine`, if there is one, until the user turns to it.
    pub(crate) fn disconnect(&self, machine: &str) {
        let host = self.connections.borrow().get(machine).cloned();
        if let Some(host) = host {
            host.disconnect();
        }
    }

    /// Follow the lists of projects and of machines of `machine`, added here, from the
    /// next connection on.
    pub(crate) fn add_machine(&self, machine: &Rc<CodeCodeMachine>) {
        self.machines.borrow_mut().insert(machine.name(), Rc::downgrade(machine));
    }

    /// Stop following the lists of projects and of machines of `machine`, and forget the
    /// passwords `ssh` got in with: it was removed.
    pub(crate) fn remove_machine(&self, machine: &str) {
        self.machines.borrow_mut().remove(machine);
        self.passwords.borrow_mut().remove(machine);
        if let Some(host) = self.connections.borrow().get(machine) {
            host.unfollow_projects();
            host.unfollow_machines();
        }
    }
}

/// What the plugin's machines, workspaces, flows and tools reach other machines with:
/// the connections, and the engine's events for the connections made on the way.
#[derive(Clone)]
pub(crate) struct Reach {
    pub(crate) hosts: Hosts,
    /// Where this engine tells its frontends what changed.
    pub(crate) events: Events,
}

impl Reach {
    pub(crate) fn new(hosts: &Hosts, events: &Events) -> Self {
        Self { hosts: hosts.clone(), events: events.clone() }
    }

    /// The connection to `machine`, made when there is none (or it ended).
    pub(crate) fn host(&self, machine: &str) -> Rc<Host> {
        self.hosts.get(machine, &self.events)
    }

    /// Connect to `machine`, unless it is connected or no longer added here.
    pub(crate) fn connect_added(&self, machine: &str) {
        if self.hosts.added_machine(machine).is_some() {
            self.host(machine);
        }
    }

    /// Ready `to` to be where the machine added as `was` is reached from now on, run with
    /// the program given for `was` unless `to` has one. Fails when `to` is another machine
    /// added already.
    pub(crate) fn prepare_edit(&self, was: &str, to: &str) -> anyhow::Result<()> {
        anyhow::ensure!(was == to || self.hosts.added_machine(to).is_none(), "{to} is added already");
        if self.hosts.program(to).is_none()
            && let Some(program) = self.hosts.program(was)
        {
            self.hosts.set_program(to, &program);
        }
        Ok(())
    }

    /// Have the machine added as `was`, which [`Self::prepare_edit`] readied, reached at `to`
    /// from now on: its projects, once it answered there. One another machine added is
    /// reached from that one, which keeps reaching it at `was` unless it answers at `to`.
    pub(crate) async fn edit(&self, was: &str, to: &str) -> anyhow::Result<Vec<RemoteProjectInfo>> {
        let Some(through) = reached_through(was) else {
            return self.host(to).call(calls::list_projects()).await;
        };
        let adding = self.host(through);
        let change = |was: &str, to: &str| calls::change_machines(edited(own_name(was), own_name(to), self.hosts.program(to)));
        adding.call(change(was, to)).await?;
        let reached = self.host(to).call(calls::list_projects()).await;
        if let Err(error) = &reached
            && was != to
        {
            adding.call(change(to, was)).await.with_context(|| format!("{error:#}; {through} goes on reaching it there"))?;
        }
        reached
    }

    /// The connection to `machine` as [`Hosts::get_unless_left`] makes it.
    pub(crate) fn host_unless_left(&self, machine: &str) -> Rc<Host> {
        self.hosts.get_unless_left(machine, &self.events)
    }

    /// Stay connected to this machine's own code-code, connecting again each time the
    /// connection ended; the user is told, once for each reason, when it cannot be reached.
    pub(crate) fn keep_core(self) {
        runtime::spawn(async move {
            let mut failures = 0;
            let mut told = None;
            loop {
                let host = self.host(HERE);
                host.end_of_connection().await;
                let reason = match host.connection() {
                    Connection::Offline(reason) if host.welcome().is_none() => Some(reason),
                    _ => None,
                };
                failures = match reason {
                    Some(_) => failures + 1,
                    None => 0,
                };
                if let Some(message) = reason.clone().filter(|_| reason != told) {
                    self.events.emit(Event::Error { workspace: None, title: "This machine's code-code cannot be reached".to_string(), message });
                }
                told = reason;
                drop(host);
                runtime::sleep(retry_after(failures)).await;
            }
        })
        .detach();
    }
}
