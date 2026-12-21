//! Editing a plugin form in GPUI. Desktop and phone draw their own controls
//! over the same defaults, input state and conditional sections.

use std::collections::HashSet;

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, TextInputAction, Window};

/// A control's live value, in the same order as the form's fields.
pub enum FieldValue {
    Typed(Entity<InputState>),
    Chosen(String),
    Checked(bool),
}

impl FieldValue {
    fn new(field: &FormField, window: &mut Window, cx: &mut App) -> Self {
        match &field.kind {
            FieldKind::Choice(choices) | FieldKind::Dropdown(choices) if field.value.is_empty() => {
                Self::Chosen(choices.first().map(|(value, _)| value.clone()).unwrap_or_default())
            }
            FieldKind::Choice(_) | FieldKind::Dropdown(_) => Self::Chosen(field.value.clone()),
            FieldKind::Checkbox => Self::Checked(field.value == "true"),
            FieldKind::Text | FieldKind::Number | FieldKind::Password => Self::Typed(cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(field.placeholder.clone()).default_value(field.value.clone());
                match field.kind {
                    FieldKind::Password => input.masked(true).input_action(TextInputAction::Go),
                    _ => input,
                }
            })),
        }
    }

    fn text(&self, cx: &App) -> String {
        match self {
            Self::Typed(input) => input.read(cx).value().to_string(),
            Self::Chosen(choice) => choice.clone(),
            Self::Checked(checked) => checked.to_string(),
        }
    }
}

/// Indices in display order. Each view decides when to expand the advanced fields.
pub struct Sections {
    pub basic: Vec<usize>,
    pub advanced: Vec<usize>,
}

/// The form definition stays fixed for the lifetime of its controls.
pub struct FormState {
    form: Form,
    values: Vec<FieldValue>,
    /// Only these fields need to be read while laying out the form.
    controllers: Vec<usize>,
}

impl FormState {
    pub fn new<V: 'static>(form: Form, window: &mut Window, cx: &mut Context<V>) -> Self {
        let values: Vec<_> = form.fields.iter().map(|field| FieldValue::new(field, window, cx)).collect();
        let depends_on: HashSet<_> = form.fields.iter().filter_map(|field| field.shown_when.as_ref().map(|(id, _)| id)).collect();
        let mut controllers = Vec::new();
        for (index, field) in form.fields.iter().enumerate() {
            if !depends_on.contains(&field.id) {
                continue;
            }
            controllers.push(index);
            if let FieldValue::Typed(input) = &values[index] {
                cx.subscribe(input, |_, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
            }
        }
        Self { form, values, controllers }
    }

    pub fn form(&self) -> &Form {
        &self.form
    }

    pub fn value(&self, index: usize) -> &FieldValue {
        &self.values[index]
    }

    pub fn check(&mut self, index: usize, checked: bool) {
        if let FieldValue::Checked(value) = &mut self.values[index] {
            *value = checked;
        }
    }

    pub fn choose(&mut self, index: usize, choice: &str) {
        if let FieldValue::Chosen(value) = &mut self.values[index] {
            choice.clone_into(value);
        }
    }

    /// Submit every field, including values preserved while a section is closed.
    pub fn values(&self, cx: &App) -> FormValues {
        self.form.fields.iter().zip(&self.values).map(|(field, value)| (field.id.clone(), value.text(cx))).collect()
    }

    /// Avoid reading unrelated inputs, including passwords, on every render.
    pub fn sections(&self, cx: &App) -> Sections {
        let conditions = self.controllers.iter().map(|&i| (self.form.fields[i].id.clone(), self.values[i].text(cx))).collect();
        let fields = &self.form.fields;
        let (advanced, basic) = (0..fields.len()).filter(|&i| fields[i].applies(&conditions)).partition(|&i| fields[i].advanced);
        Sections { basic, advanced }
    }
}

/// The label of a field, starred when it must be filled.
pub fn label(field: &FormField) -> String {
    match field.required {
        true => format!("{} *", field.label),
        false => field.label.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn controls_and_required_validation_follow_the_same_condition(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.add_empty_window().update(|window, cx| {
            let modes = vec![("local".into(), "Local".into()), ("remote".into(), "Remote".into())];
            let form = Form {
                title: "Connection".into(),
                fields: vec![
                    FormField::new("mode", "Mode", FieldKind::Choice(modes.clone())),
                    FormField::new("password", "Password", FieldKind::Password).required().shown_when("mode", "remote"),
                    FormField::new("cache", "Cache", FieldKind::Checkbox).advanced().value("true"),
                    FormField::new("source", "Source", FieldKind::Dropdown(modes)).value("remote"),
                    FormField::new("empty", "Empty", FieldKind::Dropdown(Vec::new())),
                ],
                submit: "Add".into(),
                test: None,
            };
            let state = cx.new(|cx| FormState::new(form, window, cx));
            state.update(cx, |state, cx| {
                let initial = state.values(cx);
                assert_eq!(initial["mode"], "local");
                assert_eq!(initial["source"], "remote");
                assert_eq!(initial["empty"], "");
                assert_eq!(initial["cache"], "true");
                assert_eq!(state.sections(cx).basic, [0, 3, 4]);
                assert_eq!(state.sections(cx).advanced, [2]);
                state.form().ensure_required(&initial).unwrap();

                state.choose(0, "remote");
                state.check(2, false);
                assert_eq!(state.sections(cx).basic, [0, 1, 3, 4]);
                assert!(state.form().ensure_required(&state.values(cx)).is_err());
                let FieldValue::Typed(input) = state.value(1) else {
                    panic!("expected a password input");
                };
                assert!(input.read(cx).context_menu_capabilities().is_masked());
                input.update(cx, |input, cx| input.set_value("edited", window, cx));
                state.form().ensure_required(&state.values(cx)).unwrap();
                state.choose(0, "local");
                assert_eq!(state.values(cx)["password"], "edited");
                assert_eq!(state.values(cx)["cache"], "false");
            });
        });
    }
}
