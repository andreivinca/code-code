//! The fields of a plugin's form, as the phone shows them on a screen that does
//! something with their values (adds a project, sets up a thread's workspace):
//! typed and switched fields on cards, each field that chooses among values as a
//! group of its own, those kept for advanced use behind a button.

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use gpui_kit::component::input::InputState;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Render, SharedString, Window};

use super::ui;
use crate::keyboard::{self, Field, Followed};
use crate::phone::colors::Palette;

/// What a field holds while the form shows.
enum FieldValue {
    Typed(Entity<InputState>),
    Chosen(String),
    Checked(bool),
}

/// The fields of a form, as filled in so far.
pub(super) struct FormFields {
    form: Form,
    values: Vec<FieldValue>,
    /// Whether the fields the form keeps for advanced use are shown.
    show_advanced: bool,
    _keyboard: Vec<Followed>,
}

impl FormFields {
    /// The fields of `form`, holding the values it starts with.
    pub(super) fn new(form: Form, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        Self { form, values, show_advanced: false, _keyboard: keyboard }
    }

    /// The form the fields are of.
    pub(super) fn form(&self) -> &Form {
        &self.form
    }

    /// The values of the fields, by id: a switch's is `true` or `false`.
    pub(super) fn values(&self, cx: &App) -> FormValues {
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
fn field_value(field: &FormField, window: &mut Window, cx: &mut Context<FormFields>) -> FieldValue {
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

impl Render for FormFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let values = self.values(cx);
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
        let mut fields = ui::page_blocks().children(self.fields(&basic, &p, cx)).children(toggle);
        if self.show_advanced {
            fields = fields.children(self.fields(&advanced, &p, cx));
        }
        fields
    }
}
