//! The machines the phone knows: their profiles, kept, and the connections
//! to them, kept up while the app runs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use agent_chat_ui::host::Runtime;
use anyhow::Result;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription};

use crate::chats::{Chats, SharedChats};
use crate::machine::{Dial, Machine, Pinned};
use crate::profiles::{Place, Profile, Profiles};

/// The machines the phone knows. It changes when one of them does: its
/// connection, its projects.
pub struct Fleet {
    profiles: Profiles,
    chats: SharedChats,
    dial: Arc<dyn Dial>,
    /// Where the work with the machines runs.
    runtime: Runtime,
    /// The machines connected to since the app started, by profile id.
    machines: HashMap<String, Joined>,
}

/// A machine connected to, and what follows it: the host key it trusts, and
/// its changes, which are the fleet's.
struct Joined {
    machine: Entity<Machine>,
    _pinned: Subscription,
    _changed: Subscription,
}

impl Fleet {
    /// The machines of `profiles`, reached through `dial` on `runtime`, with
    /// the `chats` of their folders.
    pub fn new(profiles: Profiles, mut chats: Chats, dial: Arc<dyn Dial>, runtime: Runtime) -> Self {
        if let Err(err) = chats.forget_unknown(|machine| profiles.machine(machine).is_some()) {
            tracing::warn!("couldn't forget the chats of the machines forgotten: {err:#}");
        }
        Self { profiles, chats: Rc::new(RefCell::new(chats)), dial, runtime, machines: HashMap::new() }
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

    /// The machines online now, in the order of the list of them.
    pub fn online<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Machine> {
        self.profiles.machines().iter().filter_map(|profile| Some(self.connected(&profile.id)?.read(cx))).filter(|machine| machine.connection().is_online())
    }

    /// Connect to every machine, as the list of them shows them all.
    pub fn connect_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.profiles.machines().iter().map(|profile| profile.id.clone()).collect();
        for id in ids {
            self.machine(&id, cx);
        }
    }

    /// Machine `id`, connecting to it the first time; `None` when no profile has the id.
    pub fn machine(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Entity<Machine>> {
        if let Some(joined) = self.machines.get(id) {
            return Some(joined.machine.clone());
        }
        let profile = self.profiles.machine(id)?.clone();
        let (dial, runtime) = (self.dial.clone(), self.runtime.clone());
        let machine = cx.new(|cx| Machine::new(profile, dial, runtime, cx));
        let pinned = cx.subscribe(&machine, |fleet, machine, Pinned(fingerprint), cx| fleet.pin(&machine, fingerprint, cx));
        let changed = cx.observe(&machine, |_, _, cx| cx.notify());
        self.machines.insert(id.to_owned(), Joined { machine: machine.clone(), _pinned: pinned, _changed: changed });
        Some(machine)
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
        let id = machine.read(cx).profile().id.clone();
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

    /// Forget machine `id`, its chats' threads too, and end its connection,
    /// the chats and watches through it with it; nothing changes on it. When
    /// the phone can't write that it forgot the machine, it keeps it, connected;
    /// its chats' threads that can't be forgotten now are at the next start.
    pub fn forget(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        self.profiles.remove(id)?;
        if let Some(joined) = self.machines.remove(id) {
            joined.machine.update(cx, |machine, cx| machine.close(cx));
        }
        agent_chat_ui::host::forget_remote(id);
        if let Err(err) = self.chats.borrow_mut().forget(id) {
            tracing::warn!("couldn't forget the chats of {id} now, they are at the next start: {err:#}");
        }
        cx.notify();
        Ok(())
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
