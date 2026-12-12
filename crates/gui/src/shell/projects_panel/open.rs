//! Opening a project from the Projects panel: the button whose menu lists what a machine
//! opens, and the system's dialog that picks it on this machine.

use gpui_kit::component::IconName;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::*;

use super::super::Shell;
use code_code_core::plugin::remote::Opening;

use crate::ui::{buttons, prompts};

/// The button whose menu opens a project file or a folder of `machine` (`None` for this one).
pub(super) fn open_button(id: impl Into<ElementId>, machine: Option<String>, shell: &WeakEntity<Shell>, cx: &App) -> AnyElement {
    let shell = shell.clone();
    let project_files = shell.upgrade().map(|s| s.read(cx).project_file_openings(machine.as_deref())).unwrap_or_default();
    buttons::icon_button(id, IconName::Plus, "Add Project").dropdown_menu(move |menu, _, _| {
        project_files.iter().cloned().chain([Opening::Folder]).fold(menu, |menu, opening| {
            let (shell, machine) = (shell.clone(), machine.clone());
            menu.item(PopupMenuItem::new(opening.label().to_string()).on_click(move |_, window, cx| match &machine {
                Some(machine) => {
                    let _ = shell.update(cx, |s, cx| s.start_open_flow(machine, opening.clone(), window, cx));
                }
                None => prompt_open(shell.clone(), &opening, window, cx),
            }))
        })
    })
    .into_any_element()
}

/// Ask for the project file or the folder of `opening` to open.
fn prompt_open(shell: WeakEntity<Shell>, opening: &Opening, window: &mut Window, cx: &mut App) {
    let picked = prompts::pick_paths(&prompts::dialog_title(opening.label()), *opening == Opening::Folder, false, cx);
    window
        .spawn(cx, async move |cx| {
            if let Some(path) = picked.await.into_iter().next() {
                let _ = cx.update(|window, cx| shell.update(cx, |s, cx| s.open_project(path, window, cx)));
            }
        })
        .detach();
}
