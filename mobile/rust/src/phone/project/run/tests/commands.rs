//! The commands that can test the project, from the button joined to Run Tests: the user chooses
//! among them, adds to them, and changes and removes the added ones, as in the desktop's list.

use code_code_core::state::TestCommandChange;
use code_code_touch_kit::{PalettePrompt, SheetHeader, bottom_sheet, close_bottom_sheet, sheet_body, sheet_group, sheet_sections_height};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px};

use super::TestsView;
use crate::phone::colors::Palette;
use crate::phone::ui;

/// Offer the commands of `view`'s project. They show as they are while the sheet is open.
pub(super) fn open(view: Entity<TestsView>, window: &mut Window, cx: &mut App) {
    bottom_sheet(window, cx, |_| {}, move |_, cx| {
        let p = Palette::of(cx);
        let commands = rows(&view, &p, cx);
        let height = sheet_sections_height([commands.len() + 1]);
        let body = sheet_body().child(sheet_group(commands, cx)).child(sheet_group([add(&view, &p)], cx));
        (SheetHeader::new("What Runs the Tests", IconName::FlaskConical), height, body)
    });
}

/// A row for each command: those of the project's kind, then those the user added.
fn rows(view: &Entity<TestsView>, p: &Palette, cx: &App) -> Vec<AnyElement> {
    let tests = view.read(cx).list.known();
    let chosen = tests.command();
    let known = tests.commands.iter().map(|command| (command, false));
    let all = known.chain(tests.added.added.iter().map(|command| (command, true)));
    all.enumerate().map(|(ix, (command, is_added))| row(view, ix, command, is_added, chosen == Some(command), p)).collect()
}

/// The command numbered `ix` of the list: tapped, it runs the tests from now on. An added one can
/// be changed and removed.
fn row(view: &Entity<TestsView>, ix: usize, command: &str, is_added: bool, is_chosen: bool, p: &Palette) -> AnyElement {
    let (chooses, picked) = (view.clone(), command.to_string());
    let choice = ui::choice(SharedString::from(format!("tests-command-{ix}")), command.to_string(), is_chosen, p, move |_, window, cx| {
        close_bottom_sheet(window, cx);
        chooses.update(cx, |view, cx| view.change_commands(TestCommandChange::Choose { command: picked.clone(), replaces: None }, cx));
    });
    let row = h_flex().w_full().child(div().flex_1().min_w_0().font_family(p.mono.clone()).child(choice));
    match is_added {
        true => with_buttons(row, view, ix, command, p).into_any_element(),
        false => row.child(ui::detail("Default", p.muted_foreground).flex_none().pr(p.gutter)).into_any_element(),
    }
}

/// `row` with what changes and removes its added `command`.
fn with_buttons(row: Div, view: &Entity<TestsView>, ix: usize, command: &str, p: &Palette) -> Div {
    let (edits, edited) = (view.clone(), command.to_string());
    let edit = ui::header_button(SharedString::from(format!("edit-tests-command-{ix}")), IconName::Pencil, "Edit", p).on_click(move |_, window, cx| {
        close_bottom_sheet(window, cx);
        ask(&edits, Some(edited.clone()), window, cx);
    });
    let (removes, removed) = (view.clone(), command.to_string());
    let remove = ui::header_button(SharedString::from(format!("remove-tests-command-{ix}")), IconName::Trash, "Delete", p).on_click(move |_, _, cx| {
        removes.update(cx, |view, cx| view.change_commands(TestCommandChange::Remove(removed.clone()), cx));
    });
    row.child(edit).child(remove)
}

/// The row that adds a command.
fn add(view: &Entity<TestsView>, p: &Palette) -> AnyElement {
    let view = view.clone();
    let content = h_flex().px(p.gutter).gap_3().child(Icon::new(IconName::Plus).with_size(px(18.))).child("Add Config");
    let row = code_code_touch_kit::pressable("add-tests-command", content, p.touch, p.foreground, move |_, window, cx| {
        close_bottom_sheet(window, cx);
        ask(&view, None, window, cx);
    });
    div().id("add-tests-command-row").test_support().child(row).into_any_element()
}

/// Ask for a command that runs the tests from now on: in place of the added one `replaces`, or
/// beside the others for `None`. None typed changes nothing.
fn ask(view: &Entity<TestsView>, replaces: Option<String>, window: &mut Window, cx: &mut App) {
    let view = view.clone();
    let value = replaces.clone().unwrap_or_default();
    let prompt = PalettePrompt { id: "tests-command", icon: IconName::SquareTerminal, placeholder: "The command that runs the tests".into(), value };
    let take = move |typed: &str, _: &mut Window, cx: &mut App| {
        let command = typed.trim().to_string();
        if !command.is_empty() {
            view.update(cx, |view, cx| view.change_commands(TestCommandChange::Choose { command, replaces: replaces.clone() }, cx));
        }
    };
    prompt.ask(take, window, cx);
}
