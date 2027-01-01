//! Changing where a machine that another one added is reached: its address, as ssh takes
//! it there. The machine that added it keeps it, so that one makes the change.

use code_code_core::machine_name::{added_by, own_name};
use gpui_kit::component::input::{InputState, Position};
use gpui_kit::{AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render, Window, div};

use super::{Ask, PhoneScreen, ui};
use crate::fleet::Fleet;
use crate::phone::colors::Palette;

/// The form that edits a machine another one added.
pub(super) struct AddedMachineFormScreen {
    fleet: Entity<Fleet>,
    /// The machine edited, by its id.
    id: String,
    /// The name of the machine that added it.
    added_by: String,
    address: Entity<InputState>,
    /// Whether the machine that added it was asked for the change, and has not answered.
    saving: bool,
    /// Why the change wasn't made.
    error: Option<String>,
}

impl EventEmitter<Ask> for AddedMachineFormScreen {}

impl PhoneScreen for AddedMachineFormScreen {}

impl AddedMachineFormScreen {
    /// The form of machine `id`.
    pub(super) fn new(fleet: Entity<Fleet>, id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let adding = fleet.read(cx).connected(added_by(&id)).map(|machine| machine.read(cx).name().to_owned());
        let added_by = adding.unwrap_or_else(|| "The machine that added it".to_owned());
        let address = own_name(&id).to_owned();
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("user@host").default_value(address));
        address.update(cx, |input, cx| {
            let end = input.value().encode_utf16().count() as u32;
            input.set_cursor_position(Position::new(0, end), window, cx);
            input.focus(window, cx);
        });
        Self { fleet, id, added_by, address, saving: false, error: None }
    }

    /// Have the machine that added it reach it at the address typed, and leave once it does.
    fn save(&mut self, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        if address.is_empty() {
            self.error = Some("Give the machine's address.".into());
            cx.notify();
            return;
        }
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let moving = self.fleet.update(cx, |fleet, cx| fleet.move_added(&self.id, &address, cx));
        cx.spawn(async move |this, cx| {
            let moved = moving.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match moved {
                    Ok(()) => cx.emit(Ask::Back),
                    Err(err) => this.error = Some(format!("{} didn't change it: {err:#}", this.added_by)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AddedMachineFormScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let address = ui::card(&p).child(ui::field("Address", &self.address, true, &p));
        let label = match self.saving {
            true => "Saving…",
            false => "Save",
        };
        let save = ui::main_button("save", label).on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let body = ui::page()
            .child(div().child(address).child(ui::footnote(format!("Where {} reaches it with ssh: a host name, user@host or a Host of its ssh config.", self.added_by), &p)))
            .children(self.error.clone().map(|error| ui::note(error, p.danger, &p)))
            .child(save);
        ui::screen("machine-form", ui::header(Some(ui::back(cx)), "Edit machine", None, &p), body)
    }
}
