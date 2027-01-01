//! The chat: approvals, artifacts, images and what the composer sends.

use super::*;

#[gpui_kit::test]
fn the_phone_answers_the_approval_in_a_project_chat(cx: &mut TestAppContext) {
    answer_the_approval(Layout::Phone, cx);
}

#[gpui_kit::test]
fn the_desktop_layout_answers_the_same_approval(cx: &mut TestAppContext) {
    answer_the_approval(Layout::Desktop, cx);
}

/// The scripted conversation, opened from its project's threads, in a chat
/// laid out as `layout`: its approval shows, a tap on Allow once reaches the
/// machine's host, and the turn ends committed.
fn answer_the_approval(layout: Layout, cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, layout, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    if layout.is_phone() {
        fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    } else {
        fixture.tap("header-active-threads", cx);
        fixture.tap(SharedString::from(format!("active-{}", watcher.thread_id())), cx);
    }

    let request = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some())).clone();
    let allow = SharedString::from(format!("{}-AllowOnce", open_request(&request).unwrap()));
    fixture.tap(allow.clone(), cx);
    let done = fixture.runtime.block_on(watcher.until(ended));
    assert_eq!(done.turns.last().map(|turn| turn.status), Some(TurnStatus::Completed));
    assert!(last_said(done).starts_with("Committed as"));
    fixture.wait(allow, true, cx);
}

#[gpui_kit::test]
fn a_published_artifact_opens_from_the_bottom_sheet(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.send("Publish a test artifact"));
    fixture.runtime.block_on(watcher.until(|model| ended(model) && model.items.iter().any(|item| {
        matches!(&item.body, loft_protocol::ItemBody::ToolCall { tool, .. } if tool.ends_with("publish_artifact"))
    })));
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("thread-work", cx);
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let sheet = window.find("sheet-content").bounds();
        assert!(window.try_find("work-empty").is_none());
        let artifact = window.find_by_label("Session report").bounds();
        assert_eq!(sheet.bottom(), window.viewport_size().height);
        assert!(artifact.top() >= sheet.top() && artifact.bottom() <= sheet.bottom());
        assert!(artifact.size.height >= gpui_kit::px(44.));
    }).unwrap();
    fixture.tap_label("Session report", cx);
    fixture.wait("sheet-content", true, cx);
    let deadline = Instant::now() + PATIENCE;
    while cx.opened_url().is_none() {
        assert!(Instant::now() < deadline, "the artifact did not open");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cx.opened_url().unwrap().starts_with("http://127.0.0.1:"));
    assert_eq!(fixture.machine.calls("get_artifact"), 1);
}

#[gpui_kit::test]
fn a_command_left_running_is_stopped_from_the_artifacts_sheet(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.send("Leave a server running"));
    fixture.runtime.block_on(watcher.until(|model| ended(model) && !model.thread.background_tasks.is_empty()));
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.tap("left-running", cx);
    fixture.wait("sheet-content", false, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let (row, stop) = (window.find("work-task-server").bounds(), window.find("stop-task-server").bounds());
        assert!(stop.size.height >= gpui_kit::px(44.) && stop.right() <= row.right());
    }).unwrap();
    fixture.tap("stop-task-server", cx);
    fixture.runtime.block_on(watcher.until(|model| model.thread.background_tasks.is_empty()));
    fixture.wait("stop-task-server", true, cx);
    fixture.wait("sheet-content", false, cx);
    fixture.wait("left-running", true, cx);
}

#[gpui_kit::test]
fn back_from_an_image_of_a_reply_leads_to_the_artifacts_sheet(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    std::fs::write(std::path::Path::new(&fixture.machine.host().dir()).join("header.png"), IMAGE).unwrap();
    fixture.runtime.block_on(watcher.decide(loft_protocol::DecisionKind::Deny));
    fixture.runtime.block_on(watcher.send("Show a test image"));
    fixture.runtime.block_on(watcher.until(|model| ended(model) && last_said(model).contains("header.png")));
    let project = fixture.the_project_named(PROJECT);
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(fixture.conversation(), cx);
    let screens = fixture.screens(cx);
    fixture.tap("thread-work", cx);
    fixture.wait("sheet-content", false, cx);
    for by_gesture in [true, false] {
        fixture.tap_label("New header", cx);
        fixture.wait("gallery-picture", false, cx);
        fixture.wait("sheet-content", true, cx);
        assert_eq!(fixture.screens(cx), screens + 1);
        if by_gesture {
            assert!(fixture.back(cx));
        } else {
            fixture.tap("back", cx);
        }
        fixture.wait("sheet-content", false, cx);
        assert_eq!(fixture.screens(cx), screens);
    }
    assert!(fixture.back(cx));
    fixture.wait("sheet-content", true, cx);
    assert_eq!(fixture.screens(cx), screens);
}

/// An image the keyboard pastes from its own clipboard, as Android's keyboards offer
/// one, is attached to the message being written in the chat.
#[gpui_kit::test]
fn an_image_the_keyboard_pastes_is_attached_to_the_message(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    let request = fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some())).clone();
    fixture.wait(SharedString::from(format!("{}-AllowOnce", open_request(&request).unwrap())), false, cx);
    assert!(!fixture.shows(&ElementId::from(SharedString::from("attachment-x-0")), cx));
    fixture.tap("input-state", cx);

    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("attachment-x-0", false, cx);
}

#[gpui_kit::test]
fn the_phone_composer_grows_above_a_single_row_of_controls(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: fixture.the_project_named(PROJECT) }, cx);
    fixture.tap(fixture.conversation(), cx);
    fixture.wait("model-picker", false, cx);
    fixture.finish_page_entrance(cx);
    let measure = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        let card = window.find("composer-card").bounds();
        let attach = window.find("attach").bounds();
        let model = window.find("model-picker").bounds();
        let action = window.try_find("stop").unwrap_or_else(|| window.find("send")).bounds();
        let input = window.find("input-state").bounds();
        let painted = card.scale(window.scale_factor());
        assert!(window.painted_quads().iter().any(|q| q.bounds == painted && q.corner_radii.top_left.0 > 0.));
        assert!(card.left() > px(0.) && card.right() < window.viewport_size().width);
        assert!(input.top() >= card.top() && input.bottom() <= model.top());
        assert!(attach.left() > card.left() && action.right() < card.right());
        assert!(attach.right() < model.left() && model.right() < action.left());
        assert_eq!(attach.center().y, action.center().y);
        assert_eq!(model.center().y, action.center().y);
        card.size.height
    }).unwrap();
    for width in [320., 412., 360.] {
        cx.simulate_window_resize(fixture.window, size(px(width), px(780.)));
        assert!(measure(cx) <= px(116.));
    }
    let empty = measure(cx);
    fixture.tap("input-state", cx);
    fixture.type_text("One\nTwo\nThree", cx);
    cx.run_until_parked();
    assert!(measure(cx) > empty);
}

/// An image pasted with nothing typed is a message: send takes it to the
/// machine, where it waits for the agent's turn to end.
#[gpui_kit::test]
fn an_image_pasted_alone_is_sent(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = paste_an_image_alone(cx);
    fixture.tap("send", cx);
    let model = fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty()));
    assert_eq!(model.queue[0].attachments.len(), 1);
    assert!(!fixture.shows(&ElementId::from(SharedString::from("attachment-x-0")), cx), "the image stayed in the composer");
}

#[gpui_kit::test]
fn back_closes_the_chat_gallery_after_browsing_images(cx: &mut TestAppContext) {
    use agent_chat_ui::image_preview::{Pic, open_gallery};

    let fixture = Fixture::for_navigation(cx);
    let screens = fixture.screens(cx);
    let pics = ["one.png", "two.png"].map(|name| Pic::Loaded {
        image: std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec())),
        name: name.into(),
    });
    cx.update_window(fixture.window, |_, window, cx| open_gallery(pics.into(), 0, window, cx)).unwrap();
    fixture.finish_page_entrance(cx);
    assert!(!fixture.dialog_open(cx));
    assert_eq!(fixture.screens(cx), screens + 1);
    cx.update_window(fixture.window, |_, window, _| {
        for id in ["back", "gallery-less", "gallery-fit", "gallery-more", "image-actions"] {
            let size = window.find(id).bounds().size;
            assert!(size.width >= gpui_kit::px(48.) && size.height >= gpui_kit::px(48.), "{id}: {size:?}");
        }
    }).unwrap();
    let width = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("gallery-picture").bounds().size.width
    }).unwrap();
    let fit = width(cx);
    fixture.pinch("gallery-stage", 1., cx);
    assert!(width(cx) > fit);
    fixture.tap("gallery-fit", cx);
    assert_eq!(width(cx), fit);
    fixture.tap("gallery-more", cx);
    fixture.tap("gallery-fit", cx);
    fixture.tap("gallery-next", cx);
    fixture.tap("image-actions", cx);
    fixture.check_sheet_header("Image", cx);
    assert!(fixture.back(cx));
    assert_eq!(fixture.screens(cx), screens + 1);
    assert!(fixture.back(cx));
    assert!(!fixture.dialog_open(cx));
    assert_eq!(fixture.screens(cx), screens);
}

/// An image sent alone that doesn't reach the machine shows in the conversation, and goes
/// once the machine is back, as a message's text does.
#[gpui_kit::test]
fn an_image_sent_alone_while_the_machine_is_gone_goes_once_it_is_back(cx: &mut TestAppContext) {
    let (fixture, mut watcher) = paste_an_image_alone(cx);
    fixture.machine.hang_up();
    fixture.wait_connection("unreachable", |connection| matches!(connection, Connection::Unreachable { .. }), cx);
    fixture.tap("send", cx);
    fixture.wait("attachment-x-0", true, cx);
    let unsent = fixture.only_unsent(cx);
    fixture.wait(SharedString::from(format!("unsent-{unsent}")), false, cx);
    fixture.reach_again(cx);
    fixture.until_confirmed(cx);
    let model = fixture.runtime.block_on(watcher.until(|model| !model.queue.is_empty()));
    assert_eq!(model.queue.len(), 1);
    assert_eq!(model.queue[0].attachments.len(), 1);
}

/// Open the conversation, its agent waiting for an approval, and paste an
/// image into its empty composer.
fn paste_an_image_alone(cx: &mut TestAppContext) -> (Fixture, Watcher) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, IMAGE.to_vec());
    let paste = agent_chat_ui::chat::PasteContent(gpui_kit::ClipboardItem::new_image(&image));
    cx.update_window(fixture.window, |_, window, cx| window.dispatch_action(Box::new(paste), cx)).unwrap();
    fixture.wait("send", false, cx);
    (fixture, watcher)
}

/// While the agent works the composer's button stops it, and once a message
/// is typed it sends it to the queue: a phone's Enter only breaks the line.
#[gpui_kit::test]
fn typing_while_the_agent_works_turns_stop_into_send(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let mut watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    let api = fixture.the_project_named(PROJECT);
    let machine = fixture.profile.id.clone();
    fixture.ask(Ask::Project { machine, project: api }, cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.runtime.block_on(watcher.until(|model| open_request(model).is_some()));
    fixture.wait("stop", false, cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    fixture.wait("stop", true, cx);
    fixture.tap("send", cx);
    fixture.wait("stop", false, cx);
    assert!(!fixture.shows(&"send".into(), cx), "the emptied composer still offers to send");
}

/// System navigation still works when GPUI has no focused control.
#[gpui_kit::test]
fn back_from_chat_without_a_visible_focus_target_returns_to_threads(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    let row = fixture.conversation();
    fixture.tap(row.clone(), cx);
    fixture.wait("model-picker", false, cx);
    cx.update_window(fixture.window, |_, window, cx| window.disable_focus(cx)).unwrap();
    assert!(fixture.back(cx), "Android would close the app from chat");
    fixture.wait(row, false, cx);
    assert_eq!(fixture.screens(cx), 2);
    assert!(fixture.back(cx));
    fixture.wait(fixture.of_machine("machine-{id}"), false, cx);
}

/// Back while the composer holds the keys leaves the thread for the chat's
/// list of threads, and only it, as Back without them does.
#[gpui_kit::test]
fn back_from_a_focused_field_leaves_only_its_thread(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx, Layout::Phone, Some(FINGERPRINT), None, |_| None);
    let watcher = fixture.runtime.block_on(Watcher::of(fixture.machine.host()));
    fixture.tap(fixture.of_machine("{id}-project-0"), cx);
    fixture.tap(SharedString::from(format!("thread-{}", watcher.thread_id())), cx);
    fixture.tap("input-state", cx);
    fixture.type_text("Then push it", cx);
    assert!(fixture.back(cx), "Back from the field closed the app");
    fixture.wait("new-thread", false, cx);
    assert!(!fixture.shows(&"send".into(), cx), "Back stayed in the thread");
    assert_eq!(fixture.screens(cx), 2, "Back left the project");
}
