//! The blocks of a conversation as rows of styled text.

use std::ops::Range;

use agent_chat_model::active::now_ms;
use agent_chat_model::artifacts::published;
use agent_chat_model::background::LeftRunning;
use agent_chat_model::items::{compact_count, human_duration, in_background, is_written, relative_to, summarize, tool_label};
use agent_chat_model::names::{effort_label, harness_name, pretty_model};
use agent_chat_model::outbox::{Checks, Unsent};
use agent_chat_model::reports::{completed_label, local_time_ms, time_written};
use agent_chat_model::spawned::spawned_thread_id;
use agent_chat_model::test_runs;
use agent_chat_model::threads::row_title;
use code_code_tui_kit::markdown::{self, Line, width_of};
use code_code_tui_kit::text;
use code_code_tui_kit::theme::{self, rgb};
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemBody, ItemStatus, NoticeLevel, QueuedMessage, TestRun, TestRunState, Thread, ThreadStatus, ToolKind, Turn, TurnStatus, split_cut_output};
use ratatui::style::{Color, Modifier, Style};
use serde_json::Value;

use super::MARGIN;
use super::blocks::{Block, PLAN_TOOL, QUESTION_TOOL, What, is_said, is_started_thread, is_subagent};
use crate::action::{Action, PopupOf};

const TEXT: Color = rgb(0xe4e4e4);
/// What the agent did, and thought.
const STEP: Color = rgb(0xa8a8a8);
const ADDED: Color = rgb(0x7fb77f);
const REMOVED: Color = rgb(0xd98080);
/// The background of what the user said.
const SAID: Color = rgb(0x262626);
/// The background of a line that stands for the agent's work.
const WORK: Color = rgb(0x3b3560);
/// The background of what waits for the user.
const WAITS: Color = rgb(0x7a5a10);
/// The columns a level of folds is drawn further in.
const INDENT: usize = 2;
/// How many rows of a step's output, or of a long message, show until all are asked for.
const PREVIEW: usize = 14;
/// The widest a line of text gets: longer ones are hard to follow.
const WIDEST: usize = 110;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub line: Line,
    pub background: Option<Color>,
    /// What the clicks on its columns do.
    pub actions: Vec<(Range<u16>, Action)>,
}

impl Row {
    fn new(line: Line) -> Self {
        Self { line, ..Self::default() }
    }

    fn of(style: impl Into<Style>, text: impl Into<String>) -> Self {
        Self::new(vec![(style.into(), text.into())])
    }

    fn and(mut self, style: impl Into<Style>, text: impl Into<String>) -> Self {
        self.line.push((style.into(), text.into()));
        self
    }

    /// Have all of it do `action`, besides its buttons so far.
    fn does(mut self, action: Action) -> Self {
        self.actions.insert(0, (0..u16::MAX, action));
        self
    }

    /// Add a button `label`, two columns after what it says so far.
    fn button(mut self, label: &str, color: Color, action: Action) -> Self {
        let start = width_of(&self.line) as u16 + 2;
        self.actions.push((start..start + text::width(label) as u16, action));
        self.and(Style::new(), "  ").and(Style::new().fg(color), label)
    }

    /// Cut its text at `columns`.
    fn fit(mut self, columns: usize) -> Self {
        let mut used = 0;
        for (_, part) in &mut self.line {
            *part = text::fit(part, columns.saturating_sub(used));
            used += text::width(part);
        }
        self
    }

    /// Set what it says apart on `background`, a column wider at both ends, within `columns`.
    fn chip(self, background: Color, columns: usize) -> Self {
        let mut row = self.fit(columns.saturating_sub(2)).and(Style::new(), " ").indent(1);
        for (style, _) in &mut row.line {
            *style = style.bg(background);
        }
        row
    }

    /// The checks of a message after what the row says; none for one that was not sent.
    fn checks(self, checks: Checks) -> Self {
        match checks {
            Checks::None => self,
            Checks::One => self.and(theme::MUTED, " ✓"),
            Checks::Two => self.and(theme::MUTED, " ✓✓"),
            Checks::Blue => self.and(theme::TAKEN, " ✓✓"),
        }
    }

    fn indent(mut self, columns: usize) -> Self {
        self.line.insert(0, (Style::new(), " ".repeat(columns)));
        for (range, _) in &mut self.actions {
            if range.end != u16::MAX {
                *range = range.start + columns as u16..range.end + columns as u16;
            }
        }
        self
    }

    pub fn text(&self) -> String {
        self.line.iter().map(|(_, part)| part.as_str()).collect()
    }
}

/// What the rows are made of besides the conversation.
pub struct Look<'a> {
    pub model: &'a ThreadModel,
    /// The messages the host has not confirmed.
    pub unsent: &'a [Unsent],
    /// The threads of the chat's host.
    pub threads: &'a [Thread],
    /// How many columns there are.
    pub columns: usize,
    /// Whether the part with a key is unfolded, given whether it is until the user folds it.
    pub is_open: &'a dyn Fn(&str, bool) -> bool,
}

impl Look<'_> {
    /// The rows of `block`, the blank one after it included.
    pub fn rows(&self, block: &Block) -> Vec<Row> {
        let indent = usize::from(block.depth) * INDENT + MARGIN;
        let inner = Look { columns: self.columns.saturating_sub(indent).min(WIDEST), ..*self };
        let rows = match &block.what {
            What::Item(ix) => inner.item(&self.model.items[*ix]),
            What::Run { steps, open } => vec![inner.run(&block.key, steps, *open)],
            What::Gap => vec![Row::default()],
            What::Work { turn, open } => inner.work(&block.key, &self.model.turns[*turn], *open),
            What::Working { turn } => inner.working(&self.model.turns[*turn]),
            What::Footer { turn } => inner.footer(*turn),
            What::LeftRunning => inner.left_running(),
            What::Limit => inner.limit(),
            What::Queued(ix) => inner.queued(&self.model.queue[*ix]),
            What::Unsent(ix) => inner.unsent(&self.unsent[*ix]),
        };
        rows.into_iter().map(|row| row.indent(indent)).collect()
    }

    fn item(&self, item: &Item) -> Vec<Row> {
        match &item.body {
            ItemBody::UserMessage { text, attachments, .. } => {
                let time = Row::of(theme::MUTED, time_written(item).unwrap_or_default());
                let end = match Checks::of(item, text) {
                    Some(checks) => time.checks(checks),
                    None => time,
                };
                self.said(&item.id.0, text, attachments.iter().map(|file| file.name.as_str()), end)
            }
            ItemBody::AssistantMessage { text } => self.prose(text),
            ItemBody::Reasoning { text } => self.reasoning(item, text),
            ItemBody::ToolCall { tool, input, output, .. } => match tool.as_str() {
                QUESTION_TOOL => self.question(item, input, output.as_deref()),
                PLAN_TOOL => self.plan(input),
                _ if is_subagent(item) => self.subagent(item),
                _ if is_started_thread(item) => self.started_thread(item, input, output.as_deref()),
                _ => self.step(item),
            },
            ItemBody::Notice { level, text } => {
                let color = match level {
                    NoticeLevel::Info => theme::MUTED,
                    NoticeLevel::Warning => theme::WARNING,
                };
                self.note("ℹ", text, color)
            }
            ItemBody::Error { text } => self.note("✗", text, theme::ERROR),
            ItemBody::TestRun { run } => self.test_run(run),
            ItemBody::ContextSummary { text } => self.folded(item, "≡ Context of the thread this one was forked from", text),
            ItemBody::Handoff { from_harness, to_harness, text, .. } => self.folded(item, &format!("⇄ {} handed over to {}", harness_name(from_harness), harness_name(to_harness)), text),
        }
    }

    /// What the user said in the part `id`, with the `files` attached, on a background of its
    /// own; `end` is under it.
    fn said<'f>(&self, id: &str, message: &str, files: impl Iterator<Item = &'f str>, end: Row) -> Vec<Row> {
        let columns = self.columns.saturating_sub(3);
        let text = Style::new().fg(TEXT);
        let mut lines: Vec<Row> = text::wrap(message.trim_end(), columns).into_iter().map(|line| Row::of(text, line)).collect();
        lines.extend(files.map(|file| Row::of(theme::ACCENT, format!("▣ {}", text::fit(file, columns.saturating_sub(2))))));
        self.shorten(&mut lines, id);
        lines.insert(0, Row::default());
        lines.push(end);
        let mut rows: Vec<Row> = lines
            .into_iter()
            .map(|mut row| {
                row.line.insert(0, (Style::new().fg(theme::ACCENT), "┃ ".into()));
                Row { background: Some(SAID), ..row }
            })
            .collect();
        rows.push(Row::default());
        rows
    }

    /// Leave of `rows` the first [`PREVIEW`], and a row that shows the others of the part `id`.
    fn shorten(&self, rows: &mut Vec<Row>, id: &str) {
        let key = format!("all:{id}");
        let more = rows.len().saturating_sub(PREVIEW);
        // A row for one more says no less than that row does.
        if more > 1 && !(self.is_open)(&key, false) {
            rows.truncate(PREVIEW);
            rows.push(Row::of(theme::ACCENT, format!("… {more} more lines")).does(Action::Toggle(key, false)));
        }
    }

    fn markdown(&self, source: &str, columns: usize) -> impl Iterator<Item = Row> {
        markdown::render(source, columns, Style::new().fg(TEXT)).into_iter().map(Row::new)
    }

    fn prose(&self, source: &str) -> Vec<Row> {
        let mut rows: Vec<Row> = self.markdown(source, self.columns).collect();
        rows.push(Row::default());
        rows
    }

    fn note(&self, glyph: &str, says: &str, color: Color) -> Vec<Row> {
        let lines = text::wrap(says.trim(), self.columns.saturating_sub(2));
        let glyphs = std::iter::once(glyph).chain(std::iter::repeat(" "));
        let mut rows: Vec<Row> = lines.into_iter().zip(glyphs).map(|(line, glyph)| Row::of(color, format!("{glyph} {line}"))).collect();
        rows.push(Row::default());
        rows
    }

    /// A test run: how it stands, the command, and why it did not pass.
    fn test_run(&self, run: &TestRun) -> Vec<Row> {
        let (glyph, color) = match run.progress.state {
            TestRunState::Queued | TestRunState::Running => ("◐", theme::MUTED),
            TestRunState::Passed => ("✓", theme::FOREGROUND),
            TestRunState::Failed | TestRunState::NotStarted => ("✗", theme::ERROR),
            TestRunState::Stopped | TestRunState::Interrupted => ("■", theme::WARNING),
        };
        let mut rows = self.note(glyph, &format!("{} · {}", test_runs::headline(run), test_runs::place(&run.progress)), color);
        rows.pop();
        rows.extend(self.note(" ", &run.command, theme::MUTED));
        for test in &run.failures {
            rows.pop();
            rows.extend(self.note("✗", &format!("{}\n{}", test_runs::full_name(test), test.details), theme::ERROR));
        }
        if let Some(reason) = &run.reason {
            rows.extend(self.note(" ", reason, theme::MUTED));
        }
        rows
    }

    /// `title`, with `source` under it while unfolded.
    fn folded(&self, item: &Item, title: &str, source: &str) -> Vec<Row> {
        let open = (self.is_open)(&item.id.0, false);
        let mut rows = vec![Row::of(theme::MUTED, format!("{title} {}", arrow(open))).fit(self.columns).does(Action::Toggle(item.id.0.clone(), false))];
        if open {
            rows.extend(self.markdown(source, self.columns.saturating_sub(INDENT)).map(|row| row.indent(INDENT)));
        }
        rows.push(Row::default());
        rows
    }

    fn reasoning(&self, item: &Item, thought: &str) -> Vec<Row> {
        let first = thought.lines().map(|line| line.trim_matches(['*', '#', ' '])).find(|line| !line.is_empty()).unwrap_or("Thinking…");
        let open = (self.is_open)(&item.id.0, false);
        let style = Style::new().fg(theme::MUTED).add_modifier(Modifier::ITALIC);
        let mut rows = vec![Row::of(theme::MUTED, "✱ ").and(style, first).fit(self.columns).does(Action::Toggle(item.id.0.clone(), false))];
        if open {
            rows.extend(markdown::render(thought, self.columns.saturating_sub(INDENT), style).into_iter().map(|line| Row::new(line).indent(INDENT)));
        }
        rows
    }

    /// What the agent asked, and what the user answered.
    fn question(&self, item: &Item, input: &Value, output: Option<&str>) -> Vec<Row> {
        let request = self.model.request_for_item(&item.id);
        let reply = request.and_then(|request| request.reply.as_ref());
        let questions = request.map(|request| request.questions()).unwrap_or_default();
        let mut rows = Vec::new();
        for (ix, asked) in input.get("questions").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let asked = asked.get("question").and_then(Value::as_str).unwrap_or_default();
            rows.extend(text::wrap(asked, self.columns.saturating_sub(2)).into_iter().enumerate().map(|(at, line)| Row::of(theme::MUTED, ["? ", "  "][at.min(1)]).and(TEXT, line)));
            let answer = questions.get(ix).and_then(|question| reply?.answers.iter().find(|answer| answer.id == question.id));
            let says = match answer {
                Some(_) if questions[ix].secret => "•••".into(),
                Some(answer) => answer.answers.join(", "),
                None if item.status == ItemStatus::InProgress => "waiting for your answer".into(),
                None => output.and_then(|output| output.lines().next()).unwrap_or("not answered").into(),
            };
            rows.push(Row::of(theme::ACCENT, format!("  {says}")).fit(self.columns));
        }
        rows.push(Row::default());
        rows
    }

    fn plan(&self, input: &Value) -> Vec<Row> {
        let plan = input.get("plan").and_then(Value::as_str).unwrap_or_default();
        let mut rows = vec![Row::of(Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD), "◇ Plan")];
        rows.extend(self.markdown(plan, self.columns.saturating_sub(INDENT)).map(|row| row.indent(INDENT)));
        rows.push(Row::default());
        rows
    }

    /// What the agent left running; choosing it lists it.
    fn left_running(&self) -> Vec<Row> {
        let Some(left) = LeftRunning::of(&self.model.thread) else {
            return Vec::new();
        };
        let row = Row::of(TEXT, format!("◌ {} {}", left.verb(), left.what)).chip(WORK, self.columns);
        vec![row.does(Action::Open(PopupOf::Artifacts)), Row::default()]
    }

    /// The agent another agent started: what it does now, or answered.
    fn subagent(&self, item: &Item) -> Vec<Row> {
        let ItemBody::ToolCall { output, .. } = &item.body else {
            return Vec::new();
        };
        let steps = || self.model.items.iter().rev().filter(|step| step.parent_id.as_ref() == Some(&item.id));
        let running = item.status == ItemStatus::InProgress;
        let background = in_background(item);
        let latest = || steps().find_map(|step| match &step.body {
            ItemBody::ToolCall { title, .. } => Some(first_line(title)),
            _ => None,
        });
        let last_words = || steps().find_map(|step| match &step.body {
            ItemBody::AssistantMessage { text } => Some(first_line(text)),
            _ => None,
        });
        let says = match item.status {
            ItemStatus::InProgress => latest().unwrap_or_else(|| "Working…".into()),
            ItemStatus::Declined => "Stopped".into(),
            _ if background => last_words().unwrap_or_else(|| "Done".into()),
            _ => output.as_deref().map(first_line).filter(|line| !line.is_empty()).unwrap_or_else(|| "Done".into()),
        };
        let took = time_of_agent(self.model, item).map(|took| format!("  {took}")).unwrap_or_default();
        let open = (self.is_open)(&item.id.0, false);
        let toggle = Action::ToggleAgent(item.id.clone());
        let name = Style::new().fg(TEXT).add_modifier(Modifier::BOLD);
        let mut head = Row::of(status_color(item), "◈ ").and(name, text::fit(&agent_title(item), self.columns.saturating_sub(24))).and(theme::MUTED, took).and(theme::MUTED, format!(" {}", arrow(open)));
        if running {
            head = head.button("Stop", theme::ERROR, Action::StopAgent(item.id.clone()));
        }
        vec![head.does(toggle.clone()), Row::of(STEP, format!("  {says}")).fit(self.columns).does(toggle), Row::default()]
    }

    /// A thread the agent started: how it stands and what runs it. Choosing it shows it.
    fn started_thread(&self, item: &Item, input: &Value, output: Option<&str>) -> Vec<Row> {
        let name = Style::new().fg(TEXT).add_modifier(Modifier::BOLD);
        let started = output.and_then(spawned_thread_id).and_then(|id| self.threads.iter().find(|thread| thread.id == id));
        let Some(thread) = started else {
            let asked = |key: &str| input.get(key).and_then(Value::as_str).filter(|says| !says.is_empty());
            let title = asked("title").or(asked("prompt")).or(asked("text")).map_or_else(|| "New agent".into(), first_line);
            let says = match (item.status, asked("machine")) {
                (ItemStatus::InProgress, _) => "Starting…".into(),
                (_, Some(machine)) => format!("On {machine}"),
                (_, None) => "No longer listed here".into(),
            };
            return vec![Row::of(status_color(item), "◈ ").and(name, title).fit(self.columns), Row::of(STEP, format!("  {says}")).fit(self.columns), Row::default()];
        };
        let (says, color) = standing(thread);
        let model = thread.model.as_deref().map(pretty_model);
        let effort = thread.effort.as_deref().map(|effort| effort_label(effort).to_owned());
        let facts: Vec<String> = [says.to_string(), harness_name(&thread.harness).to_string()].into_iter().chain(model).chain(effort).collect();
        let open = Action::OpenThread(thread.id.clone());
        let head = Row::of(color, "◈ ").and(name, text::fit(row_title(thread), self.columns.saturating_sub(12))).and(theme::MUTED, "  thread ↗");
        vec![head.does(open.clone()), Row::of(STEP, format!("  {}", facts.join(" · "))).fit(self.columns).does(open), Row::default()]
    }

    fn step(&self, item: &Item) -> Vec<Row> {
        let ItemBody::ToolCall { tool, tool_kind, title, input, output, .. } = &item.body else {
            return Vec::new();
        };
        if let Some(artifact) = published(item) {
            let version = artifact.version.map(|version| format!("  version {version}")).unwrap_or_default();
            let row = Row::of(theme::ACCENT, "▤ ").and(Style::new().fg(TEXT).add_modifier(Modifier::BOLD), artifact.title.clone()).and(theme::MUTED, version);
            return vec![row.fit(self.columns).does(Action::OpenArtifact(artifact.title)), Row::default()];
        }
        let cwd = &self.model.thread.cwd;
        let command = command_of(*tool_kind, tool, title, input);
        let file = file_of(*tool_kind, input);
        let glyph = match tool_kind {
            ToolKind::Command => "$",
            ToolKind::FileChange => "✎",
            ToolKind::FileRead => "→",
            ToolKind::Search => "⌕",
            ToolKind::WebFetch => "↳",
            ToolKind::Todo => "☰",
            _ => "·",
        };
        let detail = match &command {
            Some(command) => first_line(command),
            None => detail_of(tool, title, input),
        };
        let mut row = Row::of(status_color(item), format!("{glyph} "));
        if command.is_none() {
            row = row.and(Style::new().fg(TEXT), format!("{} ", tool_label(tool)));
        }
        let ending = match item.status {
            ItemStatus::InProgress => " …",
            ItemStatus::Declined => " denied",
            _ => "",
        };
        row = row.and(STEP, relative_to(&detail, cwd)).fit(self.columns.saturating_sub(text::width(ending))).and(theme::WARNING, ending);
        if let (ToolKind::FileRead, Some(file)) = (tool_kind, file) {
            return vec![row.does(Action::OpenFile(file.to_string()))];
        }
        let default = *tool_kind == ToolKind::Todo && item.status == ItemStatus::InProgress;
        if item.status == ItemStatus::InProgress {
            row = row.chip(WORK, self.columns);
        }
        let mut rows = vec![row.does(Action::Toggle(item.id.0.clone(), default))];
        if (self.is_open)(&item.id.0, default) {
            rows.extend(self.details(item, command.as_deref(), file, input, output.as_deref()).into_iter().map(|row| row.indent(INDENT)));
        }
        rows
    }

    /// What an unfolded step did: its whole command, its edits or todos, and its output.
    fn details(&self, item: &Item, command: Option<&str>, file: Option<&str>, input: &Value, output: Option<&str>) -> Vec<Row> {
        let columns = self.columns.saturating_sub(INDENT);
        let plain = |color: Color, says: &str| -> Vec<Row> { text::wrap(says, columns).into_iter().map(|line| Row::of(color, line)).collect() };
        let mut rows = Vec::new();
        if let Some(command) = command.filter(|command| command.lines().count() > 1 || text::width(command) > columns) {
            rows.extend(plain(TEXT, command));
        }
        if let Some(file) = file {
            rows.push(Row::of(theme::ACCENT, format!("Open {}", relative_to(file, &self.model.thread.cwd))).fit(columns).does(Action::OpenFile(file.to_string())));
        }
        let changes = changes_of(input);
        let did = !changes.is_empty();
        rows.extend(changes.into_iter().map(|(color, line)| Row::of(color, text::fit(&line, columns))));
        rows.extend(todos_of(input).into_iter().map(|(color, line)| Row::of(color, text::fit(&line, columns))));
        // An edit's output only says that it was made.
        if let Some(output) = output.filter(|output| !output.trim().is_empty() && (!did || item.status == ItemStatus::Failed)) {
            let (output, cut) = split_cut_output(output);
            rows.extend(plain(theme::MUTED, output.trim_end()));
            if let Some(lines) = cut {
                let more = if lines > 0 {
                    format!("… {lines} more lines")
                } else {
                    "… and more".to_string()
                };
                rows.extend(plain(theme::MUTED, &more));
            }
        }
        self.shorten(&mut rows, &item.id.0);
        rows
    }

    fn run(&self, key: &str, steps: &[usize], open: bool) -> Row {
        let items: Vec<&Item> = steps.iter().map(|&ix| &self.model.items[ix]).collect();
        let did = match summarize(&items) {
            thoughts if thoughts.is_empty() => "Thought".into(),
            did => did,
        };
        Row::of(theme::ACCENT, "⋯ ").and(TEXT, format!("{did} {}", arrow(open))).chip(WORK, self.columns).does(Action::Toggle(key.into(), false))
    }

    fn work(&self, key: &str, turn: &Turn, open: bool) -> Vec<Row> {
        let took = turn.ended_at_ms.map_or_else(String::new, |end| format!(" for {}", human_duration(end - turn.started_at_ms)));
        let work: Vec<&Item> = self.model.items.iter().filter(|item| item.turn_id.as_ref() == Some(&turn.id) && item.parent_id.is_none()).collect();
        let did = match summarize(&work) {
            nothing if nothing.is_empty() => nothing,
            did => format!("  {did}"),
        };
        let row = Row::of(TEXT, format!("{} Worked{took}", arrow(open))).and(STEP, did);
        vec![row.chip(WORK, self.columns).does(Action::Toggle(key.into(), false)), Row::default()]
    }

    fn working(&self, turn: &Turn) -> Vec<Row> {
        const FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];
        let since = now_ms() - turn.started_at_ms;
        let frame = FRAMES[(since.max(0) / 1000) as usize % FRAMES.len()];
        let (says, background) = match self.model.open_requests().next() {
            Some(_) => ("Waiting for you", WAITS),
            None => ("Working", theme::STATUS),
        };
        let row = Row::of(theme::BRIGHT, format!("{frame} {says}")).and(TEXT, format!(" for {}", human_duration(since)));
        vec![Row::default(), row.chip(background, self.columns), Row::default()]
    }

    fn footer(&self, ix: usize) -> Vec<Row> {
        let turn = &self.model.turns[ix];
        let (says, color) = match turn.status {
            TurnStatus::Failed => ("Failed".to_owned(), theme::ERROR),
            TurnStatus::Interrupted => ("Stopped".to_owned(), theme::MUTED),
            _ => (completed_label(turn), theme::MUTED),
        };
        let after = |facts: Vec<String>| facts.into_iter().map(|fact| format!(" · {fact}")).collect::<String>();
        let ran = Row::of(color, says).and(theme::FAINT, after(ran_with(turn)));
        let took = after(took(turn));
        let mut rows = Vec::new();
        if let Some(error) = turn.error.as_ref().filter(|_| turn.status == TurnStatus::Failed) {
            rows.extend(text::wrap(error, self.columns).into_iter().map(|line| Row::of(theme::ERROR, line)));
        }
        // What the turn took goes on a row of its own when one is too narrow for both.
        if width_of(&ran.line) + text::width(&took) <= self.columns {
            rows.push(ran.and(theme::FAINT, took));
        } else {
            rows.push(ran.fit(self.columns));
            rows.push(Row::of(theme::FAINT, took.trim_start_matches(" · ")).fit(self.columns));
        }
        let mut buttons = Row::default();
        let mut add = |label: &str, action: Action| buttons = std::mem::take(&mut buttons).button(label, theme::MUTED, action);
        let reply = self.reply_of(turn);
        if !reply.is_empty() {
            add("Copy", Action::Copy(reply));
        }
        if let Some(changes) = turn.changes.as_ref().filter(|changes| !changes.is_empty()) {
            let files = match changes.len() {
                1 => "1 file changed".to_string(),
                files => format!("{files} files changed"),
            };
            add(&files, Action::ShowChanges);
        }
        if self.model.running_turn().is_none() {
            if turn.status == TurnStatus::Failed && ix + 1 == self.model.turns.len() {
                add("Retry", Action::Retry(turn.id.clone()));
            }
            if turn.checkpoint_before.is_some() && turn.changes.as_ref().is_some_and(|changes| !changes.is_empty()) {
                add("Revert", Action::Open(PopupOf::Revert(turn.id.clone())));
            }
            add("Fork", Action::Open(PopupOf::Fork(Some(turn.id.clone()))));
        }
        if !buttons.line.is_empty() {
            // The room a button leaves before it is not needed at the start of a row.
            buttons.line.remove(0);
            for (range, _) in &mut buttons.actions {
                *range = range.start - 2..range.end - 2;
            }
            rows.push(buttons);
        }
        rows.push(Row::default());
        rows
    }

    /// Everything the agent wrote to the user in `turn`.
    fn reply_of(&self, turn: &Turn) -> String {
        let of_turn = self.model.items.iter().filter(|item| item.turn_id.as_ref() == Some(&turn.id) && item.parent_id.is_none());
        let written: Vec<&str> = of_turn
            .filter_map(|item| match &item.body {
                ItemBody::AssistantMessage { text } if !text.trim().is_empty() => Some(text.as_str()),
                _ => None,
            })
            .collect();
        written.join("\n\n")
    }

    fn limit(&self) -> Vec<Row> {
        let Some(limit) = self.model.thread.limit else {
            return Vec::new();
        };
        let left = limit.resets_at_ms.map(|at| at - now_ms());
        let row = match left {
            Some(left) if limit.resume => Row::of(theme::WARNING, format!("⧗ Usage limit reached. Carries on by itself in {}.", human_duration(left))).button("Cancel", TEXT, Action::ResumeAtReset(false)),
            Some(left) if left > 0 => Row::of(theme::WARNING, format!("⧗ Usage limit reached. Resets in {}.", human_duration(left))).button("Carry on then", TEXT, Action::ResumeAtReset(true)),
            Some(_) => Row::of(theme::MUTED, "⧗ The usage limit reached has reset."),
            None => Row::of(theme::WARNING, "⧗ Usage limit reached."),
        };
        vec![row, Row::default()]
    }

    fn queued(&self, message: &QueuedMessage) -> Vec<Row> {
        let written = local_time_ms(message.queued_at_ms).unwrap_or_default();
        let time = Row::of(theme::MUTED, format!("◷ {written}"));
        let time = match is_written(&message.text) {
            true => time.checks(Checks::Two),
            false => time,
        };
        let says = time.and(theme::MUTED, " · Next: ").and(STEP, first_line(&message.text)).fit(self.columns);
        let buttons = Row::of(Style::new(), "")
            .button("Send now", theme::ACCENT, Action::SendQueued(message.id))
            .button("Edit", theme::MUTED, Action::EditQueued(message.id))
            .button("Remove", theme::MUTED, Action::Dequeue(message.id));
        vec![says, buttons, Row::default()]
    }

    /// The message `message`, which the host has not confirmed, as the conversation will have
    /// it, over what the user may do with it.
    fn unsent(&self, message: &Unsent) -> Vec<Row> {
        let standing = message.standing();
        let end = Row::of(theme::MUTED, local_time_ms(message.written_at_ms).unwrap_or_default()).checks(standing.checks());
        let mut rows = self.said(message.id.as_str(), &message.text, message.files.iter().map(|file| file.name.as_str()), end);
        let mut buttons = Row::default();
        if standing.needs_user() {
            buttons = buttons.button("Send again", theme::ACCENT, Action::SendAgain(message.id.clone()));
        }
        if message.is_editable() {
            buttons = buttons.button("Edit", theme::MUTED, Action::EditUnsent(message.id.clone()));
        }
        if message.is_droppable() {
            let color = match standing.needs_user() {
                true => theme::ERROR,
                false => theme::MUTED,
            };
            rows.pop();
            rows.extend(text::wrap(&standing.label(), self.columns).into_iter().map(|line| Row::of(color, line)));
            rows.push(buttons.button("Remove", theme::MUTED, Action::DropUnsent(message.id.clone())));
            rows.push(Row::default());
        }
        rows
    }
}

/// What the subagent `item` was started for.
pub fn agent_title(item: &Item) -> String {
    let ItemBody::ToolCall { title, tool, .. } = &item.body else {
        return String::new();
    };
    first_line(title.strip_prefix(&format!("{tool} ")).unwrap_or(title))
}

/// How long the subagent `item` ran, or has run so far.
pub fn time_of_agent(model: &ThreadModel, item: &Item) -> Option<String> {
    let steps = model.items.iter().filter(|step| step.parent_id.as_ref() == Some(&item.id));
    let end = match item.status == ItemStatus::InProgress {
        true => now_ms(),
        false => steps.map(|step| step.updated_at_ms).max().filter(|_| in_background(item)).unwrap_or(item.updated_at_ms),
    };
    item.started_at_ms.map(|start| human_duration(end - start))
}

fn arrow(open: bool) -> &'static str {
    match open {
        true => "▾",
        false => "▸",
    }
}

pub fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().to_string()
}

fn status_color(item: &Item) -> Color {
    let failed = matches!(&item.body, ItemBody::ToolCall { is_error: true, .. });
    match item.status {
        ItemStatus::Failed => theme::ERROR,
        _ if failed => theme::ERROR,
        ItemStatus::Declined => theme::WARNING,
        ItemStatus::InProgress => theme::ACCENT,
        ItemStatus::Completed => theme::MUTED,
    }
}

/// What is said of how `thread`, which an agent started, stands, and its color.
fn standing(thread: &Thread) -> (&'static str, Color) {
    match thread.status {
        _ if thread.is_waiting() => ("Waiting on background work", theme::ACCENT),
        _ if thread.goes_on() => ("Waiting on other threads", theme::ACCENT),
        ThreadStatus::Running => ("Working", theme::ACCENT),
        ThreadStatus::WaitingApproval => ("Needs you", theme::WARNING),
        ThreadStatus::Error => ("Failed", theme::ERROR),
        _ => ("Done", theme::RUNNING),
    }
}

/// What ran `turn`: the model and its effort.
fn ran_with(turn: &Turn) -> Vec<String> {
    let effort = turn.effort.as_deref().map(|effort| effort_label(effort).to_owned());
    turn.model.as_deref().map(pretty_model).into_iter().chain(effort).collect()
}

/// What `turn` took: its time, tokens and cost.
fn took(turn: &Turn) -> Vec<String> {
    let mut facts = Vec::new();
    let Some(usage) = &turn.usage else {
        return facts;
    };
    facts.extend(usage.duration_ms.map(|ms| format!("{:.1}s", ms as f64 / 1000.0)));
    let tokens = usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens + usage.output_tokens;
    if tokens > 0 {
        facts.push(format!("{} tokens", compact_count(tokens)));
    }
    facts.extend(usage.cost_usd.map(|cost| match cost > 0.0 && cost < 0.0005 {
        true => "<$0.001".into(),
        false => format!("${cost:.3}"),
    }));
    facts
}

/// The first of `names` that `input` holds as text.
fn text_in<'a>(input: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| input.get(*name)?.as_str())
}

fn file_of(kind: ToolKind, input: &Value) -> Option<&str> {
    matches!(kind, ToolKind::FileRead | ToolKind::FileChange).then(|| text_in(input, &["file_path", "notebook_path", "path"])).flatten()
}

/// What a tool's `title` says besides its name.
fn without_name<'a>(tool: &str, title: &'a str) -> &'a str {
    title.strip_prefix(tool).map_or(title, |rest| rest.trim_start_matches([':', ' ']))
}

pub fn command_of(kind: ToolKind, tool: &str, title: &str, input: &Value) -> Option<String> {
    if kind != ToolKind::Command {
        return None;
    }
    const NAMES: [&str; 4] = ["command", "cmd", "CommandLine", "command_line"];
    let words = || Some(NAMES.iter().find_map(|name| input.get(*name)?.as_array())?.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
    let command = text_in(input, &NAMES).map(str::to_string).or_else(words).unwrap_or_else(|| without_name(tool, title).to_string());
    (!command.trim().is_empty()).then_some(command)
}

/// What a step that is no command worked on: its title, or its arguments without one.
fn detail_of(tool: &str, title: &str, input: &Value) -> String {
    let title = without_name(tool, title);
    if !title.is_empty() {
        return first_line(title);
    }
    let arguments = input.as_object().into_iter().flatten().map(|(name, value)| match value {
        Value::String(value) => format!("{name}: {value}"),
        value => format!("{name}: {value}"),
    });
    arguments.collect::<Vec<_>>().join("  ").replace('\n', " ")
}

/// The lines an edit took out and put in, as its tool was told.
pub fn changes_of(input: &Value) -> Vec<(Color, String)> {
    let mut lines = Vec::new();
    let edits = input.get("edits").and_then(Value::as_array).map_or_else(|| std::slice::from_ref(input), Vec::as_slice);
    for edit in edits {
        for (names, mark, color) in [(["old_string", "old_text"], '-', REMOVED), (["new_string", "new_text"], '+', ADDED)] {
            let text = text_in(edit, &names).unwrap_or_default();
            lines.extend(text.lines().map(|line| (color, format!("{mark} {line}"))));
        }
    }
    if let (true, Some(content)) = (input.get("file_path").is_some(), text_in(input, &["content"])) {
        lines.extend(content.lines().map(|line| (ADDED, format!("+ {line}"))));
    }
    lines
}

/// The list of things to do a tool was told to keep.
fn todos_of(input: &Value) -> Vec<(Color, String)> {
    let todos = input.get("todos").or_else(|| input.get("plan")).and_then(Value::as_array);
    let todo = |todo: &Value| {
        let says = text_in(todo, &["content", "step", "text"])?;
        Some(match todo.get("status").and_then(Value::as_str) {
            Some("completed") => (theme::MUTED, format!("☑ {says}")),
            Some("in_progress" | "inProgress") => (theme::ACCENT, format!("▸ {says}")),
            _ => (STEP, format!("☐ {says}")),
        })
    };
    todos.into_iter().flatten().filter_map(todo).collect()
}

/// The user message a block is, for the row that keeps it in view.
pub fn said_in<'a>(model: &'a ThreadModel, block: &Block) -> Option<&'a str> {
    let What::Item(ix) = block.what else {
        return None;
    };
    let item = model.items.get(ix).filter(|item| is_said(item))?;
    match &item.body {
        ItemBody::UserMessage { text, .. } => Some(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_command_is_read_as_each_agent_gives_it() {
        let command = |title: &str, input: Value| command_of(ToolKind::Command, "Bash", title, &input);
        assert_eq!(command("Bash", json!({ "command": "ls -l" })).as_deref(), Some("ls -l"));
        assert_eq!(command("Bash", json!({ "cmd": ["ls", "-l"] })).as_deref(), Some("ls -l"));
        assert_eq!(command("Bash: ls", json!({})).as_deref(), Some("ls"));
        assert_eq!(command("Bash", json!({})), None);
    }

    #[test]
    fn an_edit_shows_what_it_replaced() {
        let lines = |input: Value| -> Vec<String> { changes_of(&input).into_iter().map(|(_, line)| line).collect() };
        assert_eq!(lines(json!({ "old_string": "a\nb", "new_string": "c" })), ["- a", "- b", "+ c"]);
        assert_eq!(lines(json!({ "edits": [{ "old_string": "a", "new_string": "" }, { "new_string": "b" }] })), ["- a", "+ b"]);
        assert_eq!(lines(json!({ "file_path": "x", "content": "a" })), ["+ a"]);
    }

    #[test]
    fn a_chip_holds_what_it_says_within_its_columns() {
        let chip = |says: &str| Row::of(TEXT, says).chip(WORK, 8);
        assert_eq!((chip("ab").text(), chip("abcdefghi").text().chars().count()), (" ab ".into(), 8));
        assert!(chip("ab").line.iter().all(|(style, _)| style.bg == Some(WORK)));
    }

    #[test]
    fn buttons_are_where_they_are_drawn() {
        let row = Row::of(theme::MUTED, "ab").button("Go", theme::MUTED, Action::Send).indent(3).does(Action::Stop);
        assert_eq!(row.text(), "   ab  Go");
        assert_eq!(row.actions, [(0..u16::MAX, Action::Stop), (7..9, Action::Send)]);
    }
}
