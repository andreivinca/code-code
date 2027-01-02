//! The machines the phone knows: how to reach each one and the host key
//! trusted for it, and where the user was last. Kept as JSON in the app's
//! folder; no secrets go in it (the device's key is in [`crate::secrets`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use code_code_core::machine_name::is_within;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_remote_client::ssh::Target;
use serde::{Deserialize, Serialize};

use crate::kept;

/// The file the profiles are kept in, in the app's folder.
const FILE: &str = "machines.json";

/// A machine the user added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Names it among the profiles, for good: its name may change.
    pub id: String,
    /// What the user calls it (`Work PC`).
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// The fingerprint of the host key the user trusted for it, once they have.
    pub fingerprint: Option<String>,
}

impl Profile {
    /// Where it is on the network: its host, with the port unless it is SSH's own.
    pub fn address(&self) -> String {
        match self.port {
            22 => self.host.clone(),
            port => format!("{}:{port}", self.host),
        }
    }

    /// The account SSH signs in to.
    pub fn target(&self) -> Target {
        Target { host: self.host.clone(), port: self.port, user: self.user.clone() }
    }
}

/// Where the user was, to come back to when the app starts again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    /// A machine's Lead and projects.
    Machine { machine: String },
    /// The chat of a machine's Lead, in its home folder `home`.
    Lead { machine: String, home: String },
    /// A project of a machine.
    Project { machine: String, project: RemoteProjectInfo },
}

/// What the file holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Saved {
    machines: Vec<Profile>,
    last: Option<Place>,
    /// Where the user put the circles of the network's graph, by what each stands for.
    #[serde(default)]
    network_places: BTreeMap<String, (f32, f32)>,
}

/// The profiles, as kept in the app's folder.
pub struct Profiles {
    path: PathBuf,
    saved: Saved,
}

impl Profiles {
    /// The profiles kept in the folder `dir`, none on a first start.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE);
        let saved = kept::load(&path)?;
        Ok(Self { path, saved })
    }

    pub fn machines(&self) -> &[Profile] {
        &self.saved.machines
    }

    pub fn machine(&self, id: &str) -> Option<&Profile> {
        self.saved.machines.iter().find(|profile| profile.id == id)
    }

    /// Where the user was last.
    pub fn last(&self) -> Option<&Place> {
        self.saved.last.as_ref()
    }

    /// Add a machine, or change the one with its id.
    pub fn put(&mut self, profile: Profile) -> Result<()> {
        self.change(|saved| match saved.machines.iter_mut().find(|kept| kept.id == profile.id) {
            Some(kept) => *kept = profile,
            None => saved.machines.push(profile),
        })
    }

    /// Forget machine `id`, and with it those reached through it: only how to
    /// reach them, nothing on them changes.
    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.change(|saved| {
            saved.machines.retain(|profile| profile.id != id);
            if saved.last.as_ref().is_some_and(|place| is_within(place.machine(), id)) {
                saved.last = None;
            }
        })
    }

    /// The user is at `place` now.
    pub fn visit(&mut self, place: Option<Place>) -> Result<()> {
        if self.saved.last != place {
            self.change(|saved| saved.last = place)?;
        }
        Ok(())
    }

    /// Where the user put the circle `key` of the network's graph, when they did.
    pub fn network_place(&self, key: &str) -> Option<(f32, f32)> {
        self.saved.network_places.get(key).copied()
    }

    /// The user has circles of the network's graph at `places`, each by its key.
    pub fn keep_network_places(&mut self, places: impl IntoIterator<Item = (String, (f32, f32))>) -> Result<()> {
        self.change(|saved| saved.network_places.extend(places))
    }

    /// Make `change` and write it: kept only once written, so that what the
    /// phone goes by is what it finds again after a restart.
    fn change(&mut self, change: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut saved = self.saved.clone();
        change(&mut saved);
        kept::save(&self.path, &saved)?;
        self.saved = saved;
        Ok(())
    }
}

impl Place {
    /// The machine it is on.
    pub fn machine(&self) -> &str {
        match self {
            Place::Machine { machine } | Place::Lead { machine, .. } | Place::Project { machine, .. } => machine,
        }
    }

    /// Whether it is where `other` is: a project stays the same place when what its
    /// machine says of it changes, as its branch does.
    pub fn is(&self, other: &Place) -> bool {
        match (self, other) {
            (Place::Project { machine, project }, Place::Project { machine: other_machine, project: other_project }) => machine == other_machine && project.path == other_project.path,
            _ => self == other,
        }
    }
}

/// A new profile id.
pub fn new_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the system gives no randomness");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work_pc() -> Profile {
        Profile { id: new_id(), name: "Work PC".into(), host: "workpc.lan".into(), port: 22, user: "me".into(), fingerprint: None }
    }

    /// A project of a Windows machine.
    fn api() -> RemoteProjectInfo {
        RemoteProjectInfo { name: "api".into(), path: "C:\\work\\api\\api.sln".into(), dir: "C:\\work\\api".into(), kind: "dotnet".into(), detail: "main".into(), tests_of: None }
    }

    #[test]
    fn profiles_come_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load(dir.path()).unwrap();
        let profile = Profile { fingerprint: Some("SHA256:abc".into()), ..work_pc() };
        profiles.put(profile.clone()).unwrap();
        profiles.visit(Some(Place::Project { machine: profile.id.clone(), project: api() })).unwrap();

        let again = Profiles::load(dir.path()).unwrap();
        assert_eq!(again.machine(&profile.id).and_then(|kept| kept.fingerprint.as_deref()), Some("SHA256:abc"));
        assert_eq!(again.last(), Some(&Place::Project { machine: profile.id, project: api() }));
    }

    #[test]
    fn forgetting_a_machine_forgets_being_there() {
        let dir = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load(dir.path()).unwrap();
        let profile = work_pc();
        profiles.put(profile.clone()).unwrap();
        profiles.visit(Some(Place::Machine { machine: profile.id.clone() })).unwrap();
        profiles.remove(&profile.id).unwrap();
        assert!(profiles.machines().is_empty());
        assert_eq!(profiles.last(), None);
    }

    #[test]
    fn a_project_is_the_same_place_on_another_branch() {
        let on = |machine: &str, project: RemoteProjectInfo| Place::Project { machine: machine.to_owned(), project };
        let main = on("pc", api());
        assert!(main.is(&on("pc", RemoteProjectInfo { detail: "feature".into(), ..api() })));
        assert!(!main.is(&on("laptop", api())));
        assert!(!main.is(&on("pc", RemoteProjectInfo { path: "C:\\work\\api".into(), ..api() })));
        assert!(!main.is(&Place::Lead { machine: "pc".into(), home: "C:\\work\\api".into() }));
    }

    /// A host key that can't be written isn't kept: the phone doesn't go by
    /// a key it won't find after a restart.
    #[cfg(unix)]
    #[test]
    fn a_change_that_cannot_be_written_is_not_kept() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load(dir.path()).unwrap();
        let profile = work_pc();
        profiles.put(profile.clone()).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let pinned = profiles.put(Profile { fingerprint: Some("SHA256:abc".into()), ..profile.clone() });
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(pinned.is_err());
        assert_eq!(profiles.machine(&profile.id), Some(&profile));
    }

    #[test]
    fn a_damaged_file_is_not_taken_for_a_first_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "{ not json").unwrap();
        assert!(Profiles::load(dir.path()).is_err());
    }
}
