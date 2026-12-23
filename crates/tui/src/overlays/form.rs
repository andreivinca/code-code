//! The form a plugin asks for values with (a SQL server's address), over the window: its
//! fields, a button that tries what was typed when the plugin can, and the one that uses it.
//! What shows and what is answered is as in the desktop's (`code-code-form-ui`).

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use code_code_core::plugin::view::{self, FieldKind, FormField, FormValues, PluginFuture};
use code_code_tui_kit::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::app::{Action, App};
use crate::ui::{ListState, Painter, TextField, text};

const MAX_WIDTH: u16 = 66;

/// Tries the values, answering what was found.
type Test = Rc<dyn Fn(&App, &FormValues) -> PluginFuture<String>>;

/// Uses the values; whoever does tells the form with this number how it went
/// ([`App::finish_form`]).
type Submit = Rc<dyn Fn(&mut App, FormValues, u64)>;

/// What of the form the keyboard can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// The field at this index of the form.
    Field(usize),
    /// What shows or hides the advanced fields.
    Advanced,
    Test,
    Cancel,
    Submit,
}

enum Value {
    Typed(TextField),
    Chosen(String),
    Checked(bool),
}

impl Value {
    fn of(field: &FormField) -> Self {
        match &field.kind {
            FieldKind::Choice(choices) | FieldKind::Dropdown(choices) if field.value.is_empty() => {
                Self::Chosen(choices.first().map(|(value, _)| value.clone()).unwrap_or_default())
            }
            FieldKind::Choice(_) | FieldKind::Dropdown(_) => Self::Chosen(field.value.clone()),
            FieldKind::Checkbox => Self::Checked(field.value == "true"),
            FieldKind::Text | FieldKind::Number | FieldKind::Password => {
                let mut typed = TextField::new(field.placeholder.clone()).hiding(field.kind == FieldKind::Password);
                typed.set(field.value.clone());
                Self::Typed(typed)
            }
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Typed(field) => field.text().to_string(),
            Self::Chosen(choice) => choice.clone(),
            Self::Checked(checked) => checked.to_string(),
        }
    }
}

/// What the form waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Test,
    Submit,
}

/// How the last try, or a submission that failed, ended.
struct Outcome {
    ok: bool,
    message: String,
}

/// A line of the form.
#[derive(Clone, Copy)]
enum Line {
    Label(usize),
    Control(Control),
    /// The choice at the second index of the dropdown at the first, whose list is open.
    Option(usize, usize),
    Free,
}

pub struct Form {
    form: view::Form,
    /// In the order of the form's fields.
    values: Vec<Value>,
    test: Option<Test>,
    submit: Submit,
    /// Tells it from the forms opened before it.
    serial: u64,
    show_advanced: bool,
    /// What has the keyboard.
    at: Control,
    /// Whether the list of the dropdown that has the keyboard is open.
    is_listing: bool,
    waiting: Option<Waiting>,
    outcome: Option<Outcome>,
    lines: ListState,
    /// What is done when the user closes it without submitting.
    pub given_up: Option<Action>,
}

impl Form {
    pub fn new(form: view::Form, submit: impl Fn(&mut App, FormValues, u64) + 'static) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let values = form.fields.iter().map(Value::of).collect();
        let mut form = Self {
            form,
            values,
            test: None,
            submit: Rc::new(submit),
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            show_advanced: false,
            at: Control::Submit,
            is_listing: false,
            waiting: None,
            outcome: None,
            lines: ListState::default(),
            given_up: None,
        };
        let controls = form.controls();
        let typed = controls.iter().find(|control| form.typed_in(**control).is_some());
        form.at = typed.or(controls.first()).copied().unwrap_or(Control::Submit);
        form
    }

    /// It, its values tried by `test` when the plugin's form has a button for it.
    pub fn tried_by(self, test: impl Fn(&App, &FormValues) -> PluginFuture<String> + 'static) -> Self {
        let test: Option<Test> = self.form.test.is_some().then(|| Rc::new(test) as Test);
        Self { test, ..self }
    }

    /// It, doing `action` when the user closes it without submitting.
    pub fn or_else(self, action: Action) -> Self {
        Self { given_up: Some(action), ..self }
    }

    /// The values of every field, those that do not show too.
    fn values(&self) -> FormValues {
        self.form.fields.iter().zip(&self.values).map(|(field, value)| (field.id.clone(), value.text())).collect()
    }

    /// The fields that show, the advanced ones apart.
    fn sections(&self) -> (Vec<usize>, Vec<usize>) {
        let values = self.values();
        let fields = &self.form.fields;
        (0..fields.len()).filter(|&ix| fields[ix].applies(&values)).partition(|&ix| !fields[ix].advanced)
    }

    /// The lines of the fields that show, with free ones between them when `spaced`.
    fn lines(&self, spaced: bool) -> Vec<Line> {
        let (basic, advanced) = self.sections();
        let mut lines = Vec::new();
        for ix in basic {
            self.add_field(ix, spaced, &mut lines);
        }
        if !advanced.is_empty() {
            lines.push(Line::Control(Control::Advanced));
            if self.show_advanced {
                for ix in advanced {
                    self.add_field(ix, spaced, &mut lines);
                }
            }
        }
        lines.pop_if(|line| matches!(line, Line::Free));
        lines
    }

    fn add_field(&self, ix: usize, spaced: bool, lines: &mut Vec<Line>) {
        let field = &self.form.fields[ix];
        if field.kind != FieldKind::Checkbox {
            lines.push(Line::Label(ix));
        }
        lines.push(Line::Control(Control::Field(ix)));
        if let FieldKind::Dropdown(choices) = &field.kind
            && self.is_listing
            && self.at == Control::Field(ix)
        {
            lines.extend((0..choices.len()).map(|choice| Line::Option(ix, choice)));
        }
        if spaced {
            lines.push(Line::Free);
        }
    }

    /// What the keyboard goes through, in order.
    fn controls(&self) -> Vec<Control> {
        let fields = self.lines(false).into_iter().filter_map(|line| match line {
            Line::Control(control) => Some(control),
            _ => None,
        });
        fields.chain(self.test.is_some().then_some(Control::Test)).chain([Control::Submit, Control::Cancel]).collect()
    }

    fn typed_in(&self, control: Control) -> Option<&TextField> {
        match control {
            Control::Field(ix) => match &self.values[ix] {
                Value::Typed(field) => Some(field),
                _ => None,
            },
            _ => None,
        }
    }

    /// The field typed in now.
    fn typed_now(&mut self) -> Option<&mut TextField> {
        match self.at {
            Control::Field(ix) => match &mut self.values[ix] {
                Value::Typed(field) => Some(field),
                _ => None,
            },
            _ => None,
        }
    }

    /// The choices of the field that has the keyboard, when it has some.
    fn choices_now(&self) -> Option<(usize, &[(String, String)])> {
        let Control::Field(ix) = self.at else {
            return None;
        };
        match &self.form.fields[ix].kind {
            FieldKind::Choice(choices) | FieldKind::Dropdown(choices) => Some((ix, choices)),
            _ => None,
        }
    }

    /// Give the keyboard to the control `by` further, going around.
    fn move_by(&mut self, by: isize) {
        let controls = self.controls();
        let at = controls.iter().position(|control| *control == self.at).unwrap_or_default();
        self.go_to(controls[(at as isize + by).rem_euclid(controls.len() as isize) as usize]);
    }

    fn go_to(&mut self, control: Control) {
        self.at = control;
        self.is_listing = false;
        self.reveal();
    }

    /// Have what has the keyboard show.
    fn reveal(&mut self) {
        let at = self.at;
        let chosen = self.choices_now().filter(|_| self.is_listing).and_then(|(ix, choices)| {
            let chosen = self.values[ix].text();
            choices.iter().position(|(value, _)| *value == chosen)
        });
        let line = self.lines(false).iter().position(|line| match (line, chosen) {
            (Line::Option(_, choice), Some(chosen)) => *choice == chosen,
            (Line::Control(control), None) => *control == at,
            _ => false,
        });
        if let Some(line) = line {
            self.lines.select(line);
        }
    }

    /// Pick the choice `by` further of the field that has the keyboard.
    fn step_choice(&mut self, by: isize) {
        let Some((ix, choices)) = self.choices_now() else {
            return;
        };
        let chosen = self.values[ix].text();
        let at = choices.iter().position(|(value, _)| *value == chosen).unwrap_or_default();
        let next = at.saturating_add_signed(by).min(choices.len().saturating_sub(1));
        self.set_choice(ix, next);
        self.reveal();
    }

    /// Pick the choice at `choice` of the field `ix`, which gets the keyboard.
    pub fn choose(&mut self, ix: usize, choice: usize) {
        self.go_to(Control::Field(ix));
        self.set_choice(ix, choice);
    }

    fn set_choice(&mut self, ix: usize, choice: usize) {
        if let FieldKind::Choice(choices) | FieldKind::Dropdown(choices) = &self.form.fields[ix].kind
            && let Some((value, _)) = choices.get(choice)
        {
            self.values[ix] = Value::Chosen(value.clone());
        }
    }

    pub fn paste(&mut self, pasted: &str) {
        if let Some(field) = self.typed_now() {
            field.insert(pasted);
        }
    }

    pub fn scroll(&mut self, rows: isize) {
        self.lines.scroll(rows);
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            KeyCode::Esc if self.is_listing => self.is_listing = false,
            KeyCode::Esc => return Some(Action::Dismiss),
            KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => return Some(Action::Dismiss),
            KeyCode::Up if self.is_listing => self.step_choice(-1),
            KeyCode::Down if self.is_listing => self.step_choice(1),
            KeyCode::Tab | KeyCode::Down => self.move_by(1),
            KeyCode::BackTab | KeyCode::Up => self.move_by(-1),
            KeyCode::Enter if self.typed_now().is_some() => return Some(Action::PressControl(Control::Submit)),
            KeyCode::Enter => return Some(Action::PressControl(self.at)),
            _ if self.typed_now().is_some() => {
                self.typed_now()?.key(key);
            }
            KeyCode::Char(' ') => return Some(Action::PressControl(self.at)),
            KeyCode::Left => self.step_choice(-1),
            KeyCode::Right => self.step_choice(1),
            _ => {}
        }
        None
    }

    /// Do what a click on `control` does within the form; [`App::press_control`] does the rest.
    fn press(&mut self, control: Control) {
        let was_listing = self.is_listing && self.at == control;
        self.go_to(control);
        match control {
            Control::Field(ix) => {
                self.is_listing = matches!(self.form.fields[ix].kind, FieldKind::Dropdown(_)) && !was_listing;
                if let Value::Checked(checked) = &mut self.values[ix] {
                    *checked = !*checked;
                }
                self.reveal();
            }
            Control::Advanced => self.show_advanced = !self.show_advanced,
            Control::Test | Control::Cancel | Control::Submit => {}
        }
    }

    pub fn draw(&mut self, painter: &mut Painter, window: Rect) {
        let width = MAX_WIDTH.min(window.width);
        let columns = usize::from(width.saturating_sub(4));
        let (says, color) = self.says();
        let says = text::wrap(&says, columns);
        let said = match says.len() as u16 {
            0 => 0,
            count => count + 1,
        };
        // The frame, the title and the buttons, with a free line after the title and before the buttons.
        let around = 6 + said;
        let room = window.height.saturating_sub(around);
        let spaced = self.lines(true).len() <= usize::from(room);
        let lines = self.lines(spaced);
        let shown = self.lines.visible(lines.len(), room);
        let height = (shown.len() as u16 + around).min(window.height);
        let area = Rect { x: window.x + (window.width - width) / 2, y: window.y + (window.height - height) / 3, width, height };
        painter.hits.add(window, Action::Dismiss);
        painter.hits.add(area, Action::Nothing);
        painter.fill(area, theme::POPOVER);
        painter.frame(area, theme::BORDER);
        let inside = Rect { x: area.x + 2, y: area.y + 1, width: area.width.saturating_sub(4), height: area.height.saturating_sub(2) };
        painter.text(inside.x, inside.y, inside.width, &self.form.title, Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
        let body = Rect { y: inside.y + 2, height: shown.len() as u16, ..inside };
        painter.scrollbar(Rect { width: body.width + 1, ..body }, shown.start, lines.len());
        for (line, y) in lines[shown].iter().zip(body.y..) {
            self.draw_line(painter, *line, Rect { y, height: 1, ..body });
        }
        for (line, y) in says.iter().zip(body.bottom() + 1..) {
            painter.text(inside.x, y, inside.width, line, color);
        }
        self.draw_buttons(painter, Rect { y: inside.bottom().saturating_sub(1), height: 1, ..inside });
    }

    /// What it says of the last try or submission, and in which color.
    fn says(&self) -> (String, Color) {
        match (&self.outcome, self.waiting) {
            (_, Some(Waiting::Submit)) => ("Working...".into(), theme::MUTED),
            (Some(outcome), _) if outcome.ok => (outcome.message.clone(), theme::RUNNING),
            (Some(outcome), _) => (outcome.message.clone(), theme::ERROR),
            (None, _) => (String::new(), theme::MUTED),
        }
    }

    fn draw_line(&self, painter: &mut Painter, line: Line, area: Rect) {
        match line {
            Line::Free => {}
            Line::Label(ix) => {
                painter.text(area.x, area.y, area.width, &label(&self.form.fields[ix]), theme::FOREGROUND);
            }
            Line::Control(Control::Field(ix)) => self.draw_field(painter, ix, area),
            Line::Control(control) => {
                let arrow = match self.show_advanced {
                    true => "▾",
                    false => "▸",
                };
                self.draw_pressed(painter, control, area, &format!("{arrow} Advanced"));
            }
            Line::Option(ix, choice) => {
                let FieldKind::Dropdown(choices) = &self.form.fields[ix].kind else {
                    return;
                };
                let (value, label) = &choices[choice];
                if *value == self.values[ix].text() {
                    painter.select_row(area);
                } else if painter.is_hovered(area) {
                    painter.tint(area, theme::ACTIVE);
                }
                painter.text(area.x + 2, area.y, area.width.saturating_sub(2), label, Style::new());
                painter.hits.add(area, Action::ChooseInForm(ix, choice));
            }
        }
    }

    fn draw_field(&self, painter: &mut Painter, ix: usize, area: Rect) {
        let control = Control::Field(ix);
        let field = &self.form.fields[ix];
        match (&self.values[ix], &field.kind) {
            (Value::Typed(typed), _) => {
                typed.draw(painter, area, self.at == control);
                painter.hits.add(area, Action::PressControl(control));
            }
            (Value::Checked(checked), _) => {
                let mark = match checked {
                    true => "[✓]",
                    false => "[ ]",
                };
                self.draw_pressed(painter, control, area, &format!("{mark} {}", label(field)));
            }
            (Value::Chosen(chosen), FieldKind::Choice(choices)) => self.draw_choices(painter, ix, chosen, choices, area),
            (Value::Chosen(chosen), FieldKind::Dropdown(choices)) => {
                painter.fill(area, theme::INPUT);
                let shown = choices.iter().find(|(value, _)| value == chosen).map_or("", |(_, label)| label.as_str());
                self.draw_pressed(painter, control, area, &format!(" {shown}"));
                painter.text_before(area.right() - 1, area.y, "▾", theme::MUTED);
            }
            (Value::Chosen(_), _) => {}
        }
    }

    /// Draw `choices` beside each other, the one `chosen` lit.
    fn draw_choices(&self, painter: &mut Painter, ix: usize, chosen: &str, choices: &[(String, String)], area: Rect) {
        let has_keyboard = self.at == Control::Field(ix);
        let mut x = area.x;
        for (choice, (value, label)) in choices.iter().enumerate() {
            let label = format!(" {label} ");
            if x + text::width(&label) as u16 > area.right() {
                return;
            }
            let style = match (value == chosen, has_keyboard) {
                (true, true) => Style::new().fg(theme::BRIGHT).bg(theme::SELECTION),
                (true, false) => Style::new().fg(theme::BRIGHT).bg(theme::STATUS),
                (false, _) => Style::new().fg(theme::MUTED).bg(theme::INPUT),
            };
            x += painter.button(x, area.y, &label, style, Action::ChooseInForm(ix, choice)) + 1;
        }
    }

    /// Draw `says` in `area`, a click anywhere in it pressing `control`.
    fn draw_pressed(&self, painter: &mut Painter, control: Control, area: Rect, says: &str) {
        painter.text(area.x, area.y, area.width, says, Style::new());
        if self.at == control {
            painter.select_row(area);
        } else if painter.is_hovered(area) {
            painter.tint(area, theme::ACTIVE);
        }
        painter.hits.add(area, Action::PressControl(control));
    }

    fn draw_buttons(&self, painter: &mut Painter, area: Rect) {
        let style = |control: Control| match (self.at == control, control) {
            (true, _) => Style::new().bg(theme::SELECTION).fg(theme::BRIGHT),
            (false, Control::Submit) => Style::new().bg(theme::STATUS).fg(theme::BRIGHT),
            (false, _) => Style::new().bg(theme::ACTIVE).fg(theme::FOREGROUND),
        };
        let mut button_before = |right: u16, label: &str, control: Control| painter.button_before(right, area.y, &format!(" {label} "), style(control), Action::PressControl(control));
        let submit = button_before(area.right(), &self.form.submit, Control::Submit);
        button_before(submit.saturating_sub(1), "Cancel", Control::Cancel);
        if let Some(label) = self.form.test.as_ref().filter(|_| self.test.is_some()) {
            let label = match self.waiting {
                Some(Waiting::Test) => "Trying...",
                _ => label,
            };
            painter.button(area.x, area.y, &format!(" {label} "), style(Control::Test), Action::PressControl(Control::Test));
        }
    }
}

/// The label of `field`, starred when it must be filled.
fn label(field: &FormField) -> String {
    match field.required {
        true => format!("{} *", field.label),
        false => field.label.clone(),
    }
}

impl App {
    /// Press `control` of the form open.
    pub fn press_control(&mut self, control: Control) {
        let Some(form) = self.form() else {
            return;
        };
        form.press(control);
        match control {
            Control::Field(_) | Control::Advanced => {}
            Control::Cancel => self.perform(Action::Dismiss),
            Control::Test => self.try_form(),
            Control::Submit => self.submit_form(),
        }
    }

    /// Try the values of the form open, unless it waits for an answer already.
    fn try_form(&mut self) {
        let Some(form) = self.form().filter(|form| form.waiting.is_none()) else {
            return;
        };
        let Some(test) = form.test.clone() else {
            return;
        };
        (form.waiting, form.outcome) = (Some(Waiting::Test), None);
        let (values, serial) = (form.values(), form.serial);
        let trying = test(self, &values);
        self.after(trying, move |app, found| {
            if let Some(form) = app.form().filter(|form| form.serial == serial) {
                form.waiting = None;
                form.outcome = Some(match found {
                    Ok(message) => Outcome { ok: true, message },
                    Err(error) => Outcome { ok: false, message: format!("{error:#}") },
                });
            }
        });
    }

    /// Use the values of the form open, unless it waits for an answer already.
    fn submit_form(&mut self) {
        let Some(form) = self.form().filter(|form| form.waiting.is_none()) else {
            return;
        };
        (form.waiting, form.outcome) = (Some(Waiting::Submit), None);
        let (submit, values, serial) = (form.submit.clone(), form.values(), form.serial);
        submit(self, values, serial);
    }

    /// Close the form numbered `serial`, if it is still open, now that its values were used;
    /// it stays open saying why when that failed.
    pub fn finish_form(&mut self, serial: u64, done: anyhow::Result<()>) {
        let Some(form) = self.form().filter(|form| form.serial == serial) else {
            return;
        };
        form.waiting = None;
        match done {
            Ok(()) => self.set_overlay(None),
            Err(error) => form.outcome = Some(Outcome { ok: false, message: format!("{error:#}") }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Hits, Target};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Position;

    fn server() -> Form {
        let engines = vec![("pg".into(), "PostgreSQL".into()), ("ms".into(), "SQL Server".into())];
        let form = view::Form {
            title: "Add SQL Server".into(),
            fields: vec![
                FormField::new("engine", "Server type", FieldKind::Dropdown(engines)),
                FormField::new("host", "Host", FieldKind::Text).required(),
                FormField::new("instance", "Instance", FieldKind::Text).shown_when("engine", "ms"),
                FormField::new("trust", "Trust it", FieldKind::Checkbox).advanced(),
            ],
            submit: "Add".into(),
            test: Some("Test".into()),
        };
        Form::new(form, |_, _, _| {}).tried_by(|_, _| Box::pin(async { Ok(String::new()) }))
    }

    fn press(form: &mut Form, codes: &[KeyCode]) -> Option<Action> {
        codes.iter().map(|code| form.key(KeyEvent::new(*code, KeyModifiers::NONE))).last().flatten()
    }

    #[test]
    fn typing_starts_in_the_first_field_of_text_and_enter_submits() {
        let mut form = server();
        assert_eq!(form.at, Control::Field(1));
        let action = press(&mut form, &[KeyCode::Char('d'), KeyCode::Char('b'), KeyCode::Enter]);
        assert_eq!(form.values()["host"], "db");
        assert!(matches!(action, Some(Action::PressControl(Control::Submit))));
    }

    #[test]
    fn a_choice_shows_the_fields_that_depend_on_it() {
        let mut form = server();
        assert!(!form.controls().contains(&Control::Field(2)));
        form.press(Control::Field(0));
        press(&mut form, &[KeyCode::Down]);
        assert_eq!(form.values()["engine"], "ms");
        assert!(form.controls().contains(&Control::Field(2)));
    }

    #[test]
    fn the_advanced_fields_show_once_asked_for() {
        let mut form = server();
        assert!(!form.controls().contains(&Control::Field(3)));
        form.press(Control::Advanced);
        form.press(Control::Field(3));
        assert_eq!(form.values()["trust"], "true");
    }

    #[test]
    fn it_is_drawn_in_a_window_of_any_height() {
        for height in 0..24 {
            let window = Rect::new(0, 0, 80, height);
            let mut buffer = Buffer::empty(window);
            let mut hits = Hits::default();
            let mut form = server();
            form.press(Control::Advanced);
            form.draw(&mut Painter { buffer: &mut buffer, hits: &mut hits, pointer: Position::new(99, 99), caret: None }, window);
            let submits = hits.places(|target| matches!(target, Target::Does(Action::PressControl(Control::Submit))));
            let is_inside = submits.iter().any(|submit| window.contains(*submit));
            assert!(is_inside || height < 6, "at height {height}");
        }
    }
}
