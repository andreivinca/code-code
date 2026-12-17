//! A project a plugin of a machine makes from a form rather than from files
//! (a SQL server), as the desktop's dialog adds one there: the plugin's
//! fields, a button that tries them from that machine when the plugin can,
//! and the one that adds the project there, its settings kept on that machine.

use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use code_code_remote_client::Session;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Task, TestSupportExt as _, Window};

use super::{Ask, PhoneScreen, ui};
use crate::keyboard::{self, Field, Followed};
use crate::machine::Machine;
use crate::phone::colors::Palette;

/// What a field holds while the form shows.
enum FieldValue {
    Typed(Entity<InputState>),
    Chosen(String),
    Checked(bool),
}

/// What the last try found, or why the last try or add failed.
struct Outcome {
    ok: bool,
    message: String,
}

/// The form of a kind of project of a machine.
pub(super) struct CreateScreen {
    machine: Entity<Machine>,
    kind: String,
    form: Form,
    /// The connection the form came through, which adds the project.
    seen: Session,
    values: Vec<FieldValue>,
    /// Whether the fields the form keeps for advanced use are shown.
    show_advanced: bool,
    outcome: Option<Outcome>,
    /// The try going on.
    testing: Option<Task<()>>,
    /// The project being added.
    adding: Option<Task<()>>,
    _keyboard: Vec<Followed>,
}

impl EventEmitter<Ask> for CreateScreen {}

impl PhoneScreen for CreateScreen {}

impl CreateScreen {
    /// `form`, which makes projects of `kind` on `machine`, as `seen`, a
    /// connection to it, offered it.
    pub(super) fn new(machine: Entity<Machine>, seen: Session, kind: String, form: Form, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let values: Vec<FieldValue> = form.fields.iter().map(|field| field_value(field, window, cx)).collect();
        let keyboard = form
            .fields
            .iter()
            .zip(&values)
            .filter_map(|(field, value)| match value {
                FieldValue::Typed(input) => Some(keyboard::follow(input, keyboard_field(&field.kind), window, cx)),
                FieldValue::Chosen(_) | FieldValue::Checked(_) => None,
            })
            .collect();
        Self { machine, kind, form, seen, values, show_advanced: false, outcome: None, testing: None, adding: None, _keyboard: keyboard }
    }

    /// The values of the fields, by id: a switch's is `true` or `false`.
    fn form_values(&self, cx: &App) -> FormValues {
        self.form
            .fields
            .iter()
            .zip(&self.values)
            .map(|(field, value)| {
                let text = match value {
                    FieldValue::Typed(input) => input.read(cx).value().to_string(),
                    FieldValue::Chosen(choice) => choice.clone(),
                    FieldValue::Checked(checked) => checked.to_string(),
                };
                (field.id.clone(), text)
            })
            .collect()
    }

    /// Whether `field` is shown, for what the other fields hold now.
    fn is_shown(&self, field: &FormField, values: &FormValues) -> bool {
        (self.show_advanced || !field.advanced) && field.shown_when.as_ref().is_none_or(|(other, value)| values.get(other) == Some(value))
    }

    fn set(&mut self, ix: usize, value: FieldValue, cx: &mut Context<Self>) {
        self.values[ix] = value;
        cx.notify();
    }

    /// Try the values typed from the machine, unless a try or an add is going on.
    fn test(&mut self, cx: &mut Context<Self>) {
        if self.testing.is_some() || self.adding.is_some() {
            return;
        }
        let (kind, values) = (self.kind.clone(), self.form_values(cx));
        let trying = self.machine.read(cx).with_session(move |session| async move { session.test_form(kind, values).await });
        self.outcome = None;
        self.testing = Some(cx.spawn(async move |this, cx| {
            let tried = trying.await;
            let _ = this.update(cx, |this, cx| {
                this.testing = None;
                this.outcome = Some(match tried {
                    Ok(message) => Outcome { ok: true, message },
                    Err(err) => Outcome { ok: false, message: format!("{err:#}") },
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Add the project of the values typed there, through the connection the
    /// form came through; then show it, else say why it wasn't added.
    fn add(&mut self, cx: &mut Context<Self>) {
        if self.adding.is_some() {
            return;
        }
        let (kind, values) = (self.kind.clone(), self.form_values(cx));
        let adding = self.machine.read(cx).change(&self.seen, move |session| async move { session.create_project(kind, values).await });
        self.outcome = None;
        self.adding = Some(cx.spawn(async move |this, cx| {
            let added = adding.await;
            let _ = this.update(cx, |this, cx| this.added(added, cx));
        }));
        cx.notify();
    }

    fn added(&mut self, added: anyhow::Result<RemoteProjectInfo>, cx: &mut Context<Self>) {
        self.adding = None;
        match added {
            Ok(project) => cx.emit(Ask::Created { machine: self.machine.read(cx).profile().id.clone(), project }),
            Err(err) => {
                self.outcome = Some(Outcome { ok: false, message: format!("{err:#}") });
                cx.notify();
            }
        }
    }

    /// The fields at `shown`, in order: those typed in and switched on cards,
    /// each field that chooses among values as a group of its own.
    fn fields(&self, shown: &[usize], p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = Vec::new();
        let mut card: Option<Div> = None;
        for &ix in shown {
            let field = &self.form.fields[ix];
            let first = card.is_none();
            match (&self.values[ix], &field.kind) {
                (FieldValue::Typed(input), _) => {
                    card = Some(card.unwrap_or_else(|| ui::card(p)).child(ui::field(label(field), input, first, p)));
                }
                (FieldValue::Checked(on), _) => {
                    let id = SharedString::from(format!("form-check-{}", field.id));
                    let row = ui::switch_field(id, label(field), *on, first, p, cx.listener(move |this, on: &bool, _, cx| this.set(ix, FieldValue::Checked(*on), cx)));
                    card = Some(card.unwrap_or_else(|| ui::card(p)).child(row));
                }
                (FieldValue::Chosen(chosen), FieldKind::Choice(choices) | FieldKind::Dropdown(choices)) => {
                    blocks.extend(card.take().map(IntoElement::into_any_element));
                    blocks.push(self.choices(ix, field, chosen, choices, p, cx));
                }
                (FieldValue::Chosen(_), _) => {}
            }
        }
        blocks.extend(card.map(IntoElement::into_any_element));
        blocks
    }

    /// The field at `ix`, which chooses among `choices`, `chosen` checked.
    fn choices(&self, ix: usize, field: &FormField, chosen: &str, choices: &[(String, String)], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = choices.iter().map(|(value, shown)| {
            let id = SharedString::from(format!("form-choice-{}-{value}", field.id));
            let picked = value.clone();
            ui::choice(id, shown.clone(), value == chosen, p, cx.listener(move |this, _, _, cx| this.set(ix, FieldValue::Chosen(picked.clone()), cx)))
        });
        v_flex().child(ui::group_label(label(field), p)).child(ui::group(rows, p)).into_any_element()
    }
}

/// What a field says it is for: its label, starred when it must be filled.
fn label(field: &FormField) -> String {
    match field.required {
        true => format!("{} *", field.label),
        false => field.label.clone(),
    }
}

/// The value `field` starts with.
fn field_value(field: &FormField, window: &mut Window, cx: &mut Context<CreateScreen>) -> FieldValue {
    match &field.kind {
        FieldKind::Choice(choices) | FieldKind::Dropdown(choices) => {
            let first = choices.first().map(|(value, _)| value.clone()).unwrap_or_default();
            FieldValue::Chosen(Some(field.value.clone()).filter(|value| !value.is_empty()).unwrap_or(first))
        }
        FieldKind::Checkbox => FieldValue::Checked(field.value == "true"),
        FieldKind::Text | FieldKind::Number | FieldKind::Password => {
            let masked = field.kind == FieldKind::Password;
            let (value, placeholder) = (field.value.clone(), field.placeholder.clone());
            FieldValue::Typed(cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder).default_value(value)))
        }
    }
}

/// What the keyboard offers for a field of `kind`.
fn keyboard_field(kind: &FieldKind) -> Field {
    match kind {
        FieldKind::Password => Field::Password,
        _ => Field::Line,
    }
}

impl Render for CreateScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let values = self.form_values(cx);
        let shown: Vec<usize> = (0..self.form.fields.len()).filter(|&ix| self.is_shown(&self.form.fields[ix], &values)).collect();
        let (advanced, basic): (Vec<usize>, Vec<usize>) = shown.into_iter().partition(|&ix| self.form.fields[ix].advanced);
        let toggle = self.form.fields.iter().any(|field| field.advanced).then(|| {
            let label = match self.show_advanced {
                true => "Hide advanced",
                false => "Advanced",
            };
            ui::action("form-advanced", label, false, &p).on_click(cx.listener(|this, _, _, cx| {
                this.show_advanced = !this.show_advanced;
                cx.notify();
            }))
        });
        let outcome = self.outcome.as_ref().map(|outcome| {
            let (color, id) = match outcome.ok {
                true => (p.success, "form-tested"),
                false => (p.danger, "form-error"),
            };
            ui::note(outcome.message.clone(), color, &p).id(id).test_support()
        });
        let test = self.form.test.clone().map(|label| {
            let label = match self.testing {
                Some(_) => "Trying…".to_owned(),
                None => label,
            };
            ui::action("form-test", label, false, &p).disabled(self.testing.is_some() || self.adding.is_some()).on_click(cx.listener(|this, _, _, cx| this.test(cx)))
        });
        let submit = match self.adding {
            Some(_) => "Adding…".to_owned(),
            None => self.form.submit.clone(),
        };
        let add = ui::main_button("form-submit", submit).disabled(self.adding.is_some()).on_click(cx.listener(|this, _, _, cx| this.add(cx)));
        let mut body = ui::page().children(self.fields(&basic, &p, cx)).children(toggle);
        if self.show_advanced {
            body = body.children(self.fields(&advanced, &p, cx));
        }
        let body = body.children(outcome).child(ui::actions().children(test).child(add));
        ui::screen("create-form", ui::header(Some(ui::back(cx)), self.form.title.clone(), None, &p), body)
    }
}
