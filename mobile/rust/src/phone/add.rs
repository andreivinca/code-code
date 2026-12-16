//! Adding a machine: how to reach it with ssh (`user@host`), on a card of
//! fields as a phone's settings show them. Its password is asked the first
//! time the machine doesn't know the phone, as ssh asks it.

use agent_chat_ui::theme::Palette;
use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::keyboard::{self, Field, Followed};
use crate::profiles::{Profile, new_id};

/// The SSH port when the form names none.
const SSH_PORT: u16 = 22;

/// The form to add a machine.
pub(super) struct AddScreen {
    fleet: Entity<Fleet>,
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    /// Why the machine wasn't added.
    error: Option<String>,
    _keyboard: [Followed; 4],
}

impl EventEmitter<Ask> for AddScreen {}

impl PhoneScreen for AddScreen {}

impl AddScreen {
    pub(super) fn new(fleet: Entity<Fleet>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let (name, host, port, user) = (input("Work PC"), input("Host name or IP address"), input("22"), input("User name"));
        let keyboard = [&name, &host, &port, &user].map(|field| keyboard::follow(field, Field::Line, window, cx));
        Self { name, host, port, user, fleet, error: None, _keyboard: keyboard }
    }

    /// Add the machine the form describes, or say what is missing.
    fn add(&mut self, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let (name, host, port, user) = (read(&self.name), read(&self.host), read(&self.port), read(&self.user));
        let profile = match describe(name, host, port, user) {
            Ok(profile) => profile,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let id = profile.id.clone();
        match self.fleet.update(cx, |fleet, cx| fleet.put(profile, cx)) {
            Ok(()) => cx.emit(Ask::Added(id)),
            Err(err) => {
                self.error = Some(format!("Couldn't keep the machine: {err:#}"));
                cx.notify();
            }
        }
    }
}

/// The profile the form's fields describe, or what is wrong with them.
fn describe(name: String, host: String, port: String, user: String) -> Result<Profile, String> {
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
    let name = if name.is_empty() { host.clone() } else { name };
    Ok(Profile { id: new_id(), name, host, port, user, fingerprint: None })
}

impl Render for AddScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let machine = ui::card(&p).child(ui::field("Name", &self.name, true, &p)).child(ui::field("Host", &self.host, false, &p)).child(ui::field("Port", &self.port, false, &p));
        let account = ui::card(&p).child(ui::field("User", &self.user, true, &p));
        let add = ui::main_button("add", "Add machine").on_click(cx.listener(|this, _, _, cx| this.add(cx)));
        let body = ui::page()
            .child(div().child(machine).child(ui::footnote("The computer code-code runs on, as ssh reaches it.", &p)))
            .child(div().child(account).child(ui::footnote("The first time, the phone asks for this user's password, as ssh does, and from then on signs in by itself.", &p)))
            .children(self.error.clone().map(|error| ui::note(error, p.danger, &p)))
            .child(add);
        ui::screen("add-machine-form", ui::header(Some(ui::back(cx)), "Add remote machine", None, &p), body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn described(name: &str, host: &str, port: &str, user: &str) -> Result<Profile, String> {
        describe(name.into(), host.into(), port.into(), user.into())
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
}
