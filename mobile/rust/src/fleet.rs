//! The machines the phone knows: their profiles, kept, and the connections
//! to them, kept up while the app runs; and, reached through those, the
//! machines that they added, connected to once the user opens them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use agent_chat_ui::active::LeadOf;
use agent_chat_ui::host::Runtime;
use anyhow::{Result, anyhow};
use code_code_core::machine_name::{HERE, added_by, added_here, is_within, joined, own_name, reached_through};
use code_code_core::plugin::remote::{CallerChange, MachineChange};
use code_code_remote_client::calls;
use code_code_remote_protocol::machines::edited;
use code_code_view_ui::network::{Listed, Network, Project};
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Task};

use crate::chats::{Chats, SharedChats};
use crate::machine::{Connection, Dial, Machine, Pinned, Removed};
use crate::profiles::{Place, Profile, Profiles};

/// The machines the phone knows. It changes when one of them does: its
/// connection, its projects.
pub struct Fleet {
    profiles: Profiles,
    chats: SharedChats,
    dial: Arc<dyn Dial>,
    /// Where the work with the machines runs.
    runtime: Runtime,
    /// The machines connected to since the app started, by id ([`Machine::id`]).
    machines: HashMap<String, Joined>,
    /// The machines reached elsewhere now ([`Self::move_added`]), by id, to connect to once
    /// the ones that added them list them so.
    moved: Vec<String>,
}

/// A machine connected to, and what follows it: the host key it trusts, and
/// its changes, which are the fleet's.
struct Joined {
    machine: Entity<Machine>,
    _pinned: Subscription,
    _removed: Subscription,
    _changed: Subscription,
}

impl Fleet {
    /// The machines of `profiles`, reached through `dial` on `runtime`, with
    /// the `chats` of their folders.
    pub fn new(profiles: Profiles, mut chats: Chats, dial: Arc<dyn Dial>, runtime: Runtime) -> Self {
        if let Err(err) = chats.forget_unknown(|machine| profiles.machine(added_here(machine)).is_some()) {
            tracing::warn!("couldn't forget the chats of the machines forgotten: {err:#}");
        }
        Self { profiles, chats: Rc::new(RefCell::new(chats)), dial, runtime, machines: HashMap::new(), moved: Vec::new() }
    }

    pub fn profiles(&self) -> &Profiles {
        &self.profiles
    }

    /// What the phone keeps of the chats of the machines' folders.
    pub fn chats(&self) -> &SharedChats {
        &self.chats
    }

    /// Machine `id`, if the phone has connected to it since the app started.
    pub fn connected(&self, id: &str) -> Option<&Entity<Machine>> {
        self.machines.get(id).map(|joined| &joined.machine)
    }

    /// The machines online now, in the order of the list of them, each followed
    /// by those reached through it.
    pub fn online<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Machine> {
        self.listed(cx).filter(|machine| machine.connection().is_online())
    }

    /// The machines the phone has connected to since the app started, online or not, in
    /// the order of the list of them, each online one followed by those reached through it.
    pub fn listed<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Machine> {
        let mut listed = Vec::new();
        for profile in self.profiles.machines() {
            self.add_listed(&profile.id, &mut listed, cx);
        }
        listed.into_iter()
    }

    /// Add machine `id` to `listed`, then those reached through it.
    fn add_listed<'a>(&'a self, id: &str, listed: &mut Vec<&'a Machine>, cx: &'a App) {
        let Some(machine) = self.connected(id).map(|machine| machine.read(cx)) else {
            return;
        };
        listed.push(machine);
        for name in machine.connection().machines() {
            self.add_listed(&joined(id, name), listed, cx);
        }
    }

    /// Every machine the phone knows by now, connected to or not, by id and name: those
    /// added on it, each followed by those it says it added.
    pub fn known(&self, cx: &App) -> Vec<(String, String)> {
        let mut known = Vec::new();
        for profile in self.profiles.machines() {
            self.add_known(profile.id.clone(), profile.name.clone(), &mut known, cx);
        }
        known
    }

    /// Add machine `id`, named `name`, to `known`, then those it says it added.
    fn add_known(&self, id: String, name: String, known: &mut Vec<(String, String)>, cx: &App) {
        let connection = self.connected(&id).map(|machine| machine.read(cx).connection());
        known.push((id.clone(), name));
        for added in connection.iter().flat_map(|connection| connection.machines()) {
            self.add_known(joined(&id, added), added.clone(), known, cx);
        }
    }

    /// The network of the phone: the machines it knows by now.
    pub fn network(&self, cx: &App) -> Network {
        let own = self.dial.own();
        let here = Listed { name: HERE.to_owned(), label: own.computer.clone(), connected: true, test_machine: false, callers: None, caller: Some(own), projects: Vec::new() };
        let machines = self.known(cx).into_iter().map(|(id, name)| {
            let machine = self.connected(&id).map(|machine| machine.read(cx));
            listed(id, name, machine)
        });
        Network { here, machines: machines.collect() }
    }

    /// Where the user put the circle `key` of the network's graph, when they did.
    pub fn network_place(&self, key: &str) -> Option<(f32, f32)> {
        self.profiles.network_place(key)
    }

    /// The user has circles of the network's graph at `places`, each by its key.
    pub fn keep_network_places(&mut self, places: impl IntoIterator<Item = (String, (f32, f32))>) {
        if let Err(err) = self.profiles.keep_network_places(places) {
            tracing::warn!("couldn't keep where the network's circles are: {err:#}");
        }
    }

    /// Have machine `id` do what `change` says about one that connects to it.
    pub fn change_callers(&self, id: &str, change: CallerChange, cx: &App) -> Task<Result<()>> {
        match self.connected(id) {
            Some(machine) => cx.foreground_executor().spawn(machine.read(cx).change_callers(change)),
            None => Task::ready(Err(anyhow!("the machine isn't connected"))),
        }
    }

    /// How the Lead of machine `id` looks.
    pub fn lead_of(&self, id: &str, cx: &App) -> LeadOf {
        LeadOf::of(self.connected(id).and_then(|machine| machine.read(cx).is_test_machine()) == Some(true))
    }

    /// Make machine `id` a test machine, or no longer one.
    pub fn set_test_machine(&self, id: &str, on: bool, cx: &App) -> Task<Result<()>> {
        match self.connected(id) {
            Some(machine) => cx.foreground_executor().spawn(machine.read(cx).set_test_machine(on)),
            None => Task::ready(Err(anyhow!("the machine isn't connected"))),
        }
    }

    /// Connect to every machine added on the phone, as the list of them shows them all.
    pub fn connect_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.profiles.machines().iter().map(|profile| profile.id.clone()).collect();
        for id in ids {
            self.machine(&id, cx);
        }
    }

    /// Machine `id`, connecting to it the first time, and to the machines it is
    /// reached through; `None` when no profile has the id, or the machine it is
    /// reached through says it has no such machine.
    pub fn machine(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Entity<Machine>> {
        if let Some(joined) = self.machines.get(id) {
            return Some(joined.machine.clone());
        }
        let runtime = self.runtime.clone();
        let machine = match reached_through(id) {
            Some(through) => {
                let through = self.machine(through, cx)?;
                let name = own_name(id).to_owned();
                if !may_have(&through, &name, cx) {
                    return None;
                }
                cx.new(|cx| Machine::through(through, id.to_owned(), name, runtime, cx))
            }
            None => {
                let (profile, dial) = (self.profiles.machine(id)?.clone(), self.dial.clone());
                cx.new(|cx| Machine::new(profile, dial, runtime, cx))
            }
        };
        let pinned = cx.subscribe(&machine, |fleet, machine, Pinned(fingerprint), cx| fleet.pin(&machine, fingerprint, cx));
        let removed = cx.subscribe(&machine, |fleet, machine, Removed, cx| fleet.removed_by(&machine, cx));
        let changed = cx.observe(&machine, |fleet, machine, cx| {
            fleet.drop_removed(&machine, cx);
            fleet.connect_moved(cx);
            cx.notify();
        });
        self.machines.insert(id.to_owned(), Joined { machine: machine.clone(), _pinned: pinned, _removed: removed, _changed: changed });
        Some(machine)
    }

    /// The user turns to machine `id`: connect to it, unless it is connected or being so
    /// already; `None` as [`Self::machine`] gives it.
    pub fn connect(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Entity<Machine>> {
        let machine = self.machine(id, cx)?;
        machine.update(cx, |machine, cx| {
            if matches!(machine.connection(), Connection::Disconnected) {
                machine.connect(cx);
            }
        });
        Some(machine)
    }

    /// Disconnect from machine `id`, and from those reached through it, until the user
    /// connects to it again.
    pub fn disconnect(&mut self, id: &str, cx: &mut Context<Self>) {
        for (reached, joined) in &self.machines {
            if is_within(reached, id) {
                joined.machine.update(cx, |machine, cx| machine.disconnect(cx));
            }
        }
    }

    /// Let go of the machines that were reached through `machine` and that it
    /// says it no longer has.
    fn drop_removed(&mut self, machine: &Entity<Machine>, cx: &mut Context<Self>) {
        let id = machine.read(cx).id();
        let removed: Vec<String> = self
            .machines
            .keys()
            .filter(|reached| reached_through(reached) == Some(id) && !may_have(machine, own_name(reached), cx))
            .cloned()
            .collect();
        for id in removed {
            self.let_go(&id, "it was removed from the machine that added it", cx);
        }
    }

    /// End the connection of machine `id`, for `reason`, and those of the
    /// machines reached through it.
    fn let_go(&mut self, id: &str, reason: &str, cx: &mut Context<Self>) {
        let gone: Vec<String> = self.machines.keys().filter(|reached| is_within(reached, id)).cloned().collect();
        for id in gone {
            if let Some(joined) = self.machines.remove(&id) {
                joined.machine.update(cx, |machine, cx| machine.close(reason, cx));
            }
            agent_chat_ui::host::forget_remote(&id);
        }
    }

    /// Keep `profile`, a new machine's or a changed one's, and connect to it,
    /// again for a changed one.
    pub fn put(&mut self, profile: Profile, cx: &mut Context<Self>) -> Result<()> {
        self.profiles.put(profile.clone())?;
        match self.machines.get(&profile.id) {
            Some(joined) => joined.machine.update(cx, |machine, cx| machine.set_profile(profile, cx)),
            None => {
                self.machine(&profile.id, cx);
            }
        }
        cx.notify();
        Ok(())
    }

    /// Keep `fingerprint` as `machine`'s host key, which it showed first; the
    /// connection goes on once it is kept, and stops when it can't be.
    fn pin(&mut self, machine: &Entity<Machine>, fingerprint: &str, cx: &mut Context<Self>) {
        let id = machine.read(cx).id().to_owned();
        let Some(profile) = self.profiles.machine(&id) else {
            return;
        };
        let pinned = Profile { fingerprint: Some(fingerprint.to_owned()), ..profile.clone() };
        let kept = self.profiles.put(pinned);
        machine.update(cx, |machine, cx| match kept {
            Ok(()) => machine.kept(fingerprint.to_owned()),
            Err(err) => machine.not_kept(format!("{err:#}"), cx),
        });
        cx.notify();
    }

    /// Trust `fingerprint` as machine `id`'s new host key, and connect with it.
    pub fn trust(&mut self, id: &str, fingerprint: &str, cx: &mut Context<Self>) -> Result<()> {
        let Some(profile) = self.profiles.machine(id) else {
            return Ok(());
        };
        let trusted = Profile { fingerprint: Some(fingerprint.to_owned()), ..profile.clone() };
        self.put(trusted, cx)
    }

    /// Forget machine `id` and those reached through it, their chats' threads
    /// too, and end their connections, the chats and watches through them with them; nothing changes on it. When
    /// the phone can't write that it forgot the machine, it keeps it, connected;
    /// its chats' threads that can't be forgotten now are at the next start.
    pub fn forget(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        self.profiles.remove(id)?;
        self.let_go(id, "the machine was forgotten", cx);
        self.forget_chats(id);
        cx.notify();
        Ok(())
    }

    /// `machine` removed the phone from those that connect to it: forget it, if it was
    /// added on the phone.
    fn removed_by(&mut self, machine: &Entity<Machine>, cx: &mut Context<Self>) {
        let id = machine.read(cx).id().to_owned();
        if reached_through(&id).is_none()
            && let Err(err) = self.forget(&id, cx)
        {
            tracing::warn!("couldn't forget {id}, which removed the phone: {err:#}");
        }
    }

    /// Remove machine `id`: one added on the phone is forgotten ([`Self::forget`]); one
    /// another machine added is removed from that machine, then from the phone.
    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(through) = reached_through(id) else {
            return Task::ready(self.forget(id, cx));
        };
        let removing = self.change_machines(through, MachineChange::Remove { name: own_name(id).to_owned() }, cx);
        let id = id.to_owned();
        cx.spawn(async move |fleet, cx| {
            removing.await?;
            fleet.update(cx, |fleet, cx| {
                fleet.let_go(&id, "it was removed", cx);
                fleet.forget_chats(&id);
                cx.notify();
            })
        })
    }

    /// Have the machine that added machine `id` reach it at `address` from now on, and
    /// connect to it there.
    pub fn move_added(&mut self, id: &str, address: &str, cx: &mut Context<Self>) -> Task<Result<()>> {
        let (through, was) = (added_by(id), own_name(id));
        if was == address {
            return Task::ready(Ok(()));
        }
        let (moving, moved) = (self.change_machines(through, edited(was, address, None), cx), joined(through, address));
        cx.spawn(async move |fleet, cx| {
            moving.await?;
            fleet.update(cx, |fleet, cx| {
                fleet.moved.push(moved);
                fleet.connect_moved(cx);
            })
        })
    }

    /// Connect to the machines moved that the ones that added them list by now.
    fn connect_moved(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.moved) {
            if self.machine(&id, cx).is_none() {
                self.moved.push(id);
            }
        }
    }

    /// Have machine `id` change the machines it added as `change` says.
    fn change_machines(&self, id: &str, change: MachineChange, cx: &App) -> Task<Result<()>> {
        let Some(machine) = self.connected(id).map(|machine| machine.read(cx)) else {
            return Task::ready(Err(anyhow!("the machine that added it isn't connected")));
        };
        let Some(session) = machine.session() else {
            return Task::ready(Err(anyhow!("{} isn't connected", machine.name())));
        };
        let changing = machine.change(&session, |session| async move { session.call(calls::change_machines(change)).await });
        cx.foreground_executor().spawn(changing)
    }

    /// Forget the threads of the chats of machine `id` and of those reached through it.
    fn forget_chats(&self, id: &str) {
        if let Err(err) = self.chats.borrow_mut().forget(id) {
            tracing::warn!("couldn't forget the chats of {id} now, they are at the next start: {err:#}");
        }
    }

    /// The user is at `place` now, to come back to there next time.
    pub fn visit(&mut self, place: Option<Place>) {
        if let Err(err) = self.profiles.visit(place) {
            tracing::warn!("couldn't keep where the user is: {err:#}");
        }
    }

    /// The app came back to the foreground, or the network changed: the
    /// machines not reached are tried again now.
    pub fn resume(&self, cx: &mut Context<Self>) {
        for joined in self.machines.values() {
            joined.machine.update(cx, |machine, cx| machine.resume(cx));
        }
    }
}

/// Machine `id`, which people call `name`, as the network's graph takes it, as `machine`
/// says; `None` while the phone has not connected to it.
fn listed(id: String, name: String, machine: Option<&Machine>) -> Listed {
    let connection = machine.map(Machine::connection);
    let callers = connection.and_then(Connection::callers).cloned();
    let caller = callers.as_ref().map(|callers| callers.own.clone());
    let projects = connection.map(Connection::projects).unwrap_or_default();
    let projects = projects.iter().map(|project| Project { key: format!("{id}:{}", project.path.display()), name: project.name.clone() }).collect();
    Listed { name: id, label: name, connected: connection.is_some_and(Connection::is_online), test_machine: machine.and_then(Machine::is_test_machine) == Some(true), callers, caller, projects }
}

/// Whether `machine` may have added one named `name`: it says it did, or it
/// isn't online to say.
fn may_have(machine: &Entity<Machine>, name: &str, cx: &App) -> bool {
    let connection = machine.read(cx).connection();
    !connection.is_online() || connection.machines().iter().any(|added| added == name)
}
