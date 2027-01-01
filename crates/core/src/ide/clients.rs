//! The clients connected to this engine: the code-codes of other machines, the phone, and
//! the UIs of this machine; and those it keeps out.

use std::future::ready;
use std::time::{SystemTime, UNIX_EPOCH};

use super::Ide;
use crate::events::{Event, FrontendId};
use crate::plugin::remote::{Blocked, Caller, CallerChange, Callers, Connected, Dismissal};
use crate::runtime::LocalFuture;

/// A client connected to this engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ConnectedClient {
    /// Who it is to the engine's workspaces.
    frontend: FrontendId,
    connected: Connected,
}

impl Ide {
    /// The client `frontend` is connected from now on as `caller`, in place of what it said
    /// it was before; the computer `through` passes its connection on, when one does.
    /// `false` when this engine keeps it out.
    pub fn client_connected(&mut self, frontend: FrontendId, caller: Caller, through: Option<String>) -> bool {
        self.clients.retain(|client| client.frontend != frontend);
        let admitted = !self.state.borrow().blocked.iter().any(|blocked| blocked.caller.is(&caller));
        if admitted {
            self.clients.push(ConnectedClient { frontend, connected: Connected { caller, through, since_ms: now_ms() } });
        }
        self.events.emit(Event::CallersChanged);
        admitted
    }

    /// The connection of the client `frontend` ended.
    pub fn client_gone(&mut self, frontend: FrontendId) {
        self.clients.retain(|client| client.frontend != frontend);
        self.events.emit(Event::CallersChanged);
    }

    /// Who connects to this machine: to its own engine, when this one shows it. `None`
    /// until that one said.
    pub fn callers(&self) -> Option<Callers> {
        match self.core() {
            Some(core) => core.callers(),
            None => Some(self.own_callers()),
        }
    }

    /// Who connects to this engine.
    fn own_callers(&self) -> Callers {
        let connected = self.clients.iter().map(|client| client.connected.clone()).collect();
        Callers { own: self.own_caller(), connected, blocked: self.state.borrow().blocked.clone() }
    }

    /// This code-code, as it says it is to the machines it connects to.
    fn own_caller(&self) -> Caller {
        self.plugins.remotes().iter().find_map(|plugin| plugin.own_caller()).unwrap_or_else(|| Caller::this(None))
    }

    /// Do what `change` says about one that connects to this machine, or is kept out of it.
    pub fn change_callers(&mut self, change: CallerChange) -> LocalFuture<anyhow::Result<()>> {
        if let Some(core) = self.core() {
            return core.change_callers(change);
        }
        Box::pin(ready(match change {
            CallerChange::Remove(name) => self.remove_parent(&name),
            CallerChange::Block(name) => self.block(&name),
            CallerChange::Unblock(name) => self.unblock(&name),
        }))
    }

    /// Have the parent `name` take this machine out of those it added.
    fn remove_parent(&mut self, name: &str) -> anyhow::Result<()> {
        let callers = self.own_callers();
        let parent = named(name, callers.parents().into_iter().map(|parent| &parent.caller))?;
        anyhow::ensure!(parent.identity.is_some(), "The code-code of {} is too old to be removed, and would connect again: block it, or update it there", parent.computer);
        self.dismiss(&parent, Dismissal::Removed);
        Ok(())
    }

    /// Keep out the client `name`, and end its connections, also those through other machines.
    fn block(&mut self, name: &str) -> anyhow::Result<()> {
        let callers = self.own_callers();
        let caller = named(name, callers.connected.iter().map(|connected| &connected.caller))?;
        anyhow::ensure!(!caller.is(&callers.own), "{} is this machine", caller.computer);
        self.change_blocked(|blocked| blocked.push(Blocked { caller: caller.clone(), since_ms: now_ms() }));
        self.dismiss(&caller, Dismissal::Blocked);
        Ok(())
    }

    /// Let the blocked `name` in again.
    fn unblock(&mut self, name: &str) -> anyhow::Result<()> {
        let caller = named(name, self.own_callers().blocked.iter().map(|blocked| &blocked.caller))?;
        self.change_blocked(|blocked| blocked.retain(|blocked| !blocked.caller.is(&caller)));
        Ok(())
    }

    /// Change those kept out as `change` does, and remember them.
    fn change_blocked(&self, change: impl FnOnce(&mut Vec<Blocked>)) {
        {
            let mut state = self.state.borrow_mut();
            change(&mut state.blocked);
            state.save_or_report(&self.events);
        }
        self.events.emit(Event::CallersChanged);
    }

    /// End the connections of `caller` for what `dismissal` says. One that only removes this
    /// machine from its own says nothing of the connections other machines pass on.
    fn dismiss(&self, caller: &Caller, dismissal: Dismissal) {
        for client in self.clients.iter().filter(|client| client.connected.caller.is(caller)) {
            if dismissal == Dismissal::Blocked || client.connected.through.is_none() {
                self.events.emit(Event::ClientDismissed { frontend: client.frontend, dismissal });
            }
        }
    }
}

/// The one of `callers` called `name`: by its key, else by its computer's name, which
/// several phones may share.
fn named<'a>(name: &str, callers: impl Iterator<Item = &'a Caller>) -> anyhow::Result<Caller> {
    let mut found: Vec<&Caller> = Vec::new();
    for caller in callers.filter(|caller| !name.is_empty() && (caller.key() == name || caller.computer == name)) {
        if caller.key() == name {
            return Ok(caller.clone());
        }
        if !found.iter().any(|known| known.is(caller)) {
            found.push(caller);
        }
    }
    match found[..] {
        [] => anyhow::bail!("No {name} is there"),
        [caller] => Ok(caller.clone()),
        _ => anyhow::bail!("Several are called {name}: name one by its identity"),
    }
}

/// Now, in milliseconds since 1970.
fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}
