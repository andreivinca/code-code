//! The thread the user asks their side questions about another in (`/btw`): a fork of that
//! one, under it, so the questions neither stop its agent nor stay in its conversation.
//! Every question about a thread goes to the same one.

use std::sync::Arc;

use loft_protocol::{
    ErrorBody, ErrorCode, Event, ForkKind, HandoffStrategy, Item, ItemBody, ItemId, ItemStatus,
    Response, Thread, ThreadId, ThreadParent, ThreadStatus, Turn,
};
use loft_store::now_ms;

use crate::handoff::{self, HandoffInput};
use crate::thread::{ThreadCmd, native_session};
use crate::{Core, CoreResult};

impl Core {
    /// The thread the user asks their side questions about `id` in, open: `id` itself when
    /// it is one, else the one made before, else a new one.
    pub(crate) async fn open_aside(self: &Arc<Self>, id: &ThreadId) -> CoreResult<Response> {
        let _creating = self.creating.lock().await;
        let (about, threads) = self.with_store(|s| Ok((s.thread(id)?, s.threads()?)))?;
        let about = about.ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "thread not found"))?;
        if about.aside_of().is_some() {
            return Ok(Response::Thread { thread: about });
        }
        let made = threads
            .into_iter()
            .find(|thread| thread.aside_of() == Some(id) && thread.status != ThreadStatus::Archived);
        let Some(aside) = made else {
            return self.make_aside(&about);
        };
        self.reopen(&aside).await?;
        Ok(Response::Thread { thread: aside })
    }

    /// Open `thread` unless it is open.
    pub(crate) async fn reopen(self: &Arc<Self>, thread: &Thread) -> CoreResult<()> {
        if thread.shared_activity(now_ms()) != Some(true) {
            self.thread_call(&thread.id, |reply| ThreadCmd::Open {
                import: false,
                reply,
            })
            .await?;
        }
        Ok(())
    }

    /// A fork of `about`, working where it does as it is set to: its agent's own fork when
    /// it has one, else a new conversation that starts with what was said.
    fn make_aside(&self, about: &Thread) -> CoreResult<Response> {
        if !about.is_started() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "Nothing was said in this thread yet: ask your question in it.",
            ));
        }
        let (turns, items) = self.with_store(|s| Ok((s.turns(&about.id)?, s.items(&about.id)?)))?;
        let forks = self.forks_natively(about, turns.last());
        let kind = if forks { ForkKind::Native } else { ForkKind::Handoff };
        let parent = ThreadParent {
            thread_id: about.id.clone(),
            turn_id: None,
            kind,
            detached: false,
            aside: true,
        };
        let thread = child_of(about, parent);
        let now = thread.created_at_ms;
        let mut events = vec![Event::ThreadCreated {
            thread: thread.clone(),
        }];
        if kind == ForkKind::Handoff {
            events.push(Event::ItemUpserted {
                item: Item {
                    id: ItemId::new(),
                    thread_id: thread.id.clone(),
                    turn_id: None,
                    ordinal: 0,
                    status: ItemStatus::Completed,
                    body: ItemBody::ContextSummary {
                        text: said_in(about, &turns, &items),
                    },
                    updated_at_ms: now,
                    parent_id: None,
                    started_at_ms: None,
                },
            });
        }
        self.commit(events)?;
        Ok(Response::Thread { thread })
    }

    /// Whether the agent of `about` can fork its own session of it, which knows all that was
    /// said: not when `last`, its last turn, was another agent's.
    fn forks_natively(&self, about: &Thread, last: Option<&Turn>) -> bool {
        let forks = self
            .harness(&about.harness)
            .is_some_and(|harness| harness.capabilities().native_fork);
        let took_last = last
            .and_then(|turn| turn.harness.as_ref())
            .is_none_or(|harness| *harness == about.harness);
        forks && took_last && native_session(about, &about.harness).is_some()
    }
}

/// A new thread under `about`, as `parent` says, where nothing was said yet: it works where
/// `about` does, as it is set to.
pub(crate) fn child_of(about: &Thread, parent: ThreadParent) -> Thread {
    let now = now_ms();
    Thread {
        id: ThreadId::new(),
        title: "New thread".into(),
        native_session_id: None,
        harness_sessions: Default::default(),
        status: ThreadStatus::Idle,
        created_at_ms: now,
        updated_at_ms: now,
        active_at_ms: Some(now),
        closed_with: Vec::new(),
        started_at_ms: None,
        parent: Some(parent),
        ide_binding: about.ide_binding.clone().map(|mut binding| {
            binding.request_id = uuid::Uuid::new_v4().to_string();
            binding
        }),
        draft: None,
        waiting_on: Vec::new(),
        waits_for_threads: Vec::new(),
        background_tasks: Vec::new(),
        limit: None,
        automation_id: None,
        pull_request: None,
        landed: false,
        suggestion: None,
        handover: None,
        seen_branch: None,
        dropped_messages: Vec::new(),
        tests: None,
        ..about.clone()
    }
}

/// What was said in `about`, for an agent that was not there.
fn said_in(about: &Thread, turns: &[Turn], items: &[Item]) -> String {
    let covered: Vec<&Turn> = turns.iter().collect();
    let prepared = handoff::prepare_handoff(HandoffInput {
        thread_id: &about.id,
        strategy: HandoffStrategy::Full,
        covered_turns: &covered,
        items,
        fallback_harness: &about.harness,
        include_inherited: true,
        min_unturned_ordinal: 0,
        budget: handoff::handoff_budget(handoff::handoff_token_cap(), "", &[], None, None),
    });
    prepared.context.inline
}

/// What the agent of `thread` is told with its first message, when `thread` is a new one for
/// side questions.
pub(crate) fn opening_note(thread: &Thread) -> Option<String> {
    let about = thread.aside_of().filter(|_| !thread.is_started())?;
    Some(format!(
        "[code-code: this is a side thread, which starts with the conversation of the thread {about}. The agent of that thread goes on with its work, in the same folder. Do not continue that work here: answer what the user asks below, and change files only if they ask you to. When an answer depends on what happened there since, read it with get_chat_thread (thread \"{about}\", transcript \"summary\").]"
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use loft_harness::{
        Capabilities, Harness, HarnessEvent, SessionCommand, SessionConfig, SessionEnds,
        SessionHandle,
    };
    use loft_protocol::{HarnessId, Request, ThreadActivity, TurnStatus};
    use tokio::sync::mpsc;

    use super::*;
    use crate::CoreOptions;

    /// An agent the test plays, which can fork its sessions or not.
    struct Agent {
        forks: bool,
        opened: mpsc::UnboundedSender<(SessionConfig, SessionEnds)>,
    }

    impl Harness for Agent {
        fn id(&self) -> HarnessId {
            HarnessId(HarnessId::FAKE.into())
        }

        fn capabilities(&self) -> Capabilities {
            Capabilities {
                client_session_id: true,
                native_fork: self.forks,
                ..Default::default()
            }
        }

        fn open_session(&self, config: SessionConfig) -> anyhow::Result<SessionHandle> {
            let (handle, ends) = SessionHandle::pair();
            self.opened.send((config, ends)).unwrap();
            Ok(handle)
        }
    }

    pub(crate) struct Host {
        pub(crate) core: Arc<Core>,
        opened: mpsc::UnboundedReceiver<(SessionConfig, SessionEnds)>,
        _dir: tempfile::TempDir,
    }

    impl Host {
        pub(crate) fn new(forks: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut opts = CoreOptions {
                chats_dir: dir.path().into(),
                ..Default::default()
            };
            opts.config.titles.generate = false;
            let (sender, opened) = mpsc::unbounded_channel();
            let agent = Arc::new(Agent {
                forks,
                opened: sender,
            });
            let store = loft_store::Store::open_in_memory().unwrap();
            Self {
                core: Core::new(store, vec![agent], opts),
                opened,
                _dir: dir,
            }
        }

        pub(crate) async fn ask(&self, request: Request) -> CoreResult<Response> {
            self.core.handle(request).await
        }

        pub(crate) async fn thread(&self) -> Thread {
            let harness = HarnessId(HarnessId::FAKE.into());
            made(self.ask(Request::CreateChat { harness }).await)
        }

        async fn aside(&self, about: &Thread) -> Thread {
            let thread_id = about.id.clone();
            made(self.ask(Request::OpenAside { thread_id }).await)
        }

        fn kept(&self, thread: &Thread) -> Thread {
            self.core.with_store(|s| s.thread(&thread.id)).unwrap().unwrap()
        }

        /// Say `text` in `thread`, whose agent starts for it: how, the prompt it got, and
        /// its end of the session.
        async fn say(&mut self, thread: &Thread, text: &str) -> (SessionConfig, String, SessionEnds) {
            let request = Request::Enqueue {
                thread_id: thread.id.clone(),
                text: text.into(),
                attachments: vec![],
            };
            self.ask(request).await.unwrap();
            let opened = tokio::time::timeout(Duration::from_secs(5), self.opened.recv());
            let (config, mut ends) = opened.await.unwrap().unwrap();
            loop {
                let told = tokio::time::timeout(Duration::from_secs(5), ends.commands.recv());
                if let SessionCommand::StartTurn(input) = told.await.unwrap().unwrap() {
                    return (config, input.prompt_text().into_owned(), ends);
                }
            }
        }
    }

    fn made(answer: CoreResult<Response>) -> Thread {
        let Ok(Response::Thread { thread }) = answer else {
            panic!("no thread: {answer:?}");
        };
        thread
    }

    #[tokio::test]
    async fn an_aside_forks_the_agents_session_and_leaves_its_turn_alone() {
        let mut host = Host::new(true);
        let about = host.thread().await;
        let (_, _, mut working) = host.say(&about, "Fix the build").await;
        let aside = host.aside(&about).await;
        assert_eq!((aside.aside_of(), &aside.cwd), (Some(&about.id), &about.cwd));

        let (config, prompt, _asked) = host.say(&aside, "Why a mutex?").await;
        assert_eq!(config.fork_from, host.kept(&about).native_session_id);
        assert_eq!(prompt, format!("{}\n\nWhy a mutex?", opening_note(&aside).unwrap()));
        assert_eq!(host.kept(&about).status, ThreadStatus::Running);

        let interrupted = Request::Interrupt { thread_id: about.id.clone(), send_held: false };
        host.ask(interrupted).await.unwrap();
        assert!(matches!(working.commands.recv().await, Some(SessionCommand::Interrupt | SessionCommand::Query { .. })));
        assert_eq!(host.kept(&aside).status, ThreadStatus::Running);
    }

    #[tokio::test]
    async fn every_question_about_a_thread_goes_to_the_same_aside() {
        let mut host = Host::new(true);
        let about = host.thread().await;
        let (_, _, _working) = host.say(&about, "Fix the build").await;
        let aside = host.aside(&about).await;
        assert_eq!(host.aside(&about).await.id, aside.id);
        assert_eq!(host.aside(&aside).await.id, aside.id, "one asked in it stays in it");

        let close = Request::SetThreadActive {
            thread_id: aside.id.clone(),
            activity: ThreadActivity::Close,
            stop: false,
        };
        host.ask(close).await.unwrap();
        assert_eq!(host.aside(&about).await.id, aside.id);
        assert_eq!(host.kept(&aside).shared_activity(now_ms()), Some(true), "it opens again");
    }

    #[tokio::test]
    async fn an_aside_is_listed_with_the_threads_started_from_the_one_it_is_about() {
        let mut host = Host::new(true);
        let about = host.thread().await;
        let (_, _, _working) = host.say(&about, "Fix the build").await;
        let aside = host.aside(&about).await;
        let started = host.thread().await;
        let under = Request::SetThreadParent {
            thread_id: started.id.clone(),
            parent: aside.id.clone(),
        };
        host.ask(under).await.unwrap();

        let list = Request::ListSpawnedThreads { thread_id: about.id };
        let Ok(Response::Json { value }) = host.ask(list).await else {
            panic!("no list");
        };
        assert_eq!((&value[0]["thread_id"], &value[0]["aside"]), (&aside.id.as_str().into(), &true.into()));
        let under_it = &value[0]["spawned"][0];
        assert_eq!((&under_it["thread_id"], &under_it["aside"]), (&started.id.as_str().into(), &false.into()));
    }

    #[tokio::test]
    async fn closing_a_thread_closes_all_under_it_in_one_change() {
        let mut host = Host::new(true);
        let about = host.thread().await;
        let (_, _, mut working) = host.say(&about, "Fix the build").await;
        let aside = host.aside(&about).await;
        let (_, _, mut asked) = host.say(&aside, "Why a mutex?").await;
        let started = host.thread().await;
        let under = Request::SetThreadParent {
            thread_id: started.id.clone(),
            parent: aside.id.clone(),
        };
        host.ask(under).await.unwrap();
        let (_, _, _started) = host.say(&started, "Look").await;
        let other = host.thread().await;
        let (_, _, _other) = host.say(&other, "Go on").await;

        let mut bus = host.core.subscribe();
        let close = Request::SetThreadActive {
            thread_id: about.id.clone(),
            activity: ThreadActivity::Close,
            stop: true,
        };
        host.ask(close).await.unwrap();
        let mut closed = Vec::new();
        while closed.len() < 3 {
            let crate::BusMsg::Event(change) = bus.recv().await.unwrap() else {
                continue;
            };
            let Event::ThreadUpdated { thread } = &change.event else {
                panic!("something else changed before all closed: {change:?}");
            };
            assert_eq!((thread.active_at_ms, thread.closed_with.len()), (Some(0), 2));
            closed.push(thread.id.clone());
        }
        assert_eq!(closed, [about.id.clone(), aside.id.clone(), started.id.clone()]);
        for ends in [&mut working, &mut asked] {
            assert!(matches!(ends.commands.recv().await, Some(SessionCommand::Interrupt | SessionCommand::Query { .. })));
        }
        for thread in [&about, &aside, &started] {
            assert_eq!(host.kept(thread).status, ThreadStatus::Idle);
        }
        assert_eq!(host.kept(&other).shared_activity(now_ms()), Some(true));
    }

    #[tokio::test]
    async fn an_agent_that_cannot_fork_is_told_what_was_said() {
        let mut host = Host::new(false);
        let about = host.thread().await;
        let (_, _, session) = host.say(&about, "Fix the build").await;
        session.emit(HarnessEvent::TurnCompleted {
            status: TurnStatus::Completed,
            usage: None,
            error: None,
        });
        let aside = host.aside(&about).await;
        let (config, prompt, _asked) = host.say(&aside, "Why a mutex?").await;
        assert_eq!(config.fork_from, None);
        assert!(prompt.contains("Fix the build"), "{prompt}");
        assert!(prompt.ends_with(&format!("{}\n\nWhy a mutex?", opening_note(&aside).unwrap())), "{prompt}");
    }

    #[tokio::test]
    async fn a_thread_nothing_was_said_in_has_no_aside() {
        let host = Host::new(true);
        let thread_id = host.thread().await.id;
        let refused = host.ask(Request::OpenAside { thread_id }).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
    }
}
