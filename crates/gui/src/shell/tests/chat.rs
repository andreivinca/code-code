//! The Chat panel: its host's activity and failures, new threads, its width.

use super::*;

#[gpui_kit::test]
fn a_full_disk_warns_and_the_chat_recovers_without_another_message(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    // Fail the real host's transactions in this fixture's temporary database.
    // Streaming begins normally. Neither the final item nor the turn end fits.
    let db = rusqlite::Connection::open(Paths::new(fixture._home.path().join(".agent-chat")).db_file()).unwrap();
    db.execute_batch("CREATE TRIGGER full_disk BEFORE INSERT ON events
        WHEN (NEW.type = 'turn_updated' AND json_extract(NEW.payload, '$.turn.status') = 'completed')
          OR (NEW.type = 'item_upserted' AND json_extract(NEW.payload, '$.item.body.kind') = 'assistant_message'
              AND json_extract(NEW.payload, '$.item.status') = 'completed')
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;").unwrap();
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Answer".into(), cx)));
    fixture.until("a warning without pressing Stop", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| window.try_find("notice").is_some()).unwrap()
    });
    db.execute_batch("DROP TRIGGER full_disk").unwrap();
    fixture.until("the host retries the answer and turn end", cx, |_, cx| {
        let state = store.read(cx).selected_thread().unwrap();
        state.read(cx).model.as_ref().is_some_and(|model| {
            model.turns.len() == 1 && model.turns[0].status == TurnStatus::Completed
                && model.thread.status == loft_protocol::ThreadStatus::Idle
                && model.items.iter().any(|item| item.status == ItemStatus::Completed
                    && matches!(&item.body, ItemBody::AssistantMessage { text } if text == ANSWER))
        })
    });
    fixture.check_idle_chat(cx);
}

#[gpui_kit::test]
fn stop_resyncs_a_stale_chat_when_the_host_has_no_running_turn(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Answer".into(), cx)));
    let state = cx.update(|cx| store.read(cx).selected_thread().unwrap());
    let finished = |_: &Fixture, cx: &mut App| {
        state.read(cx).model.as_ref().is_some_and(|model| model.last_turn().is_some_and(|turn| turn.status == TurnStatus::Completed))
    };
    fixture.until("the agent finished", cx, finished);
    // The turn's checkpoint comes last, and would undo what is simulated below.
    fixture.until("the turn's checkpoint is taken", cx, |_, cx| {
        state.read(cx).model.as_ref().is_some_and(|model| model.last_turn().is_some_and(|turn| turn.checkpoint_after.is_some()))
    });
    // Simulate missing just the terminal event in the client's copy.
    state.update(cx, |state, cx| {
        let model = state.model.as_mut().unwrap();
        model.turns[0].status = TurnStatus::Running;
        model.thread.status = loft_protocol::ThreadStatus::Running;
        cx.notify();
    });
    fixture.click("stop", cx);
    fixture.until("the real final status is restored", cx, finished);
    fixture.check_idle_chat(cx);
}

#[gpui_kit::test]
fn new_thread_shortcut_from_the_composer_opens_another_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.click(format!("thread-composer-{first}"), cx);
    let keys = match cfg!(target_os = "macos") {
        true => "cmd-n",
        false => "ctrl-n",
    };
    cx.update_window(fixture.window, |_, window, cx| window.press(keys, cx)).unwrap();
    fixture.until("the shortcut opens a new thread", cx, |this, cx| {
        this.shows_new_thread(&this.app, cx) && this.chat_thread(&this.app, cx).is_some_and(|id| id != first)
    });
}

#[gpui_kit::test]
fn opening_a_workspace_preserves_the_width_of_chat(cx: &mut TestAppContext) {
    use crate::workspace::{NoticeAction, ThreadNotice};
    use gpui_kit::{px, size};

    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    cx.simulate_window_resize(fixture.window, size(px(1250.), px(900.)));
    let chat_bounds = |cx: &mut TestAppContext| {
        assert!(fixture.shows("chat-panel", cx));
        cx.update_window(fixture.window, |_, window, _| window.find("chat-panel").bounds()).unwrap()
    };
    for (editor, right) in [(false, true), (false, false), (true, true), (true, false)] {
        fixture.ide.update(|ide| {
            ide.change_window(|window| window.set_lead_panel_visible(true));
            ide.change_window(|window| window.set_editor_area_visible(editor));
            ide.change_window(|window| window.set_right_panel_visible(right));
        });
        let before = chat_bounds(cx);
        assert!(before.size.width > px(0.));
        let notice = ThreadNotice {
            title: "Opening this thread's workspace".into(),
            detail: "".into(),
            actions: vec![NoticeAction { label: "Open Original".into(), run: Rc::new(|_, _| {}) }],
        };
        fixture.update(cx, |shell, cx| {
            shell.notice = Some((Fixture::owner(&fixture.app), Rc::new(notice)));
            shell.show_notice(cx);
        });
        let during = chat_bounds(cx);
        assert_eq!(during.size.width, before.size.width, "editor={editor}, right={right}");
        assert_eq!(during.left(), before.left());
        cx.update_window(fixture.window, |_, window, _| {
            let action = window.find(("thread-notice-action", 0usize)).bounds();
            assert!(action.size.width > px(0.));
            assert!(action.right() <= window.viewport_size().width);
            if editor || right {
                assert_eq!(during, before);
                assert!(action.left() >= during.right());
            } else {
                assert!(action.top() >= during.bottom());
            }
        }).unwrap();
        fixture.update(cx, |shell, cx| {
            shell.notice = None;
            shell.show_notice(cx);
        });
        assert_eq!(chat_bounds(cx), before);
    }
}

/// A window tool can request a thread by ID. The host also knows other projects' IDs.
#[gpui_kit::test]
fn opening_another_projects_thread_never_subscribes_or_sends_to_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    let foreign = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
        agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap()
    });
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    fixture.until("the other project has a thread", cx, |_, cx| store.read(cx).workspace.threads.iter().any(|thread| thread.id == foreign));
    let ix = fixture.ide.read().active();
    fixture.ide.update(|ide| ide.show_chat(ix, Some(foreign.0.clone()))).unwrap();
    fixture.until("the IDE rejects the wrong project", cx, |this, cx| this.notice(cx).as_deref() == Some("This thread's workspace cannot be opened"));
    cx.update(|cx| {
        assert!(store.read(cx).selected.is_none());
        assert!(!store.read(cx).threads.contains_key(&foreign));
    });
    fixture.wait("no-thread", false, cx);
    cx.update(|cx| {
        store.update(cx, |store, cx| store.send_message(foreign.clone(), "Wrong project".into(), cx));
    });
    fixture.ide.update(|ide| ide.show_chat(ix, Some(own.0.clone()))).unwrap();
    fixture.until_both_show(&own, &fixture.app, cx);
    fixture.send(&own, cx);
    assert!(!fixture.thread(&foreign).is_started());
    assert_eq!(fixture.thread(&foreign).active_at_ms, None);
}

#[gpui_kit::test]
fn an_empty_thread_left_and_opened_again_at_once_stays_open(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    let opened_at = |cx: &App| store.read(cx).listed_threads().find(|thread| thread.id == id).and_then(|thread| thread.active_at_ms).unwrap_or_default();
    fixture.until("the host opened the thread", cx, |_, cx| opened_at(cx) > 0);
    let before = cx.update(|cx| opened_at(cx));
    std::thread::sleep(Duration::from_millis(2));
    cx.update(|cx| store.update(cx, |store, cx| {
        store.clear_selection(cx);
        store.select_thread(id.clone(), cx);
    }));
    fixture.until("the host closed the thread and opened it again", cx, |_, cx| opened_at(cx) > before);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(id.clone()));
    assert!(cx.update(|cx| fixture.shell.read(cx).chat.read(cx).is_visible()));
}

#[gpui_kit::test]
fn the_chat_header_shows_the_local_branch_once(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    fixture.until("the chat sees main", cx, |_, cx| store.read(cx).git().and_then(|git| git.branch.as_deref()) == Some("main"));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("thread-destination").label(), Some("main"));
        assert!(window.try_find("chat-close").is_none());
        assert!(window.try_find("thread-work").is_none());
    }).unwrap();
}

/// A thread of `project` that the agent of `parent` started with the message `text`.
fn started_by(fixture: &Fixture, parent: &ThreadId, project: &Path, text: &str) -> ThreadId {
    use code_code_chat::threads::{self, Chat, DEFAULT_AGENT, Message, NewThread, Start, Thread};

    let ix = fixture.ide.read().index_of(&Fixture::owner(project)).unwrap();
    let chat = Chat::of_project(&fixture.ide.read(), ix);
    let preparing = code_code_chat::bindings::prepare(&fixture.ide, ix, code_code_core::plugin::Requester::Agent, None, Default::default()).unwrap();
    let link = fixture.way.link().unwrap();
    let started = code_code_core::runtime::block_on(async {
        let new = NewThread::Project(Box::new(preparing.await.unwrap()));
        let start = Start { agent: DEFAULT_AGENT.into(), new, permission_mode: None, started_by: Some(parent.to_string()) };
        let message = Message { text: text.into(), attachments: Vec::new(), steer: false };
        threads::send(link, chat, Thread::New(start), message, Default::default()).await.unwrap()
    });
    ThreadId(started["thread_id"].as_str().unwrap().to_owned())
}

/// A title too long for the artifacts menu leaves its row as wide as the others, the mark of
/// a new one inside it.
#[gpui_kit::test]
fn a_long_title_stays_inside_the_artifacts_menu(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    let short = started_by(&fixture, &own, &fixture.app, "Tidy");
    let long = started_by(&fixture, &own, &fixture.app, &"Tidy every note of the folder ".repeat(4));
    let row = |id: &ThreadId| gpui_kit::SharedString::from(format!("work-thread-{id}"));
    fixture.until("the button counts both threads", cx, |this, cx| {
        cx.update_window(this.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("thread-work").is_some()
        }).unwrap()
    });
    fixture.click("thread-work", cx);
    fixture.until("the menu lists both", cx, |this, cx| {
        cx.update_window(this.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(row(&short)).is_some() && window.try_find(row(&long)).is_some()
        }).unwrap()
    });
    cx.update_window(fixture.window, |_, window, _| {
        let (short, long) = (window.find(row(&short)).bounds(), window.find(row(&long)).bounds());
        let title = window.find("work-section-Threads").bounds();
        assert!(title.bottom() <= short.top() && title.right() <= short.right(), "the count is not over its threads");
        assert_eq!((short.left(), short.right()), (long.left(), long.right()));
        assert!(long.size.width <= gpui_kit::px(420.), "the menu is {:?} wide", long.size.width);
    }).unwrap();
}

/// What the agent left running shows under its answer and in the artifacts menu, which shows
/// its call and stops it.
#[gpui_kit::test]
fn a_command_left_running_is_listed_and_stopped_from_the_artifacts_menu(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    fixture.say(&own, LEAVE_SERVER, cx);
    let task = fixture.thread(&own).background_tasks.remove(0);
    let row = gpui_kit::SharedString::from(format!("work-task-{SERVER}"));

    fixture.click("left-running", cx);
    fixture.click(row.clone(), cx);
    fixture.wait(row.clone(), true, cx);
    let state = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap().read(cx).selected_thread().unwrap());
    let call = task.item_id.unwrap();
    assert!(cx.update(|cx| state.read(cx).is_expanded(&call, false)), "its call is open in the conversation");

    fixture.click("thread-work", cx);
    fixture.click(gpui_kit::SharedString::from(format!("stop-task-{SERVER}")), cx);
    fixture.until("the server is stopped", cx, |this, _| this.thread(&own).background_tasks.is_empty());
    fixture.wait("left-running", true, cx);
    assert!(fixture.shows(row, cx), "the menu stays open, its row saying it ended");
}

/// A thread the agent started in another project shows as a card that opens it there.
#[gpui_kit::test]
fn a_thread_started_in_another_project_opens_in_that_projects_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    let started = started_by(&fixture, &own, &fixture.notes, "Tidy the notes");
    assert_eq!(fixture.thread(&started).parent.map(|parent| parent.thread_id), Some(own.clone()));

    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(own.clone(), format!("{START_THREAD}{started}"), cx)));
    let mut card = None;
    let state = cx.update(|cx| store.read(cx).selected_thread().unwrap());
    fixture.until("the agent started the thread", cx, |_, cx| {
        state.read(cx).model.as_ref().is_some_and(|model| model.items.iter().any(|item| matches!(&item.body, ItemBody::ToolCall { output: Some(_), .. })))
    });
    cx.update(|cx| {
        let items = &state.read(cx).model.as_ref().unwrap().items;
        card = items.iter().find(|item| matches!(item.body, ItemBody::ToolCall { .. })).map(|item| gpui_kit::SharedString::from(format!("spawned-{}", item.id)));
    });
    fixture.click(card.unwrap(), cx);
    fixture.until("the other project shows with the thread", cx, |this, cx| this.chat_thread(&this.notes, cx).as_ref() == Some(&started) && this.shown_dir().as_ref() == Some(&this.notes));
}

/// `/btw` asks its question in a thread under the one shown, and shows it; another one from
/// there goes to the same thread.
#[gpui_kit::test]
fn side_questions_go_to_one_thread_under_the_one_shown(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let about = fixture.new_thread(cx);
    fixture.send(&about, cx);
    let ask = |question: &str, cx: &mut TestAppContext| {
        fixture.click(gpui_kit::SharedString::from(format!("thread-composer-{about}")), cx);
        cx.update_window(fixture.window, |_, window, cx| {
            window.input(question, cx);
            window.press("enter", cx);
        }).unwrap();
    };
    let asked_in = |questions: usize, cx: &mut TestAppContext| {
        fixture.until("the question is answered in another thread", cx, |this, cx| {
            let Some(aside) = this.chat_thread(&this.app, cx).filter(|shown| *shown != about) else {
                return false;
            };
            let state = this.store(&this.app, cx).and_then(|store| store.read(cx).selected_thread());
            let answers = state.and_then(|state| state.read(cx).model.as_ref().map(|model| model.items.iter().filter(|item| matches!(item.body, ItemBody::AssistantMessage { .. })).count()));
            this.thread(&aside).aside_of() == Some(&about) && answers == Some(questions)
        });
        cx.update(|cx| fixture.chat_thread(&fixture.app, cx)).unwrap()
    };

    ask("/btw Why a mutex?", cx);
    let aside = asked_in(1, cx);
    let ix = fixture.ide.read().active().unwrap();
    let row = |id: &ThreadId| format!("thread-row-{ix}-{id}");
    fixture.until_on_branch(&row(&about), &row(&aside), cx);

    fixture.click(gpui_kit::SharedString::from(row(&about)), cx);
    fixture.until_both_show(&about, &fixture.app, cx);
    ask("/btw And here?", cx);
    assert_eq!(asked_in(2, cx), aside);
}

/// The chat's own commands do what its buttons do.
#[gpui_kit::test]
fn the_chats_commands_open_what_its_buttons_do(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let own = fixture.new_thread(cx);
    fixture.send(&own, cx);
    fixture.until_both_show(&own, &fixture.app, cx);
    started_by(&fixture, &own, &fixture.app, "Tidy");
    fixture.wait("thread-work", false, cx);
    let run = |command: &str, cx: &mut TestAppContext| {
        fixture.click(gpui_kit::SharedString::from(format!("thread-composer-{own}")), cx);
        cx.update_window(fixture.window, |_, window, cx| {
            window.input(command, cx);
            window.press("escape", cx);
            window.press("enter", cx);
        }).unwrap();
    };
    let opened = [
        ("/model", "model-settings"),
        ("/effort", "model-settings"),
        ("/mode", "model-settings"),
        ("/usage", "usage-panel"),
        ("/artifacts", "work-section-Threads"),
        ("/threads", "thread-search"),
    ];
    for (command, shown) in opened {
        run(command, cx);
        fixture.wait(shown, false, cx);
        cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
        fixture.wait(shown, true, cx);
    }

    run("/diff", cx);
    fixture.until("the changes show", cx, |this, _| this.ide.read().window().right_panel_tab() == code_code_core::state::RightPanelTab::Changes);
    run("/rename Fix the build", cx);
    fixture.until("the thread has its name", cx, |this, _| this.thread(&own).title == "Fix the build");
    run("/new", cx);
    fixture.until("a new thread shows", cx, |this, cx| this.chat_thread(&this.app, cx).is_some_and(|shown| shown != own && !this.thread(&shown).is_started()));
}
