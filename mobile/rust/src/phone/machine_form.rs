//! Adding a machine, or changing how one is reached: its name and address, as
//! ssh takes it (`user@host`), on a card of fields as a phone's settings show them. Its password is asked the first
//! time the machine doesn't know the phone, as ssh asks it.

use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::phone::colors::Palette;
use crate::profiles::{Profile, new_id};

/// The SSH port when the form names none.
const SSH_PORT: u16 = 22;

/// The form that adds a machine, or edits one.
pub(super) struct MachineFormScreen {
    fleet: Entity<Fleet>,
    /// The machine edited, by profile id; `None` to add one.
    editing: Option<String>,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    /// Why the machine wasn't kept.
    error: Option<String>,
}

impl EventEmitter<Ask> for MachineFormScreen {}

impl PhoneScreen for MachineFormScreen {}

impl MachineFormScreen {
    /// The empty form, to add a machine.
    pub(super) fn add(fleet: Entity<Fleet>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::filled(fleet, None, window, cx)
    }

    /// The form of the machine of `profile`, to change it.
    pub(super) fn edit(fleet: Entity<Fleet>, profile: &Profile, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::filled(fleet, Some(profile), window, cx)
    }

    /// The form, filled in with `profile` when it edits that one.
    fn filled(fleet: Entity<Fleet>, profile: Option<&Profile>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str, value: Option<String>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value.unwrap_or_default()))
        };
        let name = input("Work PC", profile.map(|profile| profile.name.clone()));
        let host = input("Host name or IP address", profile.map(|profile| profile.host.clone()));
        let port = input("22", profile.map(|profile| profile.port.to_string()));
        let user = input("User name", profile.map(|profile| profile.user.clone()));
        Self { fleet, editing: profile.map(|profile| profile.id.clone()), name, host, port, user, error: None }
    }

    /// Keep the machine the form describes, or say what is missing.
    fn save(&mut self, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let (name, host, port, user) = (read(&self.name), read(&self.host), read(&self.port), read(&self.user));
        let edited = self.editing.as_deref().and_then(|id| self.fleet.read(cx).profiles().machine(id)).cloned();
        let profile = match describe(name, host, port, user, edited.as_ref()) {
            Ok(profile) => profile,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let id = profile.id.clone();
        match self.fleet.update(cx, |fleet, cx| fleet.put(profile, cx)) {
            Ok(()) if edited.is_some() => cx.emit(Ask::Back),
            Ok(()) => cx.emit(Ask::Added(id)),
            Err(err) => {
                self.error = Some(format!("Couldn't keep the machine: {err:#}"));
                cx.notify();
            }
        }
    }
}

/// The profile the form's fields describe, `edited` changed or a new one, or
/// what is wrong with them. The host key trusted stays only while the address
/// does: another address may be another machine.
fn describe(name: String, host: String, port: String, user: String, edited: Option<&Profile>) -> Result<Profile, String> {
    if host.is_empty() {
        return Err("Give the machine's address.".into());
    }
    if user.is_empty() {
        return Err("Give the user to sign in as.".into());
    }
    let port = match port.as_str() {
        "" => SSH_PORT,
        port => port.parse().map_err(|_| format!("{port} isn't a port."))?,
    };
    let name = if name.is_empty() {
        host.clone()
    } else {
        name
    };
    let id = edited.map_or_else(new_id, |profile| profile.id.clone());
    let fingerprint = edited.filter(|profile| profile.host == host && profile.port == port).and_then(|profile| profile.fingerprint.clone());
    Ok(Profile { id, name, host, port, user, fingerprint })
}

impl Render for MachineFormScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let machine = ui::card(&p).child(ui::field("Name", &self.name, true, &p)).child(ui::field("Host", &self.host, false, &p)).child(ui::field("Port", &self.port, false, &p));
        let account = ui::card(&p).child(ui::field("User", &self.user, true, &p));
        let (title, id, label) = match self.editing {
            Some(_) => ("Edit machine", "save", "Save"),
            None => ("Add remote machine", "add", "Add machine"),
        };
        let save = ui::main_button(id, label).on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let body = ui::page()
            .child(div().child(machine).child(ui::footnote("The computer code-code runs on, as ssh reaches it.", &p)))
            .child(div().child(account).child(ui::footnote("The first time, the phone asks for this user's password, as ssh does, and from then on signs in by itself.", &p)))
            .children(self.error.clone().map(|error| ui::note(error, p.danger, &p)))
            .child(save);
        ui::screen("machine-form", ui::header(Some(ui::back(cx)), title, None, &p), body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn described(name: &str, host: &str, port: &str, user: &str) -> Result<Profile, String> {
        describe(name.into(), host.into(), port.into(), user.into(), None)
    }

    #[test]
    fn a_machine_needs_an_address_and_a_user() {
        assert!(described("Work PC", "", "", "me").is_err());
        assert!(described("Work PC", "workpc.lan", "", "").is_err());
        assert!(described("Work PC", "workpc.lan", "ssh", "me").is_err());
    }

    #[test]
    fn a_machine_is_named_by_its_address_and_reached_on_port_22_unless_told() {
        let profile = described("", "workpc.lan", "", "me").unwrap();
        assert_eq!((profile.name.as_str(), profile.port, profile.fingerprint), ("workpc.lan", SSH_PORT, None));
        assert_eq!(described("Work PC", "workpc.lan", "2222", "me").unwrap().port, 2222);
    }

    #[test]
    fn an_edited_machine_keeps_its_host_key_only_at_the_same_address() {
        let kept = Profile { fingerprint: Some("SHA256:abc".into()), ..described("Work PC", "workpc.lan", "", "me").unwrap() };
        let edited = |name: &str, host: &str, port: &str, user: &str| describe(name.into(), host.into(), port.into(), user.into(), Some(&kept)).unwrap();
        assert_eq!(edited("Office", "workpc.lan", "22", "you"), Profile { name: "Office".into(), user: "you".into(), ..kept.clone() });
        assert_eq!(edited("Work PC", "10.0.0.2", "22", "me"), Profile { host: "10.0.0.2".into(), fingerprint: None, ..kept.clone() });
        assert_eq!(edited("Work PC", "workpc.lan", "2222", "me").fingerprint, None);
    }
}
