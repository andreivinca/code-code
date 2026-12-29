//! The chat's bottom sheets: artifacts, forks and the model.

use super::*;

/// Only Artifacts stays beside the thread controls. Project tools sit below the composer.
#[gpui_kit::test]
fn the_empty_artifacts_menu_omits_project_tools(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("thread-work", false, cx);
    for width in [320., 412., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let new_thread = window.find("new-thread-button").bounds();
            let artifacts = window.find("thread-work").bounds();
            assert!(artifacts.size.height >= code_code_touch_kit::TOUCH_TARGET);
            assert_eq!(artifacts.center().y, new_thread.center().y);
            assert!(artifacts.left() > new_thread.right() && artifacts.right() <= px(width));
            assert!(artifacts.left() - new_thread.right() < px(20.), "the thread controls stand at the right end");
            let title = window.find("chat-title");
            assert_eq!(title.label(), Some(PROJECT));
            assert!(title.bounds().left() >= window.find("chat-back").bounds().right());
            assert!(title.bounds().size.width > px(0.) && title.bounds().right() < window.find("active-threads").bounds().left());
            for old in ["chat-explorer", "chat-changes", "chat-run", "page-chat"] {
                assert!(window.try_find(old).is_none());
            }
            assert!(window.try_find(destination("home")).is_none());
            let composer = window.find("model-picker").bounds();
            let bar = Bounds::new(gpui_kit::point(px(0.), window.viewport_size().height - px(64.)), size(px(width), px(64.)));
            let background = agent_chat_ui::theme::Palette::of(cx).background;
            assert!(window.painted_quads().iter().any(|q| {
                q.bounds == bar.scale(window.scale_factor()) && q.background == background.into()
            }), "the toolbar should continue the chat background across the screen");
            let mut edge = px(0.);
            for page in ["explorer", "changes", "run", "chat"] {
                let button = window.find(destination(page)).bounds();
                assert!(button.top() > composer.bottom() && button.top() > bar.top() && button.bottom() < bar.bottom());
                assert!(button.size.width >= px(44.));
                assert_eq!(button.size.height, code_code_touch_kit::TOUCH_TARGET);
                assert!(button.left() >= edge && button.right() <= px(width));
                edge = button.right();
            }
        }).unwrap();
    }
    fixture.tap("thread-work", cx);
    fixture.wait("sheet-title", false, cx);
    assert!(fixture.shows(&"sheet-content".into(), cx));
    for page in ["work-explorer", "work-search", "work-changed-files", "work-run"] {
        assert!(!fixture.shows(&page.into(), cx), "the menu repeats {page}");
    }
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let sheet = window.find("sheet-content").bounds();
        let handle = window.find("sheet-handle").bounds();
        assert_eq!(handle.center().x, sheet.center().x);
        assert_eq!(handle.top() - sheet.top(), px(16.));
        let title = window.find("sheet-title");
        assert_eq!(title.label(), Some("Artifacts"));
        assert!(window.try_find("sheet-subtitle").is_none());
        let empty = window.find("work-empty").bounds();
        assert!(title.bounds().top() > handle.bottom() && title.bounds().bottom() < empty.top());
        assert!(empty.bottom() <= sheet.bottom());
    }).unwrap();
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    fixture.tap(destination("changes"), cx);
    fixture.wait("changes-count", false, cx);
    fixture.wait_for_badge(cx);
}

#[gpui_kit::test]
fn fork_uses_the_shared_sheet_and_back_keeps_the_conversation(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let done = fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    let turn = &done.turns.last().unwrap().id;
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap(SharedString::from(format!("fork-turn-{turn}")), cx);
    fixture.check_sheet_header("Fork from here", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
}

#[gpui_kit::test]
fn a_new_thread_uses_the_model_picked_in_another_project_on_that_machine(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let host = fixture.machine.host();
    let mut watcher = fixture.runtime.block_on(Watcher::of(host));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.until(ended));
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    let row = SharedString::from(format!("thread-{}", watcher.thread_id()));
    fixture.tap(row.clone(), cx);
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-model-0", cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("chat-back", cx);
    fixture.wait(row, false, cx);
    fixture.tap("chat-back", cx);
    fixture.wait("chat-back", true, cx);

    let web = fixture.runtime.block_on(async {
        fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("web"))).await.unwrap()
    });
    let dir = web.dir.to_string_lossy().into_owned();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: web }, cx);
    fixture.tap("new-thread", cx);
    fixture.wait_until("the new project uses Script Fast", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.harness == host.agent() && thread.model.as_deref() == Some("script-fast"))
    }, cx);
}

/// The machine keeps the permission mode picked, so it counts for new threads of its other
/// projects, whose chats never had one picked.
#[gpui_kit::test]
fn a_new_thread_uses_the_permission_mode_picked_in_another_project_on_that_machine(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: fixture.the_project_named(PROJECT) }, cx);
    let row = fixture.conversation();
    fixture.tap(row.clone(), cx);
    // The machine has only the scripted agent, which a new thread takes with its model.
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-model-0", cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-permissions", cx);
    fixture.tap("sheet-mode-Full access", cx);
    fixture.back(cx);
    fixture.wait("sheet-content", true, cx);
    fixture.tap("chat-back", cx);
    fixture.wait(row, false, cx);
    fixture.tap("chat-back", cx);
    fixture.wait("chat-back", true, cx);

    let web = fixture.runtime.block_on(async {
        fixture.machine.connect().await.unwrap().0.call(calls::open_project(fixture.machine.home().join("web"))).await.unwrap()
    });
    let dir = web.dir.to_string_lossy().into_owned();
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project: web }, cx);
    fixture.tap("new-thread", cx);
    fixture.wait_until("the new project's thread has full access", || {
        fixture.threads_in(&dir).iter().any(|thread| thread.permission_mode == Some(loft_protocol::PermissionMode::FullAccess))
    }, cx);
}

/// The composer's pill opens the sheet of the agents, the models and the
/// other settings, where a setting's own page sets it on the thread.
#[gpui_kit::test]
fn the_model_sheet_sets_the_thread_s_permissions(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.tap("model-picker", cx);
    fixture.wait(SharedString::from(format!("sheet-agent-{}", HarnessId::CODEX)), false, cx);
    fixture.check_sheet_header("Agent & model", cx);
    fixture.tap("sheet-permissions", cx);
    fixture.check_sheet_header("Permissions", cx);
    fixture.tap("sheet-mode-Plan", cx);
    fixture.wait("sheet-permissions", false, cx);
    let planned = fixture.runtime.block_on(watcher.until(|model| model.thread.permission_mode == Some(PermissionMode::ReadOnly)));
    assert_eq!(planned.thread.permission_mode, Some(PermissionMode::ReadOnly));
}

/// The ring beside the model opens what the thread has used, with the plan's limits, and
/// what used the week unfolds under it.
#[gpui_kit::test]
fn the_composer_s_ring_opens_the_usage_sheet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.until(ended));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("usage", false, cx);
    fixture.finish_page_entrance(cx);
    for width in [320., 412., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        cx.update_window(fixture.window, |_, window, cx| {
            window.render_frame(cx);
            let (model, usage, send) = (window.find("model-picker").bounds(), window.find("usage").bounds(), window.find("send").bounds());
            assert!(model.right() < usage.left() && usage.right() < send.left());
            assert_eq!(usage.center().y, model.center().y);
            assert_eq!(window.find("usage").label(), Some("Context 9% full"));
        }).unwrap();
    }
    fixture.tap("usage", cx);
    fixture.check_sheet_header("Usage", cx);
    fixture.wait("usage-week", false, cx);
    let height = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("usage-week").bounds().size.height
    }).unwrap();
    let folded = height(cx);
    fixture.tap("usage-week", cx);
    assert!(height(cx) > folded);
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
}

#[gpui_kit::test]
fn dragging_an_agent_chip_dismisses_the_model_sheet_without_switching(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    let host = fixture.machine.host();
    let mut watcher = fixture.runtime.block_on(Watcher::of(host));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::AllowOnce));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("model-picker", cx);
    let chip = SharedString::from(format!("sheet-agent-{}", HarnessId::CODEX));
    fixture.wait(chip.clone(), false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let (start, pos) = cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        (window.find("sheet-content").bounds().top(), window.find(chip).bounds().center())
    }).unwrap();
    let (x, y) = (f32::from(pos.x), f32::from(pos.y));
    fixture.touch(Started, x, y, cx);
    fixture.touch(Moved, x, y + 100., cx);
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("sheet-content").bounds().top(), start + px(100.));
    }).unwrap();
    fixture.touch(Ended, x, y + 100., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    fixture.tap("model-picker", cx);
    fixture.tap("sheet-permissions", cx);
    fixture.tap("sheet-back", cx);
    fixture.wait("sheet-permissions", false, cx);
    let thread = fixture.threads_in(&host.dir()).into_iter().find(|t| &t.id == watcher.thread_id()).unwrap();
    assert_eq!(thread.harness, host.agent());
}

/// Back returns to the scrolled settings before closing the sheet.
#[gpui_kit::test]
fn back_returns_to_settings_then_closes_the_model_sheet(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(400.)));
    fixture.tap("model-picker", cx);
    // Measure after the model list has replaced its loading placeholder.
    fixture.wait("sheet-model-0", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    // Agent discovery can add a row above Permissions while the sheet
    // is open. Measure the scroll offset independently of the row layout.
    let body_top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("sheet-body").bounds().top()
    }).unwrap();
    let initial = body_top(cx);
    fixture.touch(Started, 160., 350., cx);
    fixture.touch(Moved, 160., 100., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 100., cx);
    // Let the overscroll bounce settle before comparing the saved position.
    cx.executor().advance_clock(Duration::from_secs(1));
    let scrolled = body_top(cx);
    assert!(scrolled < initial);
    fixture.tap("sheet-permissions", cx);
    fixture.check_sheet_header("Permissions", cx);
    assert!(fixture.back(cx));
    fixture.wait("sheet-permissions", false, cx);
    assert_eq!(body_top(cx), scrolled);
    fixture.tap("sheet-permissions", cx);
    fixture.tap("sheet-back", cx);
    assert_eq!(body_top(cx), scrolled);
    assert!(fixture.back(cx), "Back with the sheet open closed the app");
    fixture.wait("sheet-permissions", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx), "Back left the chat");
}

#[gpui_kit::test]
fn pulling_down_moves_the_artifacts_sheet_and_dismisses_without_selecting(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended, Cancelled};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(780.)));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    let top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("sheet-content").map(|sheet| f32::from(sheet.bounds().top()))
    }).unwrap();
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let start = top(cx).unwrap();
    let y = start + 14.;
    fixture.touch(Started, 180., y, cx);
    for drag in [24., 98., 54.] {
        fixture.touch(Moved, 180., y + drag, cx);
        assert_eq!(top(cx), Some(start + drag));
    }
    fixture.touch(Cancelled, 180., y + 54., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));
    fixture.touch(Started, 180., y, cx);
    fixture.touch(Moved, 180., y + 20., cx);
    fixture.touch(Ended, 180., y + 20., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));

    let row = cx.update_window(fixture.window, |_, window, _| window.find("work-empty").bounds().center()).unwrap();
    let (x, y) = (f32::from(row.x), f32::from(row.y));
    fixture.touch(Started, x, y, cx);
    fixture.touch(Moved, x, y + 92., cx);
    assert_eq!(top(cx), Some(start + 92.));
    fixture.touch(Ended, x, y + 92., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(top(cx), Some(start));
    // The old close-button area is now part of the header. Only a tap
    // outside the panel should dismiss it.
    for (x, y, dismissed) in [(339., start + 62., false), (180., start - 20., true)] {
        for event in tap_events(gpui_kit::point(px(x), px(y))) {
            cx.update_window(fixture.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        }
        cx.executor().advance_clock(Duration::from_millis(200));
        fixture.wait("sheet-content", dismissed, cx);
        assert_eq!(top(cx).is_none(), dismissed);
    }
}

#[gpui_kit::test]
fn pulling_down_in_a_scrolled_sheet_scrolls_back_before_dismissal(cx: &mut TestAppContext) {
    use gpui_kit::component::menu::PopupMenuItem;
    use gpui_kit::{px, size};
    use TouchPhase::{Started, Moved, Ended};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    cx.simulate_window_resize(fixture.window, size(px(360.), px(480.)));
    let closed = Rc::new(std::cell::Cell::new(0));
    let count = closed.clone();
    cx.update_window(fixture.window, |_, window, cx| {
        let items = (0..20).map(|i| PopupMenuItem::new(format!("Entry {i}")).on_click(|_, _, _| panic!("drag selected an item"))).collect();
        code_code_touch_kit::open_menu(code_code_touch_kit::SheetHeader::new("Test", gpui_kit::assets::IconName::List), items, move |_| count.set(count.get() + 1), window, cx);
    }).unwrap();
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    let positions = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        (window.find("sheet-content").bounds().top(), window.find_by_label("Entry 4").bounds().top())
    }).unwrap();
    let (sheet, row) = positions(cx);
    fixture.touch(Started, 160., 300., cx);
    fixture.touch(Moved, 160., 200., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 200., cx);
    let (after, scrolled) = positions(cx);
    assert_eq!(after, sheet);
    assert!(scrolled < row);
    fixture.touch(Started, 160., 200., cx);
    fixture.touch(Moved, 160., 290., cx);
    assert_eq!(positions(cx).0, sheet);
    fixture.touch(Moved, 160., 390., cx);
    fixture.touch(Ended, 160., 390., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(positions(cx), (sheet, row));
    assert_eq!(closed.get(), 0);

    // Even deep in the list the handle can always take the sheet away.
    fixture.touch(Started, 160., 300., cx);
    fixture.touch(Moved, 160., 175., cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    fixture.touch(Ended, 160., 175., cx);
    assert!(positions(cx).1 < row);
    let handle = f32::from(sheet) + 18.;
    fixture.touch(Started, 180., handle, cx);
    fixture.touch(Moved, 180., handle + 110., cx);
    fixture.touch(Ended, 180., handle + 110., cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    fixture.wait("sheet-content", true, cx);
    assert_eq!(closed.get(), 1);
}

#[gpui_kit::test]
fn back_closes_the_artifacts_menu_without_leaving_chat(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("thread-work", cx);
    fixture.wait("work-empty", false, cx);
    let top = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("sheet-content").bounds().top()
    }).unwrap();
    cx.executor().advance_clock(Duration::from_millis(75));
    let halfway = top(cx);
    cx.executor().advance_clock(Duration::from_millis(75));
    let open = top(cx);
    assert!((halfway - open - gpui_kit::px(50.)).abs() < gpui_kit::px(1.));
    assert!(fixture.press_back(cx));
    cx.executor().advance_clock(Duration::from_millis(75));
    assert_eq!(top(cx), halfway);
    assert!(fixture.press_back(cx), "another Back must not reach the chat");
    cx.executor().advance_clock(Duration::from_millis(75));
    fixture.wait("work-empty", true, cx);
    assert!(fixture.shows(&"model-picker".into(), cx));
}

/// The chat's commands open the same sheets as its buttons, at what they are about.
#[gpui_kit::test]
fn the_chats_commands_open_its_sheets(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    for (command, shown) in [("/model", "sheet-permissions"), ("/effort", "sheet-effort-0"), ("/mode", "sheet-mode-Default"), ("/usage", "usage-week"), ("/artifacts", "sheet-content"), ("/threads", "thread-drawer-panel")] {
        fixture.tap("input-state", cx);
        fixture.type_text(command, cx);
        fixture.tap("send", cx);
        fixture.wait(shown, false, cx);
        while fixture.shows(&"sheet-content".into(), cx) || fixture.shows(&"thread-drawer-panel".into(), cx) {
            assert!(fixture.back(cx), "{command} does not close");
            cx.executor().advance_clock(Duration::from_secs(1));
        }
    }
}

/// Back closes what a button opened without a focus ring on the button: Android sends
/// Back as a key, and a button with the focus shows its ring after one.
#[gpui_kit::test]
fn back_leaves_the_focus_off_the_button_that_was_tapped(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(fixture.conversation(), cx);
    let phone_has_keys = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        fixture.phone.read(cx).focus.is_focused(window)
    }).unwrap();
    for (button, opened) in [("thread-work", "sheet-content"), ("active-threads", "thread-drawer-panel")] {
        fixture.tap(button, cx);
        fixture.wait(opened, false, cx);
        assert!(fixture.back(cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        fixture.wait(opened, true, cx);
        cx.run_until_parked();
        assert!(phone_has_keys(cx), "Back gave the focus to {button}");
    }
}
