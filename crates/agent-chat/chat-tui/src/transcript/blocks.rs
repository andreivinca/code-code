//! What a conversation shows, in order: each turn's message, its work, folded once the turn
//! is done, its answer and its footer, as the desktop's timeline does.

use agent_chat_model::artifacts::published;
use agent_chat_model::background::LeftRunning;
use agent_chat_model::items::is_noise;
use agent_chat_model::spawned::starts_thread;
use agent_chat_model::outbox::Unsent;
use loft_client::model::ThreadModel;
use loft_protocol::{Item, ItemBody, ItemStatus, ToolKind};

/// The tools whose calls are what the agent asked, rather than a step of its work.
pub const QUESTION_TOOL: &str = "AskUserQuestion";
pub const PLAN_TOOL: &str = "ExitPlanMode";

/// How many of its last steps show while the agent works.
const LIVE_STEPS: usize = 3;

/// A part of the conversation that folds, scrolls and is drawn as one.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// What tells it from the others, the same however the conversation changes.
    pub key: String,
    /// How many agents and folds it is in.
    pub depth: u16,
    pub what: What,
}

/// The numbers are places in the model's items, turns and queue, and in what is not
/// confirmed.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Item(usize),
    /// Steps in a row under one line.
    Run { steps: Vec<usize>, open: bool },
    /// The room between steps and what comes after them.
    Gap,
    /// The work of a turn that is done, under one line.
    Work { turn: usize, open: bool },
    /// The turn runs.
    Working { turn: usize },
    Footer { turn: usize },
    /// Work the agent started goes on after its turn.
    LeftRunning,
    /// The agent's usage limit stopped the thread.
    Limit,
    Queued(usize),
    /// A message the host has not confirmed.
    Unsent(usize),
}

pub fn is_said(item: &Item) -> bool {
    matches!(item.body, ItemBody::UserMessage { .. })
}

/// Whether the item is a question or a plan of the agent's.
pub fn is_record(item: &Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { tool, .. } if tool == QUESTION_TOOL || tool == PLAN_TOOL)
}

pub fn is_subagent(item: &Item) -> bool {
    matches!(&item.body, ItemBody::ToolCall { tool_kind: ToolKind::Subagent, .. })
}

/// Whether the item is the agent starting another thread.
pub fn is_started_thread(item: &Item) -> bool {
    let went_well = !matches!(item.status, ItemStatus::Failed | ItemStatus::Declined);
    matches!(&item.body, ItemBody::ToolCall { tool, title, input, is_error: false, .. } if went_well && starts_thread(tool, title, input))
}

/// Whether the item is a step that folds with those beside it.
fn is_step(item: &Item) -> bool {
    match &item.body {
        ItemBody::Reasoning { .. } => true,
        ItemBody::ToolCall { .. } => !is_subagent(item) && !is_started_thread(item) && !is_record(item) && published(item).is_none(),
        _ => false,
    }
}

/// The key of the work of the turn `id`, once it is done.
pub fn work_key(id: &str) -> String {
    format!("work:{id}")
}

struct Builder<'a, F> {
    model: &'a ThreadModel,
    unsent: &'a [Unsent],
    /// Whether the part with a key is unfolded, given whether it is until the user folds it.
    is_open: F,
    blocks: Vec<Block>,
}

/// The blocks of `model`, then the messages `unsent`, unfolded where `is_open` says for their key, given whether they
/// are until the user folds them.
pub fn blocks(model: &ThreadModel, unsent: &[Unsent], is_open: impl Fn(&str, bool) -> bool) -> Vec<Block> {
    let mut builder = Builder { model, unsent, is_open, blocks: Vec::new() };
    let top: Vec<usize> = (0..model.items.len()).filter(|&ix| model.items[ix].parent_id.is_none() && !is_noise(&model.items[ix])).collect();
    for of_turn in top.chunk_by(|a, b| model.items[*a].turn_id.is_some() && model.items[*a].turn_id == model.items[*b].turn_id) {
        builder.add_turn(of_turn);
    }
    builder.add_end();
    builder.blocks
}

impl<F: Fn(&str, bool) -> bool> Builder<'_, F> {
    fn add(&mut self, key: impl Into<String>, depth: u16, what: What) {
        self.blocks.push(Block { key: key.into(), depth, what });
    }

    fn add_turn(&mut self, items: &[usize]) {
        let model = self.model;
        let body = |ix: usize| &model.items[ix].body;
        let turn = model.items[items[0]].turn_id.as_ref().and_then(|id| model.turns.iter().position(|turn| turn.id == *id));
        let Some(turn) = turn else {
            return self.add_work(items, 0, false);
        };
        let opening = items.iter().take_while(|&&ix| matches!(body(ix), ItemBody::UserMessage { .. } | ItemBody::Handoff { .. } | ItemBody::ContextSummary { .. })).count();
        let (opening, rest) = items.split_at(opening);
        self.add_work(opening, 0, false);
        let id = &model.turns[turn].id.0;
        if !model.turns[turn].status.is_terminal() {
            self.add_work(rest, 0, true);
            return self.add(format!("working:{id}"), 0, What::Working { turn });
        }
        // A turn that ends on a notice and no reply (a compaction) has that for its answer.
        let answer = rest.iter().rposition(|&ix| matches!(body(ix), ItemBody::AssistantMessage { .. }));
        let notice = || rest.len().checked_sub(1).filter(|&last| matches!(body(rest[last]), ItemBody::Notice { .. }));
        let (work, answer) = rest.split_at(answer.or_else(notice).unwrap_or(rest.len()));
        let (errors, work): (Vec<usize>, Vec<usize>) = work.iter().partition(|&&ix| matches!(body(ix), ItemBody::Error { .. }));
        if !work.is_empty() {
            let key = work_key(id);
            let open = (self.is_open)(&key, false);
            self.add(key, 0, What::Work { turn, open });
            match open {
                true => self.add_work(&work, 1, false),
                // What the user said along the way is part of the conversation.
                false => self.add_work(&work.into_iter().filter(|&ix| is_said(&model.items[ix])).collect::<Vec<_>>(), 0, false),
            }
        }
        self.add_work(&errors, 0, false);
        self.add_work(answer, 0, false);
        self.add(format!("footer:{id}"), 0, What::Footer { turn });
    }

    /// Add `items` one by one, the steps in a row folded; the last ones of a turn that runs,
    /// `live`, show the latest.
    fn add_work(&mut self, items: &[usize], depth: u16, live: bool) {
        let model = self.model;
        let runs: Vec<&[usize]> = items.chunk_by(|a, b| is_step(&model.items[*a]) && is_step(&model.items[*b])).collect();
        for (at, run) in runs.iter().enumerate() {
            let shown = match live && at + 1 == runs.len() {
                true => LIVE_STEPS,
                false => 0,
            };
            // A line for fewer than two steps says no less than the steps do.
            match run.len().saturating_sub(shown) {
                0 | 1 => self.add_items(run, depth),
                folded => {
                    let (folded, last) = run.split_at(folded);
                    self.add_run(folded, depth);
                    self.add_items(last, depth);
                }
            }
            // The row that says the agent works keeps that room itself.
            if shown == 0 && is_step(&model.items[run[0]]) {
                self.add(format!("gap:{}", model.items[run[0]].id), depth, What::Gap);
            }
        }
    }

    fn add_run(&mut self, steps: &[usize], depth: u16) {
        let key = format!("run:{}", self.model.items[steps[0]].id);
        let open = (self.is_open)(&key, false);
        self.add(key, depth, What::Run { steps: steps.to_vec(), open });
        if open {
            self.add_items(steps, depth + 1);
        }
    }

    fn add_items(&mut self, items: &[usize], depth: u16) {
        let model = self.model;
        for &ix in items {
            let id = &model.items[ix].id;
            self.add(id.0.clone(), depth, What::Item(ix));
            if is_subagent(&model.items[ix]) && (self.is_open)(&id.0, false) {
                let steps: Vec<usize> = (0..model.items.len()).filter(|&step| model.items[step].parent_id.as_ref() == Some(id) && !is_noise(&model.items[step])).collect();
                self.add_work(&steps, depth + 1, false);
            }
        }
    }

    fn add_end(&mut self) {
        let model = self.model;
        if LeftRunning::of(&model.thread).is_some() {
            self.add("left-running", 0, What::LeftRunning);
        }
        if model.thread.limit.is_some() && model.running_turn().is_none() {
            self.add("limit", 0, What::Limit);
        }
        for (ix, message) in model.queue.iter().enumerate() {
            self.add(format!("queued:{}", message.id), 0, What::Queued(ix));
        }
        for (ix, message) in self.unsent.iter().enumerate() {
            self.add(format!("unsent:{}", message.id), 0, What::Unsent(ix));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::tests::{conversation, said, step, thought, wrote};

    fn shown(model: &ThreadModel, open: &[&str]) -> Vec<String> {
        blocks(model, &[], |key, default| default || open.contains(&key)).into_iter().map(|block| format!("{}{}", " ".repeat(block.depth.into()), block.key)).collect()
    }

    #[test]
    fn the_work_of_a_turn_that_is_done_folds_around_what_was_said() {
        let items = vec![said("1", "go"), step("2"), thought("3"), wrote("4", "Looking"), said("5", "and this"), step("6"), wrote("7", "Done")];
        let model = conversation("completed", items);
        assert_eq!(shown(&model, &[]), ["1", "work:turn", "5", "7", "footer:turn"]);
        assert_eq!(shown(&model, &["work:turn"]), ["1", "work:turn", " run:2", " gap:2", " 4", " 5", " 6", " gap:6", "7", "footer:turn"]);
        assert_eq!(shown(&model, &["work:turn", "run:2"])[2..5], [" run:2", "  2", "  3"]);
    }

    #[test]
    fn a_turn_that_runs_shows_its_last_steps() {
        let items = vec![said("1", "go"), step("2"), step("3"), step("4"), step("5"), step("6")];
        assert_eq!(shown(&conversation("running", items.clone()), &[]), ["1", "run:2", "4", "5", "6", "working:turn"]);
        // One step more than those shown is as short as the line it would fold to.
        assert_eq!(shown(&conversation("running", items[..5].to_vec()), &[]), ["1", "2", "3", "4", "5", "working:turn"]);
    }
}
