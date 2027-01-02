//! The lists that open over the conversation: threads, models and the other settings.

use std::time::Duration;

use agent_chat_model::active::{ActiveDot, DotState, LeadOf, is_working, now_ms};
use agent_chat_model::artifacts::{Published, ReplyImage};
use agent_chat_model::background::title_line;
use agent_chat_model::choice::Pick;
use agent_chat_model::items::human_duration;
use agent_chat_model::names::{harness_name, mode_label};
use agent_chat_model::threads::{in_history, row_title, started_by};
use code_code_tui_kit::{ChoiceList, theme};
use loft_client::model::ThreadModel;
use loft_protocol::{BackgroundTask, Item, ItemStatus, PermissionMode, Thread, ThreadStatus, ThreadWorkspace};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::Painter;
use crate::action::{Action, PopupOf};
use crate::branches;
use crate::place;
use crate::store::Store;
use crate::transcript::{agent_title, time_of_agent};
use crate::usage;
use crate::work::Work;

const MODES: [Option<PermissionMode>; 6] =
    [None, Some(PermissionMode::ReadOnly), Some(PermissionMode::AskAll), Some(PermissionMode::AcceptEdits), Some(PermissionMode::Auto), Some(PermissionMode::FullAccess)];

pub type Choice = code_code_tui_kit::Choice<Action>;

/// What stands for the threads while none is active.
pub const NO_THREADS: &str = "◷";

/// The ring of a thread whose agent rests until what it waits for ends, as it turns.
const WAITING_RING: [&str; 4] = ["◜", "◝", "◞", "◟"];

/// How long the ring of a waiting thread stands in one place: what shows one is to be drawn
/// again after that.
pub const RING_TURNS: Duration = Duration::from_millis(500);

/// The dot that tells how a thread stands, and its color.
pub fn dot(state: DotState) -> (&'static str, Color) {
    let unread = state.unread();
    match state.status {
        ThreadStatus::WaitingApproval => ("●", theme::WARNING),
        ThreadStatus::Running => ("●", theme::ACCENT),
        ThreadStatus::Error => ("●", theme::ERROR),
        _ if state.waits => {
            let turned = now_ms() / RING_TURNS.as_millis() as i64;
            let color = match unread {
                true => theme::RUNNING,
                false => theme::MUTED,
            };
            (WAITING_RING[turned.rem_euclid(WAITING_RING.len() as i64) as usize], color)
        }
        _ if unread => ("●", theme::RUNNING),
        _ => ("○", theme::MUTED),
    }
}

/// What marks the Lead `of` such a machine, and its color: a golden crown, or a green flask for
/// a test machine's.
pub fn lead_mark(of: LeadOf) -> (&'static str, Color) {
    match of {
        LeadOf::Machine => ("♛", theme::GOLD),
        LeadOf::TestMachine => ("⚗", theme::TEST_MACHINE),
    }
}

/// The dot of a thread listed among those of other chats: a Lead's is a ring, in the
/// Lead's color while there is nothing to tell.
pub fn dot_of(state: DotState) -> (&'static str, Color) {
    match (state.lead, dot(state)) {
        (Some(_), ("●", color)) => ("◉", color),
        (Some(of), (ring, theme::MUTED)) => (ring, lead_mark(of).1),
        (_, dot) => dot,
    }
}

pub struct Popup {
    pub of: PopupOf,
    list: ChoiceList,
    /// Where it was drawn last.
    pub area: Rect,
}

impl Popup {
    pub fn new(of: PopupOf) -> Self {
        let placeholder = match of {
            PopupOf::Threads => "Search threads",
            PopupOf::Worktrees => "Search worktrees",
            PopupOf::Branches => "Search branches",
            _ => "Search",
        };
        Self { of, list: ChoiceList::new(placeholder), area: Rect::default() }
    }

    fn title(&self) -> &'static str {
        match self.of {
            PopupOf::Threads => "Threads",
            PopupOf::Model => "Model",
            PopupOf::Effort => "Effort",
            PopupOf::Mode => "Permissions",
            PopupOf::Place => "Work in",
            PopupOf::Worktrees => "Worktree",
            PopupOf::Branches => "Branch",
            PopupOf::Artifacts => "Artifacts",
            PopupOf::Fork(_) => "Fork with",
            PopupOf::Usage => "Usage",
            PopupOf::ResetLimits(_) => "Use this reset? Your limits start again now",
            PopupOf::Revert(_) => "Put the files back as they were before this turn?",
        }
    }

    /// The rows the search leaves, as the store has them now.
    fn choices(&self, store: &Store) -> Vec<Choice> {
        let choices = match (&self.of, store.selected().and_then(|id| store.thread(id))) {
            (PopupOf::Threads, _) => return self.threads(store),
            (_, None) => Vec::new(),
            (PopupOf::Model, Some(thread)) => models(store, thread),
            (PopupOf::Effort, Some(thread)) => efforts(store, thread),
            (PopupOf::Mode, Some(thread)) => MODES.into_iter().map(|mode| Choice::new(mode_label(mode), Action::Pick(Pick::PermissionMode(mode))).chosen(thread.permission_mode == mode)).collect(),
            (PopupOf::Place, Some(thread)) => place::choices(store, thread),
            (PopupOf::Worktrees, Some(thread)) => place::worktrees(store, thread),
            (PopupOf::Branches, Some(thread)) => place::branches(store, thread),
            (PopupOf::Artifacts, Some(_)) => work(store),
            (PopupOf::Fork(turn), Some(thread)) => {
                let fork = |agent: loft_protocol::HarnessId| {
                    let detail = match agent == thread.harness {
                        true => "same conversation",
                        false => "handoff summary",
                    };
                    Choice::new(harness_name(&agent), Action::Fork(agent, turn.clone())).detail(detail)
                };
                store.agents().into_iter().map(fork).collect()
            }
            (PopupOf::Usage, Some(thread)) => usage::choices(store, thread),
            (PopupOf::ResetLimits(reset), Some(_)) => {
                let detail = format!("uses “{}”, which can't be taken back", reset.title);
                vec![Choice::new("Keep the reset", Action::Open(PopupOf::Usage)), Choice::new("Reset the limits", Action::ResetLimits(reset.clone())).detail(detail)]
            }
            (PopupOf::Revert(turn), Some(_)) => vec![Choice::new("Keep the files as they are", Action::Dismiss), Choice::new("Put them back", Action::Revert(turn.clone())).detail("changes made since are lost")],
        };
        self.list.matching(choices)
    }

    /// The chat's active threads, then the closed ones, the one touched last first.
    fn threads(&self, store: &Store) -> Vec<Choice> {
        let active = store.active_threads();
        let detail = |thread: &Thread| match &thread.workspace {
            ThreadWorkspace::Worktree { branch, .. } => branch.clone(),
            _ => harness_name(&thread.harness).to_string(),
        };
        let row = |thread: &Thread| {
            let id = thread.id.clone();
            Choice::new(row_title(thread), Action::SelectThread(id.clone())).detail(detail(thread)).with_menu(move |at| Action::ShowThreadMenu(id.clone(), at))
        };
        let has_idle = active.iter().any(|(_, thread)| store.selected() != Some(&thread.id) && !is_working(thread.status));
        let is_active = |thread: &Thread| active.iter().any(|(entry, _)| entry.id == thread.id);
        let mut closed: Vec<&Thread> = store.listed_threads().filter(|thread| in_history(thread) && !is_active(thread)).collect();
        closed.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at_ms));
        let open = branches::listed(active, self.list.is_searching(), |(_, thread)| (&thread.id, started_by(thread))).into_iter().map(|(branch, (entry, thread))| {
            row(thread).under("Active threads").branched(branch).marked(dot(ActiveDot::of(&entry, thread, store.selected()).state)).deletes(Action::CloseThread(thread.id.clone()))
        });
        let mut choices = self.list.found(open.collect());
        if has_idle && !self.list.is_searching() {
            choices.push(Choice::new("Close idle", Action::CloseIdle).under("Active threads").marked(("×", theme::MUTED)));
        }
        choices.extend(self.list.first_found(closed.into_iter().map(|thread| row(thread).under("Closed threads")).collect(), Action::LoadMore));
        if choices.is_empty() {
            choices.push(Choice::says("No threads found"));
        }
        choices
    }

    pub fn load_more(&mut self) {
        self.list.load_more();
    }

    pub fn paste(&mut self, pasted: &str) {
        self.list.paste(pasted);
    }

    pub fn scroll(&mut self, rows: isize) {
        self.list.scroll(rows);
    }

    pub fn key(&mut self, key: KeyEvent, store: &Store) -> Option<Action> {
        match (key.code, &self.of) {
            (KeyCode::Esc, PopupOf::Worktrees | PopupOf::Branches) => Some(Action::Open(PopupOf::Place)),
            (KeyCode::Esc, _) => Some(Action::Dismiss),
            _ => self.list.key(key, &self.choices(store)),
        }
    }

    /// Draw it in `area`, over what is there, beside what opened it: the header is above,
    /// the composer below.
    pub fn draw(&mut self, painter: &mut Painter, area: Rect, store: &Store, has_keyboard: bool) {
        let choices = self.choices(store);
        let height = (self.list.height(&choices) + 2).min(area.height);
        let area = match self.of {
            PopupOf::Threads | PopupOf::Place | PopupOf::Worktrees | PopupOf::Branches | PopupOf::Artifacts => Rect { height, ..area },
            _ => Rect { y: area.bottom() - height, height, ..area },
        };
        painter.fill(area, theme::POPOVER);
        painter.hits.add(area, Action::Nothing);
        self.area = area;
        painter.frame(area, theme::BORDER);
        painter.text(area.x + 2, area.y, area.width.saturating_sub(4), &format!(" {} ", self.title()), Style::new().fg(theme::BRIGHT).add_modifier(Modifier::BOLD));
        if area.height < 5 {
            return;
        }
        let inside = Rect { x: area.x + 1, y: area.y + 1, width: area.width - 2, height: area.height - 2 };
        self.list.draw(painter, inside, &choices, has_keyboard);
    }
}

/// The files changed where the thread shown works, then its artifacts, the images its
/// agent's replies show, what its agent left running, its subagents and the threads it
/// started, each counted.
fn work(store: &Store) -> Vec<Choice> {
    let Work { changed_files, artifacts, images, tasks, subagents, threads } = Work::shown(store);
    let counted = |section: &str, count: usize| format!("{section} · {count}");
    let mut choices = Vec::new();
    if changed_files > 0 {
        choices.push(Choice::new("Changed files", Action::ShowChanges).detail(changed_files.to_string()).marked(("±", theme::MUTED)));
    }
    let section = counted("Artifacts", artifacts.len());
    choices.extend(artifacts.into_iter().map(|published| artifact(published).under(section.clone())));
    let section = counted("Images", images.len());
    choices.extend(images.into_iter().map(|shown| image(shown).under(section.clone())));
    let section = counted("Background tasks", tasks.len());
    choices.extend(tasks.into_iter().map(|task| background_task(task).under(section.clone())));
    if let Some(model) = store.shown_model() {
        let section = counted("Subagents", subagents.len());
        choices.extend(subagents.into_iter().map(|item| subagent(model, item).under(section.clone())));
    }
    let section = counted("Threads", threads.len());
    choices.extend(threads.into_iter().map(|thread| started(thread).under(section.clone())));
    if choices.is_empty() {
        choices.push(Choice::says("No artifacts, subagents or changed files yet"));
    }
    choices
}

/// What the agent left running, which Delete stops.
fn background_task(task: &BackgroundTask) -> Choice {
    let choice = Choice::new(title_line(&task.title), Action::Nothing).detail(human_duration(now_ms() - task.started_at_ms)).marked(("▶", theme::ACCENT));
    match task.stoppable {
        true => choice.deletes(Action::StopTask(task.id.clone())),
        false => choice,
    }
}

fn subagent(model: &ThreadModel, item: &Item) -> Choice {
    let color = match item.status == ItemStatus::InProgress {
        true => theme::ACCENT,
        false => theme::MUTED,
    };
    Choice::new(agent_title(item), Action::ShowAgent(item.id.clone())).detail(time_of_agent(model, item).unwrap_or_default()).marked(("◈", color))
}

/// A thread the agent started, closed or not.
fn started(thread: &Thread) -> Choice {
    Choice::new(row_title(thread), Action::OpenThread(thread.id.clone())).detail(harness_name(&thread.harness)).marked(dot(DotState::of(thread)))
}

fn artifact(Published { title, version, .. }: Published) -> Choice {
    let detail = version.map(|version| format!("v{version}")).unwrap_or_default();
    Choice::new(title.clone(), Action::OpenArtifact(title)).detail(detail).marked(("▤", theme::ACCENT))
}

/// A terminal cannot show it: its path is copied, to open it elsewhere.
fn image(ReplyImage { title, path, .. }: ReplyImage) -> Choice {
    Choice::new(title, Action::Copy(path)).detail("copy path").marked(("▨", theme::MUTED))
}

fn models(store: &Store, thread: &Thread) -> Vec<Choice> {
    let mut choices = Vec::new();
    for agent in store.agents() {
        let own = agent == thread.harness;
        let section = harness_name(&agent);
        let default = match own {
            true => Pick::Model(None),
            false => Pick::Agent(agent.clone()),
        };
        choices.push(Choice::new("Default", Action::Pick(default)).under(section).chosen(own && thread.model.is_none()));
        match store.models_of(&agent) {
            Ok(models) => {
                let runs = store.model_of(thread).filter(|_| own && thread.model.is_some());
                let row = |model: &loft_protocol::ModelInfo| {
                    let pick = match own {
                        true => Action::Pick(Pick::Model(Some(model.id.clone()))),
                        false => Action::PickModelOf(agent.clone(), model.id.clone()),
                    };
                    Choice::new(model.display_name.clone(), pick).under(section).detail(model.description.clone().unwrap_or_default()).chosen(runs == Some(model))
                };
                choices.extend(models.iter().map(row));
            }
            Err(why) => choices.push(Choice::says(why).under(section)),
        }
    }
    choices
}

fn efforts(store: &Store, thread: &Thread) -> Vec<Choice> {
    let model = store.model_of(thread);
    let mut choices = vec![Choice::new("Default", Action::Pick(Pick::Effort(None))).detail(model.and_then(|model| model.default_effort.clone()).unwrap_or_default()).chosen(thread.effort.is_none())];
    for effort in model.into_iter().flat_map(|model| &model.efforts) {
        choices.push(Choice::new(effort.clone(), Action::Pick(Pick::Effort(Some(effort.clone())))).chosen(thread.effort.as_ref() == Some(effort)));
    }
    choices
}
