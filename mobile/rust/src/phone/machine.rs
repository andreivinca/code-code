//! A machine not online yet: how its connection is; what it says while it signs
//! the phone in, with the link to approve the phone at; the password it asks
//! for while it doesn't know the phone, or what `ssh` asks on the machine that
//! added it; its host key, should it change. Once the
//! machine is online, the screen leaves for the Projects panel, where its band
//! shows its Lead and projects.

use code_code_core::events::Question;
use code_code_remote_client::ssh::Untrusted;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::h_flex;
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Styled as _, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::machine::{Connection, Machine};
use crate::phone::colors::Palette;

/// A machine's screen.
pub(super) struct MachineScreen {
    fleet: Entity<Fleet>,
    machine: Entity<Machine>,
    /// The account's password, or the answer to what `ssh` asks, while it is asked for.
    password: Entity<InputState>,
    /// Why what the user asked didn't happen.
    error: Option<String>,
    /// Whether the user sees the screen: it leaves only then, not from under
    /// the form that edits the machine.
    visible: bool,
}

impl EventEmitter<Ask> for MachineScreen {}

impl PhoneScreen for MachineScreen {
    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.machine.update(cx, |machine, cx| machine.ask_again(cx));
        }
        self.leave_once_online(cx);
        self.leave_once_gone(cx);
    }
}

impl MachineScreen {
    pub(super) fn new(fleet: Entity<Fleet>, machine: Entity<Machine>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&machine, window, |this, _, window, cx| {
            this.leave_once_online(cx);
            if this.visible {
                this.focus_password(window, cx);
            }
            cx.notify();
        })
        .detach();
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).input_action(gpui_kit::TextInputAction::Go));
        cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.sign_in(window, cx);
            }
        })
        .detach();
        let screen = Self { fleet, machine, password, error: None, visible: false };
        screen.focus_password(window, cx);
        screen
    }

    /// Leave for the Projects panel when the machine is online and the user sees the screen.
    fn leave_once_online(&self, cx: &mut Context<Self>) {
        if self.visible && self.machine.read(cx).connection().is_online() {
            cx.emit(Ask::Reached);
        }
    }

    /// Leave when the user comes back to the screen of a machine that is no longer there: the
    /// form above it had it reached elsewhere.
    fn leave_once_gone(&self, cx: &mut Context<Self>) {
        let machine = self.machine.read(cx);
        if self.visible && self.fleet.read(cx).connected(machine.id()).is_none() {
            cx.emit(Ask::Back);
        }
    }

    /// Put the keyboard on the password while it is asked for, typed hidden unless what
    /// is asked is no secret.
    fn focus_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        let secret = match self.machine.read(cx).connection() {
            Connection::PasswordNeeded { .. } => true,
            Connection::Asking { question, .. } => question.secret,
            _ => return,
        };
        self.password.update(cx, |input, cx| {
            input.set_masked(secret, window, cx);
            input.focus(window, cx);
        });
    }

    fn id(&self, cx: &Context<Self>) -> String {
        self.machine.read(cx).id().to_owned()
    }

    /// Sign in with the password typed, or answer what is asked with it: the phone uses
    /// it once and doesn't keep it.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        self.password.update(cx, |input, cx| input.set_value("", window, cx));
        self.machine.update(cx, |machine, cx| match machine.connection() {
            Connection::Asking { .. } => machine.answer(password, cx),
            _ => machine.sign_in(password, cx),
        });
    }

    /// Trust `fingerprint` as the machine's new host key.
    fn trust(&mut self, fingerprint: String, cx: &mut Context<Self>) {
        let id = self.id(cx);
        self.report(self.fleet.update(cx, |fleet, cx| fleet.trust(&id, &fingerprint, cx)), cx);
    }

    /// Remove the machine: the phone no longer reaches it, nor does the machine that added
    /// it; nothing changes there.
    fn forget(&mut self, cx: &mut Context<Self>) {
        let id = self.id(cx);
        let removing = self.fleet.update(cx, |fleet, cx| fleet.remove(&id, cx));
        cx.spawn(async move |this, cx| {
            let removed = removing.await;
            let _ = this.update(cx, |this, cx| match removed {
                Ok(()) => cx.emit(Ask::Forgotten),
                Err(err) => this.report(Err(err), cx),
            });
        })
        .detach();
    }

    /// Keep why `done` failed, to say it.
    fn report(&mut self, done: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.error = done.err().map(|err| format!("{err:#}"));
        cx.notify();
    }

    /// The screen while the phone connects to the machine at `target`: what the machine said
    /// meanwhile (`banner`), and the button to the `link` it gave to approve
    /// the phone at.
    fn connecting(&self, target: &str, banner: Option<&str>, link: Option<&str>, p: &Palette) -> Vec<AnyElement> {
        let mut shown = vec![ui::note(format!("Connecting to {target}…"), p.muted_foreground, p).into_any_element()];
        shown.extend(banner.map(|banner| ui::note(banner.to_owned(), p.foreground, p).into_any_element()));
        if let Some(link) = link.map(str::to_owned) {
            let open = ui::main_button("approve", "Open the link").on_click(move |_, _, cx| cx.open_url(&link));
            shown.push(div().child(open).child(ui::footnote("The machine waits for you to approve this phone in the browser. Come back here after that.", p)).into_any_element());
        }
        shown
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

    /// The screen while `ssh` asks `question` to reach the machine, on the one that
    /// added it, named `through`; `refused` when the last answer wasn't right.
    fn asking(&self, question: &Question, refused: bool, through: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (label, action, said) = match question.secret {
            true => ("Password", "Sign in", format!("{through} signs in with it, as ssh does there. It keeps it in memory while code-code runs there, and doesn't save it.")),
            false => ("Answer", "Answer", format!("ssh asks it on {through}.")),
        };
        let answer = ui::card(p).child(ui::field(label, &self.password, true, p));
        let mut shown = vec![ui::note(question.prompt.trim().to_owned(), p.foreground, p).into_any_element()];
        shown.push(div().child(answer).child(ui::footnote(said, p)).into_any_element());
        if refused {
            shown.push(ui::note("The machine refused the password.", p.danger, p).into_any_element());
        }
        shown.push(ui::main_button("sign-in", action).on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))).into_any_element());
        shown
    }

    /// The screen when the machine named `name` at `target` showed another
    /// host key than the one trusted for it.
    fn untrusted(&self, untrusted: &Untrusted, name: &str, target: &str, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let fingerprint = untrusted.fingerprint.clone();
        let said = format!("{name} ({target}) shows another host key than before. Someone may be in between: trust the new key only once you know why it changed (the machine was reinstalled, its SSH keys were made again).");
        let trust = ui::action("trust", "Trust the new key", false, p).on_click(cx.listener(move |this, _, _, cx| this.trust(fingerprint.clone(), cx)));
        vec![ui::note(said, p.danger, p).into_any_element(), ui::actions().child(trust).into_any_element()]
    }

    /// The buttons to edit and to forget machine `id`.
    fn actions(&self, id: String, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let forget = ui::icon_action("forget", gpui_kit_material::icons::Icon::new(IconName::X.path()), "Forget this machine", p, cx.listener(|this, _, _, cx| this.forget(cx)));
        let edit = ui::icon_action("edit", gpui_kit_material::icons::Icon::new(IconName::SquarePen.path()), "Edit this machine", p, cx.listener(move |_, _, _, cx| cx.emit(Ask::EditMachine(id.clone()))));
        h_flex().gap_2().child(edit).child(forget).into_any_element()
    }

    /// A note saying `said` in `color`, with a button, saying `action`, to connect.
    fn retry(&self, said: String, action: &'static str, color: gpui_kit::Hsla, p: &Palette) -> Vec<AnyElement> {
        let machine = self.machine.clone();
        let retry = ui::action("retry", action, false, p).icon(IconName::RefreshCw).on_click(move |_, _, cx| machine.update(cx, |machine, cx| machine.connect(cx)));
        vec![ui::note(said, color, p).into_any_element(), ui::actions().child(retry).into_any_element()]
    }
}

impl Render for MachineScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let machine = self.machine.read(cx);
        let profile = machine.profile().cloned();
        let (name, address) = (machine.name().to_owned(), machine.address(cx));
        let through = machine.added_by(cx).map(str::to_owned);
        let connection = machine.connection().clone();
        let shown = match &connection {
            Connection::Connecting { banner } => self.connecting(&profile.as_ref().map_or_else(|| format!("{name} {address}"), |_| address.clone()), banner.as_deref(), connection.approval_link(), &p),
            Connection::Asking { question, refused, .. } => self.asking(question, *refused, &through.unwrap_or_default(), &p, cx),
            Connection::Connected { .. } => Vec::new(),
            Connection::Untrusted(untrusted) => self.untrusted(untrusted, &name, &address, &p, cx),
            Connection::PasswordNeeded { refused } => self.password_needed(*refused, profile.as_ref().map_or("", |profile| &profile.user), &p, cx),
            Connection::Unreachable { reason, retrying } => {
                let again = if *retrying {
                    " Trying again…"
                } else {
                    ""
                };
                self.retry(format!("{} isn't reachable: {reason}.{again}", name), "Try again", p.danger, &p)
            }
            Connection::Disconnected => self.retry(format!("You disconnected from {name}."), "Connect", p.muted_foreground, &p),
        };
        let actions = Some(self.actions(self.id(cx), &p, cx));
        let header = ui::header(Some(ui::back(cx)), name, actions, &p);
        let body = ui::page().children(shown).children(self.error.clone().map(|error| ui::note(error, p.danger, &p)));
        ui::screen("machine", header, body)
    }
}
