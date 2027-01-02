//! The dialog that adds a project a plugin makes from a form rather than from files (a
//! SQL server): the plugin's fields, a button that tries what was typed when the plugin
//! can, and the one that adds the project.

use std::rc::Rc;

use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues, PluginFuture};
use code_code_form_ui::{FieldValue, FormState, label};
use code_code_touch_kit::RoomyDropdownMenu as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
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

/// The answer of the last try, or of the last add that failed.
struct Outcome {
    ok: bool,
    message: String,
}

pub struct FormDialog {
    state: FormState,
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
        let state = FormState::new(form, window, cx);
        Self { state, test, testing: false, submitting: false, show_advanced: false, outcome: None, focus: cx.focus_handle() }
    }

    /// Give the keyboard to the first field typed in.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.state.sections(cx).basic.iter().find_map(|&i| match self.state.value(i) {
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

    /// Ask for the project of the values typed, unless asked already and not answered yet.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        self.submitting = true;
        self.outcome = None;
        cx.emit(FormEvent::Submit(self.state.values(cx)));
        cx.notify();
    }

    fn run_test(&mut self, cx: &mut Context<Self>) {
        let work = (self.test)(&self.state.values(cx));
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
        let label = label(field);
        if let FieldValue::Checked(checked) = self.state.value(index) {
            let checkbox = Checkbox::new(("form-check", index)).checked(*checked).label(label).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.state.check(index, *checked);
                cx.notify();
            }));
            return div().text_sm().child(checkbox);
        }
        let control = match (self.state.value(index), &field.kind) {
            (FieldValue::Typed(input), _) => Input::new(input).small().into_any_element(),
            (FieldValue::Chosen(chosen), FieldKind::Choice(choices)) => h_flex()
                .gap_1()
                .flex_wrap()
                .children(choices.iter().enumerate().map(|(choice_ix, (value, label))| {
                    let value = value.clone();
                    Button::new(SharedString::from(format!("form-choice-{index}-{choice_ix}")))
                        .label(label.clone())
                        .small()
                        .selected(*chosen == value)
                        .when(*chosen == value, |button| button.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.choose(index, &value);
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
        buttons::filled_button(Button::new(("form-dropdown", index)), cx).label(label).small().w_full().dropdown_caret(true).roomy_dropdown_menu(move |menu, _, _| {
            choices.iter().fold(menu, |menu, (value, label)| {
                let (dialog, value) = (dialog.clone(), value.clone());
                menu.item(PopupMenuItem::new(label.clone()).checked(*value == chosen).on_click(move |_, _, cx| {
                    let _ = dialog.update(cx, |this, cx| {
                        this.state.choose(index, &value);
                        cx.notify();
                    });
                }))
            })
        })
    }

    /// The button that shows or hides the advanced fields, when the form has some.
    fn render_advanced_toggle(&self, cx: &mut Context<Self>) -> Button {
        let icon = match self.show_advanced {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        buttons::ghost_button(Button::new("form-advanced"), cx).icon(icon).label("Advanced").small().on_click(cx.listener(|this, _, _, cx| {
            this.show_advanced = !this.show_advanced;
            cx.notify();
        }))
    }
}

impl Render for FormDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = self.state.sections(cx);
        let mut render = |index: usize| self.render_field(index, &self.state.form().fields[index], cx);
        let basic: Vec<_> = sections.basic.into_iter().map(&mut render).collect();
        let has_advanced = !sections.advanced.is_empty();
        let advanced: Vec<_> = match self.show_advanced {
            true => sections.advanced.into_iter().map(render).collect(),
            false => Vec::new(),
        };
        let advanced_toggle = has_advanced.then(|| self.render_advanced_toggle(cx));
        let outcome = self.outcome.as_ref().map(|outcome| {
            let color = match outcome.ok {
                true => theme::ADDED,
                false => theme::ERROR,
            };
            div().text_sm().text_color(rgb(color)).child(outcome.message.clone())
        });
        let test_label = self.state.form().test.clone();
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
            .child(div().text_lg().child(self.state.form().title.clone()))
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
                            .label(self.state.form().submit.clone())
                            .disabled(self.submitting)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
