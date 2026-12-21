//! The fields of a plugin's form, as the phone shows them on a screen that does
//! something with their values (adds a project, sets up a thread's workspace):
//! typed and switched fields on cards, each field that chooses among values as a
//! group of its own, those kept for advanced use behind a button.

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use code_code_form_ui::{FieldValue, FormState, label};
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, Context, Div, IntoElement, ParentElement as _, Render, SharedString, Window};

use super::ui;
use crate::phone::colors::Palette;

/// The fields of a form, as filled in so far.
pub(super) struct FormFields {
    state: FormState,
    /// Whether the fields the form keeps for advanced use are shown.
    show_advanced: bool,
}

impl FormFields {
    /// The fields of `form`, holding the values it starts with.
    pub(super) fn new(form: Form, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = FormState::new(form, window, cx);
        Self { state, show_advanced: false }
    }

    /// The form the fields are of.
    pub(super) fn form(&self) -> &Form {
        self.state.form()
    }

    /// The values of the fields, by id: a switch's is `true` or `false`.
    pub(super) fn values(&self, cx: &App) -> FormValues {
        self.state.values(cx)
    }

    /// The fields at `shown`, in order: those typed in and switched on cards,
    /// each field that chooses among values as a group of its own.
    fn fields(&self, shown: &[usize], p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut blocks = Vec::new();
        let mut card: Option<Div> = None;
        for &ix in shown {
            let field = &self.form().fields[ix];
            let first = card.is_none();
            match (self.state.value(ix), &field.kind) {
                (FieldValue::Typed(input), _) => {
                    card = Some(card.unwrap_or_else(|| ui::card(p)).child(ui::field(label(field), input, first, p)));
                }
                (FieldValue::Checked(on), _) => {
                    let id = SharedString::from(format!("form-check-{}", field.id));
                    let row = ui::switch_field(id, label(field), *on, first, p, cx.listener(move |this, on: &bool, _, cx| {
                        this.state.check(ix, *on);
                        cx.notify();
                    }));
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
            ui::choice(id, shown.clone(), value == chosen, p, cx.listener(move |this, _, _, cx| {
                this.state.choose(ix, &picked);
                cx.notify();
            }))
        });
        v_flex().child(ui::group_label(label(field), p)).child(ui::group(rows, p)).into_any_element()
    }
}

impl Render for FormFields {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let sections = self.state.sections(cx);
        let toggle = (!sections.advanced.is_empty()).then(|| {
            let label = match self.show_advanced {
                true => "Hide advanced",
                false => "Advanced",
            };
            ui::action("form-advanced", label, false, &p).on_click(cx.listener(|this, _, _, cx| {
                this.show_advanced = !this.show_advanced;
                cx.notify();
            }))
        });
        let mut fields = ui::page_blocks().children(self.fields(&sections.basic, &p, cx)).children(toggle);
        if self.show_advanced {
            fields = fields.children(self.fields(&sections.advanced, &p, cx));
        }
        fields
    }
}
