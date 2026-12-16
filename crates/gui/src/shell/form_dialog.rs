//! The dialog that adds a project a plugin makes from a form rather than from files (a
//! SQL server): the plugin's fields, a button that tries what was typed when the plugin
//! can, and the one that adds the project.

use std::rc::Rc;

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues, PluginFuture};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;
use crate::ui::{buttons, popup};

/// What the dialog asks of the shell.
pub enum FormEvent {
    /// Add the project of these values, or change it to them.
    Submit(FormValues),
    Dismissed,
}

/// Tries the values typed, answering what was found.
pub type FormTest = Rc<dyn Fn(&FormValues) -> PluginFuture<String>>;

/// What a field holds while the dialog is open.
enum FieldValue {
    Typed(Entity<InputState>),
    Chosen(String),
    Checked(bool),
}

/// The answer of the last try, or of the last add that failed.
struct Outcome {
    ok: bool,
    message: String,
}

pub struct FormDialog {
    form: Form,
    values: Vec<FieldValue>,
    test: FormTest,
    testing: bool,
    /// Whether the values were submitted, and the answer has not come yet.
    submitting: bool,
    /// Whether the fields the form keeps for advanced use are shown.
    show_advanced: bool,
    outcome: Option<Outcome>,
    focus: FocusHandle,
}

impl EventEmitter<FormEvent> for FormDialog {}

impl FormDialog {
    pub fn new(form: Form, test: FormTest, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let values = form.fields.iter().map(|field| field_value(field, window, cx)).collect();
        Self { form, values, test, testing: false, submitting: false, show_advanced: false, outcome: None, focus: cx.focus_handle() }
    }

    /// Give the keyboard to the first field typed in.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.values.iter().find_map(|value| match value {
            FieldValue::Typed(input) => Some(input),
            FieldValue::Chosen(_) | FieldValue::Checked(_) => None,
        }) {
            Some(input) => input.update(cx, |state, cx| state.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// Say why the project could not be added.
    pub fn show_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.submitting = false;
        self.outcome = Some(Outcome { ok: false, message });
        cx.notify();
    }

    /// The values of the fields, by id: a checkbox's is `true` or `false`.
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

    /// Ask for the project of the values typed, unless asked already and not answered yet.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        self.submitting = true;
        self.outcome = None;
        cx.emit(FormEvent::Submit(self.form_values(cx)));
        cx.notify();
    }

    fn run_test(&mut self, cx: &mut Context<Self>) {
        let work = (self.test)(&self.form_values(cx));
        self.testing = true;
        self.outcome = None;
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.testing = false;
                this.outcome = Some(match result {
                    Ok(message) => Outcome { ok: true, message },
                    Err(error) => Outcome { ok: false, message: format!("{error:#}") },
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A field with its label above it; a checkbox's label beside it.
    fn render_field(&self, index: usize, field: &FormField, cx: &mut Context<Self>) -> Div {
        let label = match field.required {
            true => format!("{} *", field.label),
            false => field.label.clone(),
        };
        if let FieldValue::Checked(checked) = &self.values[index] {
            let checkbox = Checkbox::new(("form-check", index)).checked(*checked).label(label).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.values[index] = FieldValue::Checked(*checked);
                cx.notify();
            }));
            return div().text_sm().child(checkbox);
        }
        let control = match (&self.values[index], &field.kind) {
            (FieldValue::Typed(input), _) => Input::new(input).small().into_any_element(),
            (FieldValue::Chosen(chosen), FieldKind::Choice(choices)) => h_flex()
                .gap_1()
                .flex_wrap()
                .children(choices.iter().enumerate().map(|(choice_ix, (value, label))| {
                    let value = value.clone();
                    Button::new(("form-choice", index * 100 + choice_ix))
                        .label(label.clone())
                        .small()
                        .selected(*chosen == value)
                        .when(*chosen == value, |button| button.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.values[index] = FieldValue::Chosen(value.clone());
                            cx.notify();
                        }))
                }))
                .into_any_element(),
            (FieldValue::Chosen(chosen), FieldKind::Dropdown(choices)) => self.render_dropdown(index, chosen, choices, cx).into_any_element(),
            (FieldValue::Chosen(_), _) | (FieldValue::Checked(_), _) => div().into_any_element(),
        };
        v_flex().gap_1().child(div().text_sm().child(label)).child(control)
    }

    /// The button that shows the chosen of `choices` and opens the list of all of them.
    fn render_dropdown(&self, index: usize, chosen: &str, choices: &[(String, String)], cx: &mut Context<Self>) -> impl IntoElement {
        let label = choices.iter().find(|(value, _)| value == chosen).map(|(_, label)| label.clone()).unwrap_or_default();
        let (choices, chosen, dialog) = (choices.to_vec(), chosen.to_string(), cx.entity().downgrade());
        buttons::filled_button(Button::new(("form-dropdown", index)), cx).label(label).small().w_full().dropdown_caret(true).dropdown_menu(move |menu, _, _| {
            choices.iter().fold(menu, |menu, (value, label)| {
                let (dialog, value) = (dialog.clone(), value.clone());
                menu.item(PopupMenuItem::new(label.clone()).checked(*value == chosen).on_click(move |_, _, cx| {
                    let _ = dialog.update(cx, |this, cx| {
                        this.values[index] = FieldValue::Chosen(value.clone());
                        cx.notify();
                    });
                }))
            })
        })
    }

    /// The button that shows or hides the advanced fields, when the form has some.
    fn render_advanced_toggle(&self, cx: &mut Context<Self>) -> Option<Button> {
        let icon = match self.show_advanced {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        self.form.fields.iter().any(|field| field.advanced).then(|| {
            buttons::ghost_button(Button::new("form-advanced"), cx).icon(icon).label("Advanced").small().on_click(cx.listener(|this, _, _, cx| {
                this.show_advanced = !this.show_advanced;
                cx.notify();
            }))
        })
    }
}

/// The value a field starts with.
fn field_value(field: &FormField, window: &mut Window, cx: &mut Context<FormDialog>) -> FieldValue {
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

impl Render for FormDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let values = self.form_values(cx);
        let fields: Vec<(usize, FormField)> = self.form.fields.iter().cloned().enumerate().filter(|(_, field)| self.is_shown(field, &values)).collect();
        let (advanced, basic): (Vec<_>, Vec<_>) = fields.iter().partition(|(_, field)| field.advanced);
        let basic: Vec<Div> = basic.into_iter().map(|(index, field)| self.render_field(*index, field, cx)).collect();
        let advanced: Vec<Div> = advanced.into_iter().map(|(index, field)| self.render_field(*index, field, cx)).collect();
        let advanced_toggle = self.render_advanced_toggle(cx);
        let outcome = self.outcome.as_ref().map(|outcome| {
            let color = match outcome.ok {
                true => theme::ADDED,
                false => theme::ERROR,
            };
            div().text_sm().text_color(rgb(color)).child(outcome.message.clone())
        });
        let test_label = self.form.test.clone();
        let testing = self.testing;
        popup::frame("form-dialog", cx)
            .w(px(520.))
            .p_4()
            .gap_3()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(FormEvent::Dismissed);
                }
            }))
            .child(div().text_lg().child(self.form.title.clone()))
            .child(v_flex().gap_2().children(basic))
            .when_some(advanced_toggle, |el, toggle| el.child(div().child(toggle)))
            .when(!advanced.is_empty(), |el| el.child(v_flex().gap_2().children(advanced)))
            .children(outcome)
            .child(
                h_flex()
                    .gap_2()
                    .when_some(test_label, |el, label| {
                        el.child(
                            buttons::ghost_button(Button::new("form-test"), cx)
                                .label(match testing {
                                    true => "Trying...".to_string(),
                                    false => label,
                                })
                                .disabled(testing)
                                .on_click(cx.listener(|this, _, _, cx| this.run_test(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(buttons::ghost_button(Button::new("form-cancel"), cx).label("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Dismissed))))
                    .child(
                        Button::new("form-submit")
                            .primary()
                            .label(self.form.submit.clone())
                            .disabled(self.submitting)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
