//! Switching between the threads of every project: the title bar's dots and list, Ctrl+Tab,
//! the command palette.

use super::*;

#[gpui_kit::test]
fn the_title_bar_tracks_working_agents_with_projects_hidden(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(false)));
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    assert!(!fixture.shows("working-agents", cx));
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(id.clone(), "Wait for interrupt".into(), cx)));
    let count = |this: &Fixture, cx: &mut App| this.shell.read(cx).threads.read(cx).working(cx);
    fixture.until("one agent working", cx, |this, cx| count(this, cx) == 1);
    let current_dot = |cx: &mut App| {
        let rows = fixture.shell.read(cx).threads.read(cx).rows(agent_chat_ui::active::ThreadSet::Active, cx);
        assert_eq!(rows[0].dot.id, id);
        assert!(rows[0].dot.state.shown);
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let button = window.find("active-threads").bounds().scale(window.scale_factor());
            let foreground = agent_chat_ui::theme::Palette::of(cx).foreground;
            assert!(!window.painted_quads().iter().any(|q| {
                button.contains(&q.bounds.center()) && q.border_color == foreground && q.border_widths.left.0 > 0.
            }), "unexpected selection ring while {:?}", rows[0].dot.state.status);
        }).unwrap();
        rows[0].dot.state.status
    };
    assert_eq!(cx.update(current_dot), loft_protocol::ThreadStatus::Running);
    assert!(!fixture.shows(fixture.project_row(&fixture.app), cx));
    assert!(fixture.shows("working-agents", cx));
    let check_position = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let count = window.find("working-agents").bounds();
            let dots = window.find("active-threads").bounds();
            let gap = dots.left() - count.right();
            assert!(gap >= gpui_kit::px(0.) && gap <= gpui_kit::px(16.), "unexpected gap {gap:?}");
            assert!((count.center().y - dots.center().y).abs() <= gpui_kit::px(1.));
        }).unwrap();
    };
    check_position(cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.ide.update(|ide| ide.change_window(|window| window.set_lead_panel_visible(false)));
    cx.run_until_parked();
    check_position(cx);
    cx.update(|cx| store.update(cx, |store, cx| store.interrupt(id.clone(), cx)));
    fixture.until("no agents working", cx, |this, cx| count(this, cx) == 0);
    assert_eq!(cx.update(current_dot), loft_protocol::ThreadStatus::Idle);
    assert!(!fixture.shows("working-agents", cx));
}

#[gpui_kit::test]
fn a_thread_picked_from_the_dots_shows_in_the_chat_at_once_and_its_workspace_below(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.show_active_threads(cx);
    let row = format!("active-{first}");
    assert!(fixture.shows(row.clone(), cx));
    cx.update_window(fixture.window, |_, window, cx| window.click(row, cx)).unwrap();
    let shown = cx.update(|cx| fixture.chat_thread(&fixture.app, cx));
    assert_eq!(shown.as_ref(), Some(&first), "the chat showed another thread while its workspace opened");
    fixture.until_both_show(&first, &worktree, cx);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

#[gpui_kit::test]
fn the_last_thread_picked_wins_however_quickly_they_are_picked(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, _, second) = fixture.two_threads(cx);
    for _ in 0..3 {
        fixture.show_active_threads(cx);
        let rows = [format!("active-{first}"), format!("active-{second}")];
        for row in &rows {
            assert!(fixture.shows(row.clone(), cx));
        }
        cx.update_window(fixture.window, |_, window, cx| {
            window.click(rows[0].clone(), cx);
            let view = fixture.shell.read(cx).chat.read(cx).chats[&Fixture::owner(&fixture.app)].view.clone();
            view.update(cx, |view, cx| view.open_listed(second.clone(), cx));
        })
        .unwrap();
        fixture.until_both_show(&second, &fixture.app, cx);
        std::thread::sleep(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(fixture.ide_thread().as_deref(), Some(second.0.as_str()), "a slower answer for the first thread took the IDE");
        assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.app.as_path()));
    }
}

#[gpui_kit::test]
fn the_title_switch_spans_projects_and_creates_in_the_last_thread_project(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    assert!(!fixture.shows("show-threads", cx));
    assert!(!fixture.shows("threads-list", cx));
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.click(fixture.project_row(&fixture.notes), cx);
    fixture.until("notes with no chat open", cx, |this, _| this.shown_dir().as_deref() == Some(this.notes.as_path()));
    assert!(!fixture.shows("closed-chat-threads", cx));
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(false)));
    fixture.show_active_threads(cx);
    assert!(fixture.shows(format!("active-{first}"), cx));
    cx.update_window(fixture.window, |_, window, _| {
        assert!(window.find("active-threads").bounds().right() <= window.find("new-thread-button").bounds().left());
    }).unwrap();
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_none());
    fixture.ide.update(|ide| ide.change_window(|window| window.set_projects_panel_visible(true)));
    fixture.click(fixture.project_row(&fixture.notes), cx);
    let another = fixture.new_thread(cx);
    fixture.until_both_show(&another, &fixture.app, cx);
    let notes = fixture.ide.read().index_of(&Fixture::owner(&fixture.notes)).unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.hover(("project", notes), cx)).unwrap();
    fixture.click(("project-new-thread", notes), cx);
    fixture.until("a new thread in notes", cx, |this, cx| this.chat_thread(&this.notes, cx).is_some());
    let second = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    fixture.show_active_threads(cx);
    let assert_above = |newer: &ThreadId, older: &ThreadId, cx: &mut TestAppContext| {
        assert!(fixture.shows(format!("active-{newer}"), cx));
        cx.update_window(fixture.window, |_, window, _| {
            let top = |id: &ThreadId| window.find(format!("active-{id}")).bounds().top();
            assert!(top(newer) < top(older));
        }).unwrap();
    };
    assert_above(&second, &first, cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_some());
    fixture.show_active_threads(cx);
    assert_above(&first, &second, cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until("the notes thread and its project", cx, |this, cx| {
        this.shown_dir().as_deref() == Some(this.notes.as_path()) && this.chat_thread(&this.notes, cx).as_ref() == Some(&second)
    });
}

#[gpui_kit::test]
fn closing_the_last_thread_of_a_project_shows_the_next_of_another(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.show_chat_of(&fixture.notes, cx);
    fixture.until("notes starts a thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    let last = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{last}"), cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_some(), "the Chat panel was hidden");
    fixture.until("the thread closes on the host", cx, |this, _| this.thread(&last).active_at_ms == Some(0));
    fixture.until_both_show(&first, &fixture.app, cx);

    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{first}"), cx);
    fixture.until("closing the last thread of all hides Chat", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn the_global_switch_closes_background_and_last_threads_without_showing_history(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.show_chat_of(&fixture.notes, cx);
    fixture.until("notes starts a thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    let initial = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    let ix = fixture.ide.read().active().unwrap();
    cx.update_window(fixture.window, |_, window, cx| window.hover(("project", ix), cx)).unwrap();
    fixture.click(("project-new-thread", ix), cx);
    fixture.until("plus starts another notes thread", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx) && this.chat_thread(&this.notes, cx).as_ref() != Some(&initial)
    });
    let current = cx.update(|cx| fixture.chat_thread(&fixture.notes, cx).unwrap());
    fixture.show_active_threads(cx);
    fixture.click("close-idle", cx);
    fixture.until("idle app thread closed", cx, |this, _| this.thread(&first).active_at_ms == Some(0));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.notes, cx)), Some(current.clone()));
    assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.notes.as_path()));
    let notes_threads = |cx: &mut App| fixture.store(&fixture.notes, cx).unwrap().read(cx).listed_threads().count();
    let before = cx.update(notes_threads);
    fixture.click(format!("close-active-{current}"), cx);
    fixture.until("closing the last notes thread hides Chat", cx, |this, cx| this.shows_files_only(&this.notes, cx));
    assert_eq!(cx.update(notes_threads), before);
    assert!(!cx.update(|cx| fixture.shell.read(cx).chat.read(cx).is_visible()));
    assert!(!fixture.shows("threads-list", cx));
    assert!(fixture.shows("new-thread-button", cx));
    fixture.click(fixture.project_row(&fixture.app), cx);
    fixture.until("browsing app leaves Chat hidden", cx, |this, _| this.shown_dir().as_ref() == Some(&this.app) && this.ide.read().chat_shown().is_none());
    fixture.click("new-thread-button", cx);
    fixture.until("plus shows Chat with a new thread", cx, |this, cx| {
        this.shows_new_thread(&this.notes, cx) && this.chat_thread(&this.notes, cx).as_ref() != Some(&current)
    });
    assert_eq!(cx.update(notes_threads), before + 1);
    fixture.show_chat_of(&fixture.app, cx);
    fixture.reopen_shown(&first, cx);
    fixture.until_both_show(&first, &fixture.app, cx);
}

#[gpui_kit::test]
fn ctrl_tab_previews_active_threads_until_control_is_released(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    let hold = |modifiers, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(modifiers, cx)).unwrap();
    };
    let tab = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.key_down("tab", false, cx);
            window.key_up("tab", cx);
        }).unwrap();
        assert!(fixture.shows("thread-palette", cx));
    };
    let release = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(Modifiers::default(), cx)).unwrap();
        assert!(!fixture.shows("thread-palette", cx));
    };
    hold(Modifiers::control(), cx);
    tab(cx);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third.clone()));
    tab(cx);
    hold(Modifiers::control_shift(), cx);
    tab(cx);
    cx.update_window(fixture.window, |_, window, cx| window.change_modifiers(Modifiers::control(), cx)).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third.clone()));
    release(cx);
    fixture.until_both_show(&second, &fixture.app, cx);

    hold(Modifiers::control_shift(), cx);
    tab(cx);
    release(cx);
    fixture.until_both_show(&first, &worktree, cx);

    hold(Modifiers::control(), cx);
    tab(cx);
    cx.update_window(fixture.window, |_, window, cx| window.press("escape", cx)).unwrap();
    release(cx);
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(first));
}

#[gpui_kit::test]
fn ctrl_tab_repeats_until_control_is_released_before_tab(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    let third = fixture.new_thread(cx);
    fixture.until_both_show(&third, &fixture.app, cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::control(), cx);
        window.key_down("tab", false, cx);
        window.key_down("tab", true, cx);
    }).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert_eq!(cx.update(|cx| fixture.chat_thread(&fixture.app, cx)), Some(third));
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::default(), cx);
        // Wayland repeats can carry the modifiers of the original press.
        window.key_down("ctrl-tab", true, cx);
        window.key_up("tab", cx);
    }).unwrap();
    assert!(!fixture.shows("thread-palette", cx));
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn ctrl_tab_switches_projects_without_revealing_hidden_chat(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let first = fixture.new_thread(cx);
    fixture.until_both_show(&first, &fixture.app, cx);
    fixture.send(&first, cx);
    fixture.show_chat_of(&fixture.notes, cx);
    fixture.until("notes starts a thread", cx, |this, cx| this.shows_new_thread(&this.notes, cx));
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    cx.update_window(fixture.window, |_, window, cx| {
        window.change_modifiers(Modifiers::control(), cx);
        window.key_down("tab", false, cx);
        window.key_up("tab", cx);
        assert!(window.try_find("thread-palette").is_some());
        assert_eq!(fixture.shown_dir().as_deref(), Some(fixture.notes.as_path()));
        window.change_modifiers(Modifiers::default(), cx);
    }).unwrap();
    fixture.until_both_show(&first, &fixture.app, cx);
    assert!(fixture.ide.read().chat_shown().is_none());
}

#[gpui_kit::test]
fn the_command_palette_opens_thread_search(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    let command = cx.update_window(fixture.window, |_, window, cx| {
        window.press(if cfg!(target_os = "macos") {
            "cmd-shift-p"
        } else {
            "ctrl-shift-p"
        }, cx);
        let bounds = window.find("command").bounds();
        window.input("Switch Threads", cx);
        window.press("enter", cx);
        bounds
    }).unwrap();
    assert!(fixture.shows("thread-palette", cx));
    assert!(fixture.shows(format!("active-{first}"), cx));
    assert!(fixture.shows(format!("active-{second}"), cx));
    cx.update_window(fixture.window, |_, window, cx| {
        let search = window.find("thread-search").bounds();
        assert_eq!(search.origin, command.origin);
        assert_eq!(search.size.width, command.size.width);
        window.press("down", cx);
        window.press("enter", cx);
    }).unwrap();
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn the_title_switch_pages_searches_and_reopens_closed_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let active = fixture.new_thread(cx);
    fixture.until_both_show(&active, &fixture.app, cx);
    let ids = chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let mut ids = Vec::new();
        for index in 0..7 {
            let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
            let id = agent_chat_connect::start_thread(&client, fixture.notes.to_string_lossy().into_owned(), harness).await.unwrap();
            client.request(loft_protocol::Request::SetDraft {
                thread_id: id.clone(), text: format!("Plan {index}"),
            }).await.unwrap();
            client.request(loft_protocol::Request::SetThreadActive {
                thread_id: id.clone(), activity: loft_protocol::ThreadActivity::Close, stop: false
            }).await.unwrap();
            ids.push(id);
        }
        ids
    });
    fixture.show_active_threads(cx);
    fixture.until("a second page of closed threads", cx, |this, cx| cx.update_window(this.window, |_, window, _| window.try_find("load-more-threads").is_some()).unwrap());
    let oldest = format!("closed-{}", ids[0]);
    assert!(!fixture.shows(oldest.clone(), cx));
    assert!(fixture.shows(format!("active-{active}"), cx));
    fixture.click("load-more-threads", cx);
    assert!(!fixture.shows("load-more-threads", cx));
    assert!(fixture.shows(oldest.clone(), cx));
    fixture.click("thread-search", cx);
    cx.update_window(fixture.window, |_, window, cx| window.input("PLAN 0", cx)).unwrap();
    fixture.until("only the matching draft remains", cx, |this, cx| {
        cx.update_window(this.window, |_, window, _| {
            window.try_find(oldest.clone()).is_some() && window.try_find(format!("closed-{}", ids[6])).is_none() && window.try_find(format!("active-{active}")).is_none()
        }).unwrap()
    });
    fixture.click(oldest, cx);
    fixture.until("the closed thread opens in notes", cx, |this, cx| this.chat_thread(&this.notes, cx).as_ref() == Some(&ids[0]));
    fixture.click("reopen-thread", cx);
    fixture.show_active_threads(cx);
    fixture.until("the reopened thread is active", cx, |this, cx| cx.update_window(this.window, |_, window, _| window.try_find(format!("active-{}", ids[0])).is_some()).unwrap());
    assert!(!fixture.shows(format!("closed-{}", ids[0]), cx));
    assert!(fixture.shows(format!("active-{active}"), cx));
}

#[gpui_kit::test]
fn a_closed_thread_chosen_with_the_chat_hidden_shows_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, _) = fixture.two_threads(cx);
    fixture.press_close(&first, cx);
    fixture.until("the thread closed", cx, |this, _| this.thread(&first).active_at_ms == Some(0));
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    fixture.show_active_threads(cx);
    fixture.click(format!("closed-{first}"), cx);
    fixture.until("the chat shows", cx, |this, _| this.ide.read().chat_shown().is_some());
    fixture.reopen_shown(&first, cx);
    fixture.until_both_show(&first, &worktree, cx);
}

#[gpui_kit::test]
fn with_the_chat_hidden_a_dot_in_the_title_bar_switches_the_ide(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let (first, worktree, second) = fixture.two_threads(cx);
    fixture.update(cx, |shell, cx| shell.show_chat(None, cx));
    fixture.until("the chat hides", cx, |this, _| this.ide.read().chat_shown().is_none());
    fixture.click("active-threads", cx);
    fixture.click(format!("active-{first}"), cx);
    fixture.until_both_show(&first, &worktree, cx);
    assert!(fixture.ide.read().chat_shown().is_none(), "the dot showed the chat");
    fixture.click("active-threads", cx);
    fixture.click(format!("active-{second}"), cx);
    fixture.until_both_show(&second, &fixture.app, cx);
}

/// Ask the host for `request`, as another window does.
fn ask_host(fixture: &Fixture, request: loft_protocol::Request) {
    chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        client.request(request).await.unwrap();
    });
}

/// Start a thread of this machine's Lead that is active, as another window does: its id.
fn lead_thread(fixture: &Fixture, draft: &str) -> ThreadId {
    let home = fixture.ide.read().lead_dir(None).unwrap().to_string_lossy().into_owned();
    chat_runtime::handle().block_on(async {
        let (ours, theirs) = tokio::io::duplex(BUFFER);
        fixture.host.serve(theirs);
        let (client, _events) = Client::connect_over(Box::new(ours), ClientKind::LocalUi, "test", &[]).await.unwrap();
        let harness = HarnessId(code_code_chat::threads::DEFAULT_AGENT.into());
        let thread_id = agent_chat_connect::start_lead_thread(&client, home, harness).await.unwrap().id;
        client.request(loft_protocol::Request::SetDraft { thread_id: thread_id.clone(), text: draft.into() }).await.unwrap();
        client.request(loft_protocol::Request::SetThreadActive { thread_id: thread_id.clone(), activity: loft_protocol::ThreadActivity::Open, stop: false }).await.unwrap();
        thread_id
    })
}

fn shown_by_lead(fixture: &Fixture, cx: &App) -> Option<ThreadId> {
    fixture.shell.read(cx).lead.read(cx).chats.get(&None).and_then(|chat| chat.shown_thread(cx))
}

/// Whether the row of the active thread `id` has a dot with a border of `color`.
fn has_dot_in(color: gpui_kit::Hsla, id: &ThreadId, window: &gpui_kit::Window) -> bool {
    let row = window.find(format!("active-{id}")).bounds().scale(window.scale_factor());
    window.painted_quads().iter().any(|q| row.contains(&q.bounds.center()) && q.border_color == color && q.border_widths.left.0 > 0.)
}

#[gpui_kit::test]
fn ctrl_tab_goes_to_a_lead_s_golden_thread_and_back(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;
    use gpui_kit::test::TestEventExt as _;

    let fixture = Fixture::start(cx);
    let project = fixture.new_thread(cx);
    fixture.until_both_show(&project, &fixture.app, cx);
    fixture.send(&project, cx);
    let lead = lead_thread(&fixture, "Plan the release");
    fixture.until("the Lead's thread is listed", cx, |this, cx| {
        this.shell.read(cx).threads.read(cx).rows(agent_chat_ui::active::ThreadSet::Active, cx).iter().any(|row| row.dot.id == lead)
    });

    fixture.show_active_threads(cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let gold = agent_chat_ui::theme::Palette::of(cx).lead;
        assert!(has_dot_in(gold, &lead, window) && !has_dot_in(gold, &project, window));
        window.press("escape", cx);
    }).unwrap();

    let tab = |cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.change_modifiers(Modifiers::control(), cx);
            window.key_down("tab", false, cx);
            window.key_up("tab", cx);
            window.change_modifiers(Modifiers::default(), cx);
        }).unwrap();
    };
    tab(cx);
    fixture.until("the Lead panel shows its thread", cx, |this, cx| shown_by_lead(this, cx).as_ref() == Some(&lead) && this.ide.read().window().lead_panel_visible());
    fixture.until_both_show(&project, &fixture.app, cx);
    let current = |cx: &mut TestAppContext| cx.update(|cx| fixture.shell.read(cx).threads.read(cx).current(cx)).map(|(_, thread)| thread);
    assert_eq!(current(cx), Some(lead.clone()));

    tab(cx);
    fixture.until_both_show(&project, &fixture.app, cx);
    assert_eq!(current(cx), Some(project), "Ctrl+Tab goes back to the thread it left");

    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{lead}"), cx);
    fixture.until("the Lead's thread closes", cx, |this, _| this.thread(&lead).active_at_ms == Some(0));
}

#[gpui_kit::test]
fn closing_the_last_thread_of_the_projects_hides_chat_while_a_lead_has_one(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let last = cx.update(|cx| fixture.chat_thread(&fixture.app, cx).unwrap());
    let lead = lead_thread(&fixture, "Plan the release");
    fixture.show_active_threads(cx);
    fixture.wait(format!("active-{lead}"), false, cx);
    fixture.click(format!("close-active-{last}"), cx);
    fixture.until("Chat hides", cx, |this, cx| this.shows_files_only(&this.app, cx));
}

#[gpui_kit::test]
fn closing_the_last_thread_of_a_lead_lists_its_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let lead = lead_thread(&fixture, "Plan the release");
    let leads_threads = |this: &Fixture, cx: &App| {
        this.shell.read(cx).threads.read(cx).rows(agent_chat_ui::active::ThreadSet::Active, cx).into_iter().filter(|row| row.dot.state.lead.is_some()).map(|row| row.dot.id).collect::<Vec<_>>()
    };
    let lists_threads = |this: &Fixture, cx: &App| this.shell.read(cx).lead.read(cx).chats.get(&None).is_some_and(|chat| chat.view.read(cx).lists_threads());
    fixture.until("the Lead's thread is listed", cx, |this, cx| leads_threads(this, cx) == [lead.clone()]);
    fixture.show_active_threads(cx);
    fixture.click(format!("active-{lead}"), cx);
    fixture.until("the Lead shows its thread", cx, |this, cx| shown_by_lead(this, cx).as_ref() == Some(&lead));

    fixture.show_active_threads(cx);
    fixture.click(format!("close-active-{lead}"), cx);
    fixture.until("the Lead lists its threads", cx, |this, cx| lists_threads(this, cx) && leads_threads(this, cx).is_empty());
    fixture.wait(format!("thread-{lead}"), false, cx);
    assert!(cx.update(|cx| lists_threads(&fixture, cx) && leads_threads(&fixture, cx).is_empty()), "the Lead started a thread");

    fixture.click(format!("thread-{lead}"), cx);
    fixture.until("the Lead shows the thread again", cx, |this, cx| shown_by_lead(this, cx).as_ref() == Some(&lead));
}

#[gpui_kit::test]
fn the_lead_of_a_test_machine_has_green_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let lead = lead_thread(&fixture, "Plan the release");
    fixture.until("the Lead's thread is listed", cx, |this, cx| {
        this.shell.read(cx).threads.read(cx).rows(agent_chat_ui::active::ThreadSet::Active, cx).iter().any(|row| row.dot.id == lead)
    });
    fixture.show_active_threads(cx);
    for (is_one, green) in [(true, true), (false, false)] {
        drop(fixture.ide.update(|ide| ide.set_test_machine(None, is_one)));
        cx.run_until_parked();
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let p = agent_chat_ui::theme::Palette::of(cx);
            assert_eq!((has_dot_in(p.test_lead, &lead, window), has_dot_in(p.lead, &lead, window)), (green, !green));
        }).unwrap();
    }
}

/// The crown of a machine's Lead tells of its own threads, not of the projects'.
#[gpui_kit::test]
fn a_lead_tells_how_its_own_threads_stand(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let told = |this: &Fixture, cx: &App| this.shell.read(cx).threads.read(cx).lead_state(&None, cx).and_then(|state| state.word());
    let working = |this: &Fixture, cx: &App| this.shell.read(cx).threads.read(cx).working(cx);
    let project = fixture.new_thread(cx);
    fixture.until_both_show(&project, &fixture.app, cx);
    let store = cx.update(|cx| fixture.store(&fixture.app, cx).unwrap());
    cx.update(|cx| store.update(cx, |store, cx| store.send_message(project.clone(), "Wait for interrupt".into(), cx)));
    fixture.until("the project's agent working", cx, |this, cx| working(this, cx) == 1);
    assert_eq!(cx.update(|cx| told(&fixture, cx)), None);

    let lead = lead_thread(&fixture, "Plan the work");
    ask_host(&fixture, loft_protocol::Request::SendMessage { thread_id: lead.clone(), text: "Wait for interrupt".into(), attachments: Vec::new() });
    fixture.until("the Lead's agent working", cx, |this, cx| told(this, cx) == Some("working"));
    ask_host(&fixture, loft_protocol::Request::Interrupt { thread_id: lead, send_held: false });
    fixture.until("the Lead's answer unread", cx, |this, cx| told(this, cx) == Some("unread"));
}
