//! A machine not online yet: how its connection is; the password it asks for
//! while it doesn't know the phone; its host key, should it change. Once the
//! machine is online, the screen leaves for the Projects panel, where its band
//! shows its Lead and projects.

use code_code_remote_client::ssh::{Target, Untrusted};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::keyboard::{self, Field, Followed};
use crate::machine::{Connection, Machine};
use crate::phone::colors::Palette;

/// A machine's screen.
pub(super) struct MachineScreen {
    fleet: Entity<Fleet>,
    machine: Entity<Machine>,
    /// The account's password, while the machine asks for it.
    password: Entity<InputState>,
    /// Why what the user asked didn't happen.
    error: Option<String>,
    _keyboard: Followed,
}

impl EventEmitter<Ask> for MachineScreen {}

impl PhoneScreen for MachineScreen {}

impl MachineScreen {
    pub(super) fn new(fleet: Entity<Fleet>, machine: Entity<Machine>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&machine, window, |this, machine, window, cx| {
            if matches!(machine.read(cx).connection(), Connection::Connected { .. }) {
                cx.emit(Ask::Reached);
            }
            this.focus_password(window, cx);
            cx.notify();
        })
        .detach();
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.sign_in(window, cx);
            }
        })
        .detach();
        let keyboard = keyboard::follow(&password, Field::Password, window, cx);
        let screen = Self { fleet, machine, password, error: None, _keyboard: keyboard };
        screen.focus_password(window, cx);
        screen
    }

    /// Put the keyboard on the password while the machine asks for it.
    fn focus_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.machine.read(cx).connection(), Connection::PasswordNeeded { .. }) {
            self.password.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn id(&self, cx: &Context<Self>) -> String {
        self.machine.read(cx).profile().id.clone()
    }

    /// Sign in with the password typed, which the phone uses once and doesn't keep.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        self.password.update(cx, |input, cx| input.set_value("", window, cx));
        self.machine.update(cx, |machine, cx| machine.sign_in(password, cx));
    }

    /// Trust `fingerprint` as the machine's new host key.
    fn trust(&mut self, fingerprint: String, cx: &mut Context<Self>) {
        let id = self.id(cx);
        self.report(self.fleet.update(cx, |fleet, cx| fleet.trust(&id, &fingerprint, cx)), cx);
    }

    /// Forget the machine: the phone no longer reaches it, nothing changes there.
    fn forget(&mut self, cx: &mut Context<Self>) {
        let id = self.id(cx);
        match self.fleet.update(cx, |fleet, cx| fleet.forget(&id, cx)) {
            Ok(()) => cx.emit(Ask::Forgotten),
            Err(err) => self.report(Err(err), cx),
        }
    }

    /// Keep why `done` failed, to say it.
    fn report(&mut self, done: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.error = done.err().map(|err| format!("{err:#}"));
        cx.notify();
    }

    /// The screen while the machine doesn't know the phone: its user's
    /// password, once; `refused` when the last one was wrong.
    fn password_needed(&self, refused: bool, user: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let password = ui::card(p).child(ui::field("Password", &self.password, true, p));
        let said = format!("{user}'s password, as ssh asks it the first time. The phone signs in with it once, to set itself up there, and doesn't keep it.");
        let sign_in = ui::main_button("sign-in", "Sign in").on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx)));
        let mut shown = vec![div().child(password).child(ui::footnote(said, p)).into_any_element()];
        if refused {
            shown.push(ui::note("The machine refused the password.", p.danger, p).into_any_element());
        }
        shown.push(sign_in.into_any_element());
        shown
    }

    /// The screen when the machine named `name` at `target` showed another
    /// host key than the one trusted for it.
    fn untrusted(&self, untrusted: &Untrusted, name: &str, target: &Target, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let fingerprint = untrusted.fingerprint.clone();
        let said = format!("{name} ({target}) shows another host key than before. Someone may be in between: trust the new key only once you know why it changed (the machine was reinstalled, its SSH keys were made again).");
        let trust = ui::action("trust", "Trust the new key", false, p).on_click(cx.listener(move |this, _, _, cx| this.trust(fingerprint.clone(), cx)));
        vec![ui::note(said, p.danger, p).into_any_element(), ui::actions().child(trust).into_any_element()]
    }

    /// A note saying `said` in `color`, with a button to try again.
    fn retry(&self, said: String, color: gpui_kit::Hsla, p: &Palette) -> Vec<AnyElement> {
        let machine = self.machine.clone();
        let retry = ui::action("retry", "Try again", false, p).icon(IconName::RefreshCw).on_click(move |_, _, cx| machine.update(cx, |machine, cx| machine.connect(cx)));
        vec![ui::note(said, color, p).into_any_element(), ui::actions().child(retry).into_any_element()]
    }
}

impl Render for MachineScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let machine = self.machine.read(cx);
        let profile = machine.profile().clone();
        let connection = machine.connection().clone();
        let shown = match &connection {
            Connection::Connecting => vec![ui::note(format!("Connecting to {}…", profile.target()), p.muted_foreground, &p).into_any_element()],
            Connection::Connected { .. } => Vec::new(),
            Connection::Untrusted(untrusted) => self.untrusted(untrusted, &profile.name, &profile.target(), &p, cx),
            Connection::PasswordNeeded { refused } => self.password_needed(*refused, &profile.user, &p, cx),
            Connection::Incompatible(why) => self.retry(why.clone(), p.danger, &p),
            Connection::Unreachable { reason, retrying } => {
                let again = if *retrying { " Trying again…" } else { "" };
                self.retry(format!("{} isn't reachable: {reason}.{again}", profile.name), p.danger, &p)
            }
        };
        let forget = ui::header_button("forget", IconName::X, &p).tooltip("Forget this machine").on_click(cx.listener(|this, _, _, cx| this.forget(cx)));
        let header = ui::header(Some(ui::back(cx)), profile.name.clone(), Some(forget.into_any_element()), &p);
        let body = ui::page().children(shown).children(self.error.clone().map(|error| ui::note(error, p.danger, &p)));
        ui::screen("machine", header, body)
    }
}
