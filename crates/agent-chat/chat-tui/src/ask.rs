//! What the agent waits for: whether it may use a tool, answers to its questions, or what
//! the user thinks of its plan. It shows above the composer until it is answered.

use agent_chat_model::items::relative_to;
use agent_chat_model::names::harness_name;
use code_code_tui_kit::{TextField, text, theme};
use loft_protocol::{DecisionKind, HarnessId, Question, QuestionAnswer, RequestKind, RequestReply, RuntimeRequest, ToolKind};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use serde_json::Value;

use crate::Painter;
use crate::action::Action;
use crate::transcript::{changes_of, command_of, first_line};

/// How many rows of a command or an edit show.
const BODY_ROWS: usize = 8;

/// The answers to one question so far.
struct Answer {
    question: Question,
    picked: Vec<usize>,
    other: TextField,
}

impl Answer {
    fn new(question: Question) -> Self {
        let placeholder = match question.options.is_empty() {
            true => "Type your answer…",
            false => "Something else…",
        };
        Self { picked: Vec::new(), other: TextField::new(placeholder).hiding(question.secret), question }
    }

    /// Whether the user may type an answer.
    fn takes_text(&self) -> bool {
        self.question.allow_other || self.question.options.is_empty()
    }

    fn typed(&self) -> Option<&str> {
        Some(self.other.text().trim()).filter(|typed| !typed.is_empty())
    }

    fn is_given(&self) -> bool {
        !self.picked.is_empty() || self.typed().is_some()
    }

    fn given(&self) -> Vec<String> {
        let mut picked = self.picked.clone();
        picked.sort_unstable();
        let labels = picked.into_iter().filter_map(|ix| Some(self.question.options.get(ix)?.label.clone()));
        labels.chain(self.typed().map(str::to_string)).collect()
    }
}

pub struct Ask {
    pub request: RuntimeRequest,
    answers: Vec<Answer>,
    /// The question shown.
    current: usize,
    /// The option the keyboard is on; the field after them when it is their count.
    selected: usize,
    /// What to change in the plan.
    feedback: TextField,
    /// It was answered, and waits for the host to say so.
    sent: bool,
}

/// How the user answered.
pub struct Reply {
    pub decision: DecisionKind,
    pub reply: Option<RequestReply>,
}

impl Ask {
    pub fn new(request: RuntimeRequest) -> Self {
        let answers = match request.kind {
            RequestKind::Question => request.questions().into_iter().map(Answer::new).collect(),
            _ => Vec::new(),
        };
        Self { request, answers, current: 0, selected: 0, feedback: TextField::new("Tell the agent what to change…"), sent: false }
    }

    fn is_question(&self) -> bool {
        !self.answers.is_empty()
    }

    /// How many options there are to choose from.
    fn options(&self) -> usize {
        match self.answers.get(self.current) {
            Some(answer) => answer.question.options.len(),
            None => self.request.options.len(),
        }
    }

    /// The field below the options, when there is one.
    fn field(&mut self) -> Option<&mut TextField> {
        match self.answers.get_mut(self.current) {
            Some(answer) => answer.takes_text().then_some(&mut answer.other),
            None => (self.request.kind == RequestKind::Plan).then_some(&mut self.feedback),
        }
    }

    /// Whether what is typed goes to the field.
    fn is_typing(&mut self) -> bool {
        self.selected >= self.options() && self.field().is_some()
    }

    pub fn paste(&mut self, pasted: &str) {
        self.type_answer();
        if let Some(field) = self.field() {
            field.insert(pasted);
        }
    }

    pub fn type_answer(&mut self) {
        if self.field().is_some() {
            self.selected = self.options();
        }
    }

    pub fn show_question(&mut self, ix: usize) {
        self.current = ix.min(self.answers.len().saturating_sub(1));
        self.selected = 0;
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Reply> {
        let rows = self.options() + usize::from(self.field().is_some());
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(rows.saturating_sub(1)),
            KeyCode::Enter => return self.enter(),
            KeyCode::Esc => return self.decide(DecisionKind::Deny),
            _ if self.is_typing() => {
                if let Some(field) = self.field() {
                    field.key(key);
                }
                self.drop_picks_for_typed();
            }
            KeyCode::Left if self.is_question() => self.show_question(self.current.saturating_sub(1)),
            KeyCode::Right if self.is_question() => self.show_question(self.current + 1),
            KeyCode::Char(' ') if self.is_question() => self.pick(self.selected),
            KeyCode::Char(c) if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() => {
                let ix = c.to_digit(10).and_then(|digit| (digit as usize).checked_sub(1)).filter(|ix| *ix < self.options())?;
                return self.choose(ix);
            }
            _ => {}
        }
        None
    }

    /// An answer typed takes the place of the one picked, where one may be given.
    fn drop_picks_for_typed(&mut self) {
        if let Some(answer) = self.answers.get_mut(self.current)
            && !answer.question.multi_select
            && answer.typed().is_some()
        {
            answer.picked.clear();
        }
    }

    fn enter(&mut self) -> Option<Reply> {
        if self.is_typing() {
            return match self.is_question() {
                true => self.go_on(),
                false if self.feedback.text().trim().is_empty() => None,
                false => self.decide(DecisionKind::Deny),
            };
        }
        let several = self.answers.get(self.current).is_some_and(|answer| answer.question.multi_select);
        match several && self.answers[self.current].is_given() {
            true => self.go_on(),
            false => self.choose(self.selected),
        }
    }

    /// Choose the option `ix`: a decision is given at once; a question's only answer goes on
    /// to the next question.
    pub fn choose(&mut self, ix: usize) -> Option<Reply> {
        if !self.is_question() {
            let decision = *self.request.options.get(ix)?;
            return self.decide(decision);
        }
        self.pick(ix);
        match self.answers[self.current].question.multi_select {
            true => None,
            false => self.go_on(),
        }
    }

    fn pick(&mut self, ix: usize) {
        self.selected = ix;
        let Some(answer) = self.answers.get_mut(self.current).filter(|answer| ix < answer.question.options.len()) else {
            return;
        };
        let picked = answer.picked.iter().position(|option| *option == ix);
        match picked {
            Some(at) if answer.question.multi_select => drop(answer.picked.remove(at)),
            _ if answer.question.multi_select => answer.picked.push(ix),
            _ => {
                answer.picked = vec![ix];
                answer.other.set("");
            }
        }
    }

    /// Show the next question without an answer, or send the answers when each has one.
    fn go_on(&mut self) -> Option<Reply> {
        let count = self.answers.len();
        let next = (1..=count).map(|by| (self.current + by) % count).find(|ix| !self.answers[*ix].is_given());
        match next {
            Some(next) => {
                self.show_question(next);
                None
            }
            None => self.decide(DecisionKind::AllowOnce),
        }
    }

    /// Answer with `decision`, once: with the answers given when it allows a question, and
    /// with what to change when it sends a plan back.
    pub fn decide(&mut self, decision: DecisionKind) -> Option<Reply> {
        if self.sent || !self.request.options.contains(&decision) {
            return None;
        }
        let allows_question = self.is_question() && decision == DecisionKind::AllowOnce;
        if allows_question && !self.answers.iter().all(Answer::is_given) {
            return self.go_on();
        }
        let feedback = self.feedback.text().trim();
        let reply = match self.request.kind {
            RequestKind::Question if allows_question => {
                let answers = self.answers.iter().map(|answer| QuestionAnswer { id: answer.question.id.clone(), answers: answer.given() }).collect();
                Some(RequestReply { answers, message: None })
            }
            RequestKind::Plan if decision == DecisionKind::Deny && !feedback.is_empty() => Some(RequestReply { answers: Vec::new(), message: Some(feedback.to_string()) }),
            _ => None,
        };
        self.sent = true;
        Some(Reply { decision, reply })
    }

    // Drawing.

    /// What is asked, by the agent `harness` that works in `cwd`.
    fn headline(&self, harness: &HarnessId) -> String {
        let agent = harness_name(harness);
        let command = self.tool_input().and_then(|input| command_of(ToolKind::Command, "", "", input));
        match self.request.kind {
            RequestKind::FileChangeApproval => format!("Allow {agent} to edit this file?"),
            RequestKind::Question => format!("{agent} has a question"),
            RequestKind::Plan => format!("{agent} has a plan"),
            RequestKind::ToolApproval if command.is_some() => format!("Allow {agent} to run this command?"),
            RequestKind::ToolApproval => format!("Allow {agent} to use this tool?"),
        }
    }

    fn tool_input(&self) -> Option<&Value> {
        self.request.detail.get("input")
    }

    /// What the approval is for: the command, the edit, or the tool's title.
    fn body(&self, cwd: &str, columns: usize) -> Vec<(Color, String)> {
        let wrapped = |color: Color, says: &str| -> Vec<(Color, String)> { text::wrap(says, columns).into_iter().map(|line| (color, line)).collect() };
        let title = || {
            let title = self.request.title.split_once(": ").map_or(self.request.title.as_str(), |(_, rest)| rest);
            wrapped(theme::FOREGROUND, &relative_to(&first_line(title), cwd))
        };
        let mut lines = match (self.request.kind, self.tool_input()) {
            (RequestKind::Question, _) => Vec::new(),
            // The conversation shows the plan, unless no tool call came with it.
            (RequestKind::Plan, _) if self.request.item_id.is_some() => Vec::new(),
            (RequestKind::Plan, _) => wrapped(theme::FOREGROUND, self.request.plan().unwrap_or_default()),
            (_, Some(input)) => match command_of(ToolKind::Command, "", "", input) {
                Some(command) => wrapped(theme::FOREGROUND, &command),
                None => {
                    let file = input.get("file_path").and_then(Value::as_str).map(|file| (theme::FOREGROUND, relative_to(file, cwd)));
                    let lines: Vec<_> = file.into_iter().chain(changes_of(input)).collect();
                    match lines.is_empty() {
                        true => title(),
                        false => lines,
                    }
                }
            },
            (_, None) => title(),
        };
        let more = lines.len().saturating_sub(BODY_ROWS);
        if more > 0 {
            lines.truncate(BODY_ROWS);
            lines.push((theme::MUTED, format!("… {more} more lines")));
        }
        if let Some(reason) = self.request.detail.get("decision_reason").and_then(Value::as_str) {
            lines.extend(wrapped(theme::MUTED, reason));
        }
        lines
    }

    /// The rows of what is asked, for an area `columns` wide.
    fn lines(&mut self, harness: &HarnessId, cwd: &str, columns: usize) -> Vec<AskRow> {
        let bold = Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD);
        let mut rows = vec![AskRow::says(bold, self.headline(harness))];
        rows.extend(self.body(cwd, columns).into_iter().map(|(color, line)| AskRow::says(color, line)));
        match self.answers.get(self.current) {
            Some(answer) => {
                if self.answers.len() > 1 {
                    rows.push(AskRow::Questions);
                }
                rows.extend(text::wrap(&answer.question.question, columns).into_iter().map(|line| AskRow::says(theme::FOREGROUND, line)));
                for (ix, option) in answer.question.options.iter().enumerate() {
                    let picked = answer.picked.contains(&ix);
                    let mark = match (answer.question.multi_select, picked) {
                        (true, true) => "[x] ",
                        (true, false) => "[ ] ",
                        (false, true) => "● ",
                        (false, false) => "",
                    };
                    rows.push(AskRow::Option { ix, label: format!("{mark}{}", option.label), detail: option.description.clone(), action: Action::PickOption(ix) });
                }
            }
            None => {
                for (ix, decision) in self.request.options.iter().enumerate() {
                    let label = match (self.request.kind, decision) {
                        (RequestKind::Plan, DecisionKind::AllowOnce) => "Go ahead",
                        (RequestKind::Plan, DecisionKind::AllowSession) => "Go ahead and accept edits",
                        (RequestKind::Plan, DecisionKind::Deny) => "Keep planning",
                        (_, decision) => decision.label(),
                    };
                    rows.push(AskRow::Option { ix, label: label.into(), detail: String::new(), action: Action::Decide(*decision) });
                }
            }
        }
        if self.field().is_some() {
            rows.push(AskRow::Field);
        }
        rows
    }

    /// How many rows it takes, its frame included.
    pub fn height(&mut self, harness: &HarnessId, cwd: &str, columns: u16) -> u16 {
        self.lines(harness, cwd, usize::from(columns.saturating_sub(4))).len() as u16 + 2
    }

    pub fn draw(&mut self, painter: &mut Painter, area: Rect, harness: &HarnessId, cwd: &str, has_keyboard: bool) {
        painter.fill(area, theme::POPOVER);
        let border = match has_keyboard {
            true => theme::WARNING,
            false => theme::BORDER,
        };
        painter.frame(area, border);
        let inside = Rect { x: area.x + 2, y: area.y + 1, width: area.width.saturating_sub(4), height: area.height.saturating_sub(2) };
        let rows = self.lines(harness, cwd, inside.width.into());
        // Too little room leaves out what is asked rather than the answers.
        let cut = rows.len().saturating_sub(inside.height.into());
        for (row, y) in rows.into_iter().skip(cut).zip(inside.y..inside.bottom()) {
            self.draw_row(painter, Rect { y, height: 1, ..inside }, row, has_keyboard);
        }
    }

    fn draw_row(&mut self, painter: &mut Painter, line: Rect, row: AskRow, has_keyboard: bool) {
        match row {
            AskRow::Says(style, says) => drop(painter.text(line.x, line.y, line.width, &says, style)),
            AskRow::Questions => {
                let mut x = line.x;
                for (ix, answer) in self.answers.iter().enumerate() {
                    let mark = match answer.is_given() {
                        true => "✓",
                        false => " ",
                    };
                    let label = format!("{mark}{} ", text::fit(&answer.question.header, 20));
                    let style = match ix == self.current {
                        true => Style::new().fg(theme::BRIGHT).bg(theme::ACTIVE),
                        false => Style::new().fg(theme::MUTED),
                    };
                    x += painter.button(x, line.y, &label, style, Action::ShowQuestion(ix)) + 1;
                }
            }
            AskRow::Option { ix, label, detail, action } => {
                let selected = ix == self.selected && has_keyboard;
                if selected {
                    painter.select_row(line);
                } else if painter.is_hovered(line) {
                    painter.fill(line, theme::ACTIVE);
                }
                let (mark, color) = match selected {
                    true => ("❯", theme::BRIGHT),
                    false => (" ", theme::FOREGROUND),
                };
                painter.text(line.x, line.y, 1, mark, theme::ACCENT);
                painter.text(line.x + 2, line.y, 2, &(ix + 1).to_string(), theme::MUTED);
                let used = painter.text(line.x + 4, line.y, line.width.saturating_sub(4), &label, color);
                painter.text(line.x + 6 + used, line.y, line.width.saturating_sub(6 + used), &detail, theme::MUTED);
                painter.hits.add(line, action);
            }
            AskRow::Field => {
                let typing = self.is_typing() && has_keyboard;
                painter.hits.add(line, Action::TypeAnswer);
                if let Some(field) = self.field() {
                    field.draw(painter, line, typing);
                }
            }
        }
    }
}

enum AskRow {
    Says(Style, String),
    /// The questions there are, the one shown marked.
    Questions,
    Option { ix: usize, label: String, detail: String, action: Action },
    Field,
}

impl AskRow {
    fn says(style: impl Into<Style>, says: String) -> Self {
        Self::Says(style.into(), says)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn asked(kind: &str, detail: Value) -> Ask {
        let request = json!({ "id": "r", "thread_id": "t", "kind": kind, "title": "Bash: ls", "detail": detail, "options": ["allow_once", "allow_session", "deny"], "status": "open", "opened_at_ms": 0 });
        Ask::new(serde_json::from_value(request).unwrap())
    }

    fn press(ask: &mut Ask, code: KeyCode) -> Option<Reply> {
        ask.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn an_approval_is_given_once() {
        let mut ask = asked("tool_approval", json!({ "input": { "command": "ls" } }));
        assert_eq!(press(&mut ask, KeyCode::Char('2')).unwrap().decision, DecisionKind::AllowSession);
        assert!(press(&mut ask, KeyCode::Enter).is_none());
    }

    #[test]
    fn a_plan_goes_back_with_what_to_change() {
        let mut ask = asked("plan", json!({ "plan": "Do it" }));
        ask.paste("smaller");
        let reply = press(&mut ask, KeyCode::Enter).unwrap();
        assert_eq!((reply.decision, reply.reply.unwrap().message.as_deref()), (DecisionKind::Deny, Some("smaller")));
    }

    #[test]
    fn the_answers_go_once_every_question_has_one() {
        let questions = json!([
            { "id": "a", "question": "Which?", "options": [{ "label": "One" }, { "label": "Two" }], "allow_other": true },
            { "id": "b", "question": "What else?", "options": [{ "label": "X" }, { "label": "Y" }], "multi_select": true },
        ]);
        let mut ask = asked("question", json!({ "questions": questions }));
        assert!(press(&mut ask, KeyCode::Char('2')).is_none());
        assert_eq!(ask.current, 1);
        assert!(press(&mut ask, KeyCode::Char('2')).is_none() && press(&mut ask, KeyCode::Char('1')).is_none());
        let answers = press(&mut ask, KeyCode::Enter).unwrap().reply.unwrap().answers;
        assert_eq!(answers.into_iter().map(|answer| answer.answers).collect::<Vec<_>>(), [vec!["Two"], vec!["X", "Y"]]);
    }
}
