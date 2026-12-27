//! Where a new thread works: its workspace, its project and its machine.

use super::*;

/// A new thread of a project whose plugin offers more than one place to work
/// asks where, then that place's settings, the machine refusing them unfilled;
/// the thread is made where they say, and stays there once it was sent a message.
#[gpui_kit::test]
fn a_new_thread_is_made_where_the_person_chose_it_works(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let notes = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("notes"))).await.unwrap() });
    let dir = notes.dir.to_string_lossy().into_owned();
    fixture.open_with_the_scripted_agent(notes, cx);
    fixture.tap("new-thread", cx);
    fixture.tap("form-choice-workspace-sandbox", cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("form-choice-workspace-sandbox", true, cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-form-error", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("orders", cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-form-submit", true, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Look around", cx);
    fixture.tap("send", cx);
    let in_sandbox = || fixture.threads_in(&dir).into_iter().find(|thread| thread.ide_binding.as_ref().is_some_and(|binding| binding.choice == "sandbox"));
    fixture.wait_until("the thread sent its first message", || in_sandbox().is_some_and(|thread| thread.started_at_ms.is_some()), cx);

    let thread = in_sandbox().unwrap();
    assert_eq!(thread.ide_binding.as_ref().and_then(|binding| binding.label.as_deref()), Some("Sandbox orders"));
    let moved = fixture.runtime.block_on(fixture.machine.host().move_thread(thread.id, thread.workspace_revision, WorkIn::Local));
    assert!(moved.is_err(), "a thread that started moved");
}

#[gpui_kit::test]
fn picking_an_existing_thread_supersedes_a_pending_workspace_choice(cx: &mut TestAppContext) {
    use agent_chat_ui::project_threads::CreationState;
    use agent_chat_ui::store::StoreEvent;

    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.open_scripted_draft(fixture.the_project_named(PROJECT), "Keep this", cx);
    let store = fixture.phone.read_with(cx, |phone, cx| {
        let (_, project) = phone.shown_project().unwrap();
        project.read(cx).chat_store().unwrap().clone()
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let seen = requests.clone();
    let _events = fixture.phone.update(cx, |_, cx| {
        cx.subscribe(&store, move |_, _, event: &StoreEvent, _| {
            if let StoreEvent::ConfigureThread { request } = event {
                seen.borrow_mut().push(request.clone());
            }
        })
    });
    store.update(cx, |store, cx| {
        let original = store.selected.clone().unwrap();
        store.set_creation(CreationState::Loading, cx);
        store.new_thread(cx);
        store.select_thread(original.clone(), cx);
        store.set_creation(CreationState::Asks, cx);
        assert_eq!(store.selected.as_ref(), Some(&original));
    });
    assert!(requests.borrow().is_empty());

    store.update(cx, |store, cx| {
        store.new_thread(cx);
        store.set_creation(CreationState::Asks, cx);
        store.new_thread(cx);
    });
    let requests = requests.borrow();
    assert_eq!(requests.len(), 2);
    store.update(cx, |store, cx| {
        store.cancel_configuration(&requests[0], cx);
        assert!(store.configuring(&requests[1]));
        store.cancel_configuration(&requests[1], cx);
        assert!(!store.configuring(&requests[1]));
    });
}

#[gpui_kit::test]
fn the_project_picker_moves_a_draft_and_back_returns_to_the_new_projects_threads(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let web = fixture.runtime.block_on(async {
        fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("web"))).await.unwrap()
    });
    let row = |project: &RemoteProjectInfo| SharedString::from(format!("pick-project-{}-{}", fixture.profile.id, project.path.display()));
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.open_with_the_scripted_agent(api.clone(), cx);
    fixture.tap("new-thread", cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Move this draft", cx);
    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("attachment-x-0", false, cx);
    let chat = ChatKey::project(&fixture.profile.id, &api);
    let shown = |cx: &mut TestAppContext| fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat));
    let original = shown(cx).unwrap();
    fixture.tap("thread-project", cx);
    fixture.check_sheet_header("Choose project", cx);
    fixture.wait(row(&web), false, cx);
    cx.update_window(fixture.window, |_, window, _| {
        let sheet = window.find("sheet-content").bounds();
        assert_eq!(sheet.bottom(), window.viewport_size().height);
        assert_eq!(window.find(row(&api)).selected(), Some(true));
        assert_eq!(window.find(row(&web)).selected(), Some(false));
        assert!(window.find(row(&web)).bounds().size.height >= px(44.));
        let button = window.find("thread-project").bounds();
        assert!(button.left() >= px(0.) && button.right() <= px(360.));
    }).unwrap();
    fixture.tap(fixture.of_machine("pick-machine-{id}"), cx);
    fixture.wait(row(&web), true, cx);
    fixture.tap("project-picker-search", cx);
    fixture.type_text("WEB", cx);
    fixture.wait(row(&web), false, cx);
    assert!(!fixture.shows(&row(&api).into(), cx));
    fixture.tap(row(&web), cx);
    fixture.wait("sheet-content", true, cx);
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.path == web.path));
    fixture.wait("attachment-x-0", false, cx);
    fixture.wait_until("the old draft closed", || {
        fixture.threads_in(&api.dir.to_string_lossy()).iter().any(|thread| {
            thread.id == original && thread.active_at_ms == Some(0) && thread.draft_text().is_none()
        })
    }, cx);
    assert_eq!(shown(cx), None);
    let dir = web.dir.to_string_lossy();
    fixture.wait_until("the message followed the project", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.draft_text() == Some("Move this draft"))
    }, cx);
    fixture.tap("send", cx);
    fixture.wait("thread-project", true, cx);
    fixture.wait_until("the message reached the chosen project", || fixture.threads_in(&dir).iter().any(|thread| thread.is_started()), cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("chat-back", true, cx);
    assert!(fixture.last(cx).is_none());
}

#[gpui_kit::test]
fn the_project_picker_keeps_the_draft_when_workspace_setup_is_cancelled(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let notes = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("notes"))).await.unwrap() });
    let row = SharedString::from(format!("pick-project-{}-{}", fixture.profile.id, notes.path.display()));
    fixture.open_scripted_draft(api.clone(), "Keep this draft", cx);
    fixture.tap("thread-project", cx);
    fixture.tap(row.clone(), cx);
    fixture.wait("form-choice-workspace-sandbox", false, cx);
    assert!(fixture.back(cx));
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { project, .. }) if project.path == api.path));
    assert!(fixture.threads_in(&notes.dir.to_string_lossy()).is_empty());
    fixture.tap("thread-project", cx);
    fixture.tap(row, cx);
    fixture.tap("thread-form-submit", cx);
    fixture.wait("thread-project", false, cx);
    fixture.wait_until("the draft moved after setup", || {
        fixture.threads_in(&notes.dir.to_string_lossy()).iter().any(|thread| thread.draft_text() == Some("Keep this draft"))
    }, cx);
}

#[gpui_kit::test]
fn the_project_picker_distinguishes_the_same_path_on_two_machines(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut second = fixture.profile.clone();
    second.id = new_id();
    second.name = "Second".into();
    fixture.phone.update(cx, |phone, cx| phone.fleet.update(cx, |fleet, cx| fleet.put(second.clone(), cx).unwrap()));
    let api = fixture.the_project_named(PROJECT);
    let row = |machine: &str| SharedString::from(format!("pick-project-{machine}-{}", api.path.display()));
    fixture.open_scripted_draft(api.clone(), "Switch machines", cx);
    fixture.tap("thread-project", cx);
    fixture.tap(row(&fixture.profile.id), cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("thread-project", cx);
    fixture.check_sheet_header("Choose project", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"thread-project".into(), cx));
    fixture.tap("thread-project", cx);
    fixture.tap("project-picker-search", cx);
    fixture.type_text("second", cx);
    fixture.wait(row(&second.id), false, cx);
    assert!(!fixture.shows(&row(&fixture.profile.id).into(), cx));
    fixture.tap(row(&second.id), cx);
    fixture.wait("thread-project", false, cx);
    assert!(matches!(fixture.last(cx), Some(Place::Project { machine, project }) if machine == second.id && project.path == api.path));
}

#[gpui_kit::test]
fn the_phone_shows_workspace_choices_as_pages_of_one_bottom_sheet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::for_navigation(cx);
    new_git_draft(&fixture, cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.wait_for_badge(cx);
    fixture.finish_page_entrance(cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let branch = window.find("thread-destination");
        assert_eq!(branch.label(), Some("main"));
        let center = branch.bounds().center().scale(window.scale_factor());
        let palette = agent_chat_ui::theme::Palette::of(cx);
        let row_color = palette.background.blend(palette.page.opacity(0.15));
        let quads = window.painted_quads();
        // GPUI can paint the rectangular interior separately from the rounded top edge.
        let row = quads.iter().find(|q| {
            q.bounds.contains(&center) && q.bounds.size.width.0 == 360. * window.scale_factor()
                && q.background == row_color.into() && q.corner_radii.top_left.0 > 0.
        }).expect("rounded top edge of the full-width branch row");
        let corners = row.corner_radii;
        assert_eq!(corners.top_left.0, f32::from(code_code_touch_kit::SHEET_RADIUS) * window.scale_factor());
        assert_eq!(corners.top_right, corners.top_left);
        assert_eq!(corners.bottom_left.0, 0.);
        assert_eq!(corners.bottom_right.0, 0.);
    }).unwrap();
    fixture.tap("thread-destination", cx);
    fixture.wait("work-in-branch", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    let check_page = |id: &'static str, cx: &mut TestAppContext| {
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let sheet = window.find("sheet-content").bounds();
            assert_eq!(sheet.bottom(), window.viewport_size().height);
            assert_eq!(sheet.size.width, window.viewport_size().width);
            let row = window.find(id).bounds();
            assert!(row.top() >= sheet.top() && row.bottom() <= sheet.bottom(), "{id}: {row:?} in {sheet:?}");
            assert!(row.size.height >= px(44.));
        }).unwrap();
    };
    fixture.check_sheet_header("Work in", cx);
    check_page("work-in-local", cx);
    check_page("work-in-branch", cx);
    cx.update_window(fixture.window, |_, window, _| {
        let subtitle = window.find("sheet-subtitle").bounds().size.height;
        for id in ["work-in-worktree-detail", "work-in-branch-detail"] {
            let detail = window.find(id).bounds();
            assert_eq!(detail.size.height, subtitle, "{id} should match the header subtitle");
        }
        let copy = window.find("work-in-local-copy-0").bounds();
        assert!(copy.size.width >= px(44.) && copy.size.height >= px(44.));
    }).unwrap();
    fixture.tap("work-in-local-copy-0", cx);
    assert!(fixture.shows(&"work-in-branch".into(), cx), "copying must keep the menu open");
    fixture.tap("work-in-branch", cx);
    fixture.wait("work-in-branch-0", false, cx);
    fixture.check_sheet_header("Branch", cx);
    check_page("work-in-branch-0", cx);
    assert!(!fixture.shows(&"work-in-local".into(), cx));
    assert!(fixture.back(cx));
    check_page("work-in-worktree", cx);
    fixture.tap("work-in-worktree", cx);
    fixture.wait("work-in-existing-0", false, cx);
    fixture.check_sheet_header("Worktree", cx);
    check_page("work-in-existing-0", cx);
    fixture.tap("work-in-back", cx);
    check_page("work-in-local", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"thread-destination".into(), cx));
}

/// A new thread of a Git project starts at once in the project's checkout, its
/// commit pinned; until its first message the menu on its title's row moves it
/// to a worktree of the repository made before and back; once sent one, it stays.
#[gpui_kit::test]
fn a_new_thread_moves_between_checkouts_until_its_first_message(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let (dir, other) = new_git_draft(&fixture, cx);
    let pinned = || fixture.threads_in(&dir).into_iter().find(|thread| thread.checkout_origin.is_some());
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-worktree", cx);
    fixture.tap("work-in-existing-0", cx);
    fixture.wait_until("the thread in the worktree", || pinned().is_some_and(|thread| matches!(&thread.workspace, ThreadWorkspace::Worktree { path, .. } if std::fs::canonicalize(path).unwrap() == std::fs::canonicalize(&other).unwrap())), cx);
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-branch", cx);
    fixture.tap("work-in-branch-0", cx);
    fixture.wait_until("the worktree switched to feature", || pinned().is_some_and(|thread| thread.workspace.branch() == Some("feature")), cx);
    assert_eq!(std::fs::read_to_string(std::path::Path::new(&dir).join(".git/HEAD")).unwrap().trim(), "ref: refs/heads/main");
    fixture.tap("thread-destination", cx);
    fixture.tap("work-in-local", cx);
    fixture.wait_until("the thread back in the checkout", || pinned().is_some_and(|thread| thread.workspace == ThreadWorkspace::Local), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Look around", cx);
    fixture.tap("send", cx);
    fixture.wait_until("the thread sent its first message", || pinned().is_some_and(|thread| thread.started_at_ms.is_some()), cx);

    let thread = pinned().unwrap();
    assert_eq!(thread.cwd, dir, "the thread works elsewhere than its project's checkout");
    let moved = fixture.runtime.block_on(fixture.machine.host().move_thread(thread.id, thread.workspace_revision, WorkIn::NewWorktree { branch: None }));
    assert!(moved.is_err(), "a thread that started moved");
}

/// Open a new thread of [`PROJECT`] on the phone: which it is.
fn open_new_thread(fixture: &Fixture, cx: &mut TestAppContext) -> ThreadId {
    let project = fixture.the_project_named(PROJECT);
    let chat = ChatKey::project(&fixture.profile.id, &project);
    fixture.open_with_the_scripted_agent(project, cx);
    fixture.tap("new-thread", cx);
    fixture.wait("input-state", false, cx);
    fixture.phone.read_with(cx, |phone, cx| phone.fleet().read(cx).chats().borrow().shown(&chat)).unwrap()
}

/// Whether the machine's host has `thread` of [`PROJECT`] active.
fn is_active(fixture: &Fixture, thread: &ThreadId) -> bool {
    let dir = fixture.the_project_named(PROJECT).dir;
    fixture.threads_in(&dir.to_string_lossy()).iter().any(|entry| &entry.id == thread && entry.active_at_ms.is_some_and(|at| at > 0))
}

#[gpui_kit::test]
fn back_from_a_new_thread_with_nothing_in_it_closes_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let thread = open_new_thread(&fixture, cx);
    fixture.wait_until("the new thread is active", || is_active(&fixture, &thread), cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    fixture.wait_until("the new thread closed", || !is_active(&fixture, &thread), cx);
}

#[gpui_kit::test]
fn back_from_a_new_thread_keeps_what_was_just_typed(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let thread = open_new_thread(&fixture, cx);
    fixture.wait_until("the new thread is active", || is_active(&fixture, &thread), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Look around", cx);
    assert!(fixture.back(cx));
    fixture.wait("new-thread", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait(SharedString::from(format!("thread-{thread}")), false, cx);
    assert!(is_active(&fixture, &thread));
}

#[gpui_kit::test]
fn going_to_another_chat_closes_a_new_thread_with_nothing_in_it(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let home = fixture.machine.home().to_string_lossy().into_owned();
    let lead = fixture.runtime.block_on(fixture.machine.host().draft_thread(home.clone(), None, "Plan")).unwrap();
    let thread = open_new_thread(&fixture, cx);
    fixture.wait_until("the new thread is active", || is_active(&fixture, &thread), cx);
    let place = Place::Lead { machine: fixture.profile.id.clone(), home };
    cx.update_window(fixture.window, |_, window, cx| {
        fixture.phone.update(cx, |phone, cx| phone.show_thread(place, lead, window, cx));
    }).unwrap();
    fixture.wait_until("the new thread closed", || !is_active(&fixture, &thread), cx);
}
