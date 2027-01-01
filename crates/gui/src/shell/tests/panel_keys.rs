//! Going through the window with the keyboard alone.

use code_code_core::state::Panel;
use code_code_core::workspace::Command;

use super::*;

/// `key` with Alt, as the window has it on this system.
fn alt(key: impl std::fmt::Display) -> String {
    match cfg!(target_os = "macos") {
        true => format!("ctrl-alt-{key}"),
        false => format!("alt-{key}"),
    }
}

fn press(fixture: &Fixture, keys: &str, cx: &mut TestAppContext) {
    cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.press(keys, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Wait until the keyboard is in `panel`.
fn until_in(fixture: &Fixture, panel: Panel, cx: &mut TestAppContext) {
    fixture.until(&format!("the keyboard in {panel:?}"), cx, |this, cx| {
        let view = this.shell.read(cx).current_view().unwrap();
        cx.update_window(this.window, |_, window, cx| view.read(cx).focused_panel(window, cx)).unwrap() == Some(panel)
    });
}

/// Wait until the Lead, which shows, has its thread, whose composer takes the keyboard when
/// it first shows.
fn until_lead_composer_shows(fixture: &Fixture, cx: &mut TestAppContext) {
    fixture.until("the Lead has its thread", cx, |this, cx| {
        let lead = this.shell.read(cx).lead.read(cx);
        lead.chats.get(&None).is_some_and(|chat| chat.shown_thread(cx).is_some())
    });
}

fn is_visible(fixture: &Fixture, panel: Panel) -> bool {
    panel.is_visible(&fixture.ide.read().window())
}

#[gpui_kit::test]
fn a_letter_goes_to_its_panel_then_hides_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    press(&fixture, &alt(Panel::Lead.letter()), cx);
    until_lead_composer_shows(&fixture, cx);
    for panel in [Panel::Projects, Panel::Right, Panel::Chat, Panel::Lead] {
        if !is_visible(&fixture, panel) {
            press(&fixture, &alt(panel.letter()), cx);
        }
        press(&fixture, &alt(Panel::Editor.letter()), cx);
        until_in(&fixture, Panel::Editor, cx);
        press(&fixture, &alt(panel.letter()), cx);
        until_in(&fixture, panel, cx);
        assert!(is_visible(&fixture, panel), "{panel:?} shows");
        press(&fixture, &alt(panel.letter()), cx);
        fixture.until("the panel hides", cx, |this, _| !is_visible(this, panel));
        press(&fixture, &alt(panel.letter()), cx);
        until_in(&fixture, panel, cx);
        assert!(is_visible(&fixture, panel), "{panel:?} shows again");
    }
}

#[gpui_kit::test]
fn the_keyboard_moves_to_the_panel_beside(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    for panel in [Panel::Editor, Panel::Projects] {
        press(&fixture, &alt(panel.letter()), cx);
        until_in(&fixture, panel, cx);
    }
    for (letter, panel) in [('l', Panel::Chat), ('l', Panel::Editor), ('l', Panel::Right), ('h', Panel::Editor)] {
        press(&fixture, &alt(letter), cx);
        until_in(&fixture, panel, cx);
    }
}

#[gpui_kit::test]
fn an_image_opened_from_the_explorer_takes_the_keyboard_from_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    press(&fixture, if cfg!(target_os = "macos") { "cmd-shift-e" } else { "ctrl-shift-e" }, cx);
    until_in(&fixture, Panel::Right, cx);
    let current = fixture.ide.read().current().unwrap();
    drop(current.send(Command::OpenFile { path: fixture.app.join("logo.png"), focus: true }));
    until_in(&fixture, Panel::Editor, cx);
}

#[gpui_kit::test]
fn shift_with_a_side_moves_the_edge_of_the_panel(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    if !is_visible(&fixture, Panel::Editor) {
        press(&fixture, &alt(Panel::Editor.letter()), cx);
        until_in(&fixture, Panel::Editor, cx);
    }
    let mut resize = |panel: Panel, letter: char| {
        press(&fixture, &alt(panel.letter()), cx);
        until_in(&fixture, panel, cx);
        press(&fixture, &alt(format!("shift-{letter}")), cx);
        let window = fixture.ide.read().window().clone();
        (window.projects_width, window.chat_width, window.right_panel_width)
    };
    assert_eq!(resize(Panel::Projects, 'l'), (Some(252.), None, None));
    assert_eq!(resize(Panel::Chat, 'h'), (Some(252.), Some(428.), None));
    assert_eq!(resize(Panel::Right, 'h'), (Some(252.), Some(428.), Some(372.)));
    assert_eq!(resize(Panel::Editor, 'l'), (Some(252.), Some(428.), Some(340.)));
}

#[gpui_kit::test]
fn shift_with_up_or_down_moves_the_edge_over_the_terminals(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    press(&fixture, &alt(Panel::Bottom.letter()), cx);
    until_in(&fixture, Panel::Bottom, cx);
    press(&fixture, &alt("shift-k"), cx);
    let higher = fixture.ide.read().window().bottom_panel_height.unwrap();
    press(&fixture, &alt("shift-j"), cx);
    let lower = fixture.ide.read().window().bottom_panel_height.unwrap();
    assert_eq!(higher - lower, 32.);
}

#[gpui_kit::test]
fn the_arrows_choose_a_project_and_enter_shows_it(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    let order: Vec<_> = fixture.ide.read().projects().iter().map(|project| project.path().to_path_buf()).collect();
    let (app, notes) = (order.iter().position(|path| *path == fixture.app).unwrap(), order.iter().position(|path| *path == fixture.notes).unwrap());
    press(&fixture, &alt(Panel::Projects.letter()), cx);
    until_in(&fixture, Panel::Projects, cx);
    // The thread of the project shown is a row between them.
    let keys: &[&str] = match app < notes {
        true => &["down", "down"],
        false => &["up"],
    };
    for key in keys {
        press(&fixture, key, cx);
    }
    press(&fixture, "enter", cx);
    fixture.until("the other project shows", cx, |this, _| this.ide.read().active() == Some(notes));
}

#[gpui_kit::test]
fn ctrl_page_down_steps_the_tabs_of_the_right_panel(cx: &mut TestAppContext) {
    use code_code_core::state::RightPanelTab;

    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    press(&fixture, &alt(Panel::Right.letter()), cx);
    until_in(&fixture, Panel::Right, cx);
    // The project has no tests, and no tab for them.
    for tab in [RightPanelTab::Search, RightPanelTab::Changes, RightPanelTab::Explorer] {
        press(&fixture, "ctrl-pagedown", cx);
        assert_eq!(fixture.ide.read().window().right_panel_tab(), tab);
        until_in(&fixture, Panel::Right, cx);
    }
}

#[gpui_kit::test]
fn going_to_a_panel_closes_the_palette(cx: &mut TestAppContext) {
    let fixture = Fixture::start(cx);
    let id = fixture.new_thread(cx);
    fixture.until_both_show(&id, &fixture.app, cx);
    press(&fixture, &alt('x'), cx);
    assert!(fixture.shows("command-palette", cx));
    press(&fixture, &alt(Panel::Projects.letter()), cx);
    until_in(&fixture, Panel::Projects, cx);
    assert!(!fixture.shows("command-palette", cx));
}
