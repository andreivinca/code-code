//! Questions asked in a dialog over the window, and the platform's dialogs that pick files.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Icon, WindowExt as _};
use gpui_kit::*;

use crate::ui::buttons;

/// How wide the circle around a question's icon is.
const BADGE_SIZE: Pixels = px(32.);

/// How much of its icon's color the circle has.
const BADGE_OPACITY: f32 = 0.15;

/// A question with a button for each answer, Cancel among them.
struct Question {
    icon: IconName,
    title: SharedString,
    /// What follows from the answers, under the title.
    detail: SharedString,
    /// The answer it asks for.
    answer: &'static str,
    /// Another way to go on.
    other: Option<&'static str>,
    /// Whether what `answer` does cannot be taken back: Enter cancels then, and gives the
    /// `answer` otherwise.
    dangerous: bool,
}

/// How the user went on from a [`Question`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Chosen {
    Answer,
    Other,
}

impl Question {
    /// Ask it over `window`; `None` when the user cancels.
    fn ask(self, window: &mut Window, cx: &mut App) -> impl Future<Output = Option<Chosen>> + use<> {
        let (chosen, answer) = smol::channel::bounded(1);
        let first_focus = cx.focus_handle();
        let focus = first_focus.clone();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let choose = |id: &'static str, label: &'static str, answer: Option<Chosen>| {
                let chosen = chosen.clone();
                Button::new(id).label(label).h(buttons::BUTTON_SIZE).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    if let Some(answer) = answer {
                        let _ = chosen.try_send(answer);
                    }
                })
            };
            let cancel = choose("cancel", "Cancel", None);
            let other = self.other.map(|label| choose("other", label, Some(Chosen::Other)));
            let go_on = choose("ok", self.answer, Some(Chosen::Answer));
            let (cancel, go_on) = match self.dangerous {
                true => (cancel.track_focus(&focus), go_on.danger()),
                false => (cancel, buttons::accent_button(go_on, cx).track_focus(&focus)),
            };
            let footer = DialogFooter::new().child(cancel).children(other).child(go_on);
            alert.centered().icon(self.badge(cx)).title(self.title.clone()).description(self.detail.clone()).footer(footer)
        });
        window.focus(&first_focus, cx);
        async move { answer.recv().await.ok() }
    }

    /// Its icon, in a circle of its color.
    fn badge(&self, cx: &App) -> Div {
        let color = match self.dangerous {
            true => cx.theme().danger,
            false => cx.theme().primary,
        };
        let icon = Icon::new(self.icon).size_4().text_color(color);
        div().flex().flex_none().items_center().justify_center().size(BADGE_SIZE).mr_1().rounded_full().bg(color.opacity(BADGE_OPACITY)).child(icon)
    }
}

/// The answer to "save your changes first?".
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveChoice {
    Save,
    Discard,
    Cancel,
}

/// Ask whether to save before something with unsaved changes closes.
/// `save` labels the saving answer ("Save", "Save All"); closing the dialog cancels.
pub fn ask_to_save(message: &str, save: &'static str, window: &mut Window, cx: &mut App) -> impl Future<Output = SaveChoice> + use<> {
    let question = Question {
        icon: IconName::Save,
        title: message.to_string().into(),
        detail: "What you changed is lost if you don't save it.".into(),
        answer: save,
        other: Some("Don't Save"),
        dangerous: false,
    };
    let answer = question.ask(window, cx);
    async move {
        match answer.await {
            Some(Chosen::Answer) => SaveChoice::Save,
            Some(Chosen::Other) => SaveChoice::Discard,
            None => SaveChoice::Cancel,
        }
    }
}

/// What to do with a document whose file something else wrote since it was read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiskChoice {
    /// Save over what was written.
    Overwrite,
    /// Take the file's text, throwing the unsaved changes away.
    Reload,
    Cancel,
}

/// Ask what to do as saving `title` would replace what something else wrote to its
/// file since it was read; closing the dialog cancels.
pub fn ask_about_disk_change(title: &str, window: &mut Window, cx: &mut App) -> impl Future<Output = DiskChoice> + use<> {
    let question = Question {
        icon: IconName::TriangleAlert,
        title: format!("{title} changed on disk since it was opened.").into(),
        detail: "Saving replaces what was written there. Reloading takes the file as it is now, and your unsaved changes are lost.".into(),
        answer: "Save Over It",
        other: Some("Reload"),
        dangerous: false,
    };
    let answer = question.ask(window, cx);
    async move {
        match answer.await {
            Some(Chosen::Answer) => DiskChoice::Overwrite,
            Some(Chosen::Other) => DiskChoice::Reload,
            None => DiskChoice::Cancel,
        }
    }
}

/// Ask before deleting `name` for good; `true` to delete.
pub fn confirm_delete(name: &str, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    confirm(IconName::Trash, format!("Delete '{name}'?"), "It is deleted permanently.".into(), "Delete", window, cx)
}

/// Ask before reverting the changes to `name` (a file, or "3 files"), which deletes it
/// (or some of them) when `deletes`: they are new; `true` to revert.
pub fn confirm_revert(name: &str, deletes: bool, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    let detail = match deletes {
        true => "They are lost. New files are deleted permanently.",
        false => "They are lost: the files go back to their last commit.",
    };
    confirm(IconName::RotateCcw, format!("Revert the changes to {name}?"), detail.into(), "Revert", window, cx)
}

/// Ask before closing project `name`, which takes it off the Projects list, as `detail`
/// says; `true` to close.
pub fn confirm_close_project(name: &str, detail: String, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    confirm(IconName::Trash, format!("Remove '{name}'?"), detail.into(), "Remove", window, cx)
}

/// Ask before something that cannot be taken back, which `answer` names; `true` to do it.
fn confirm(icon: IconName, title: String, detail: SharedString, answer: &'static str, window: &mut Window, cx: &mut App) -> impl Future<Output = bool> + use<> {
    let question = Question { icon, title: title.into(), detail, answer, other: None, dangerous: true };
    let answer = question.ask(window, cx);
    async move { answer.await.is_some() }
}

/// What the dialog of the menu entry `menu_label` says it picks: the entry without
/// the dots that say it asks ("Open Folder..." asks to "Open Folder").
pub fn dialog_title(menu_label: &str) -> String {
    menu_label.trim_end_matches("...").to_string()
}

/// Ask for files, or for folders (`folders`), in a dialog that says `title`; several
/// when `multiple`. None when the dialog is closed without a choice.
pub fn pick_paths(title: &str, folders: bool, multiple: bool, cx: &mut App) -> impl Future<Output = Vec<PathBuf>> + use<> {
    let picked = cx.prompt_for_paths(PathPromptOptions { files: !folders, directories: folders, multiple, prompt: Some(title.to_string().into()) });
    async move {
        match picked.await {
            Ok(Ok(Some(paths))) => paths,
            _ => Vec::new(),
        }
    }
}

/// Ask where to write a new file, in a dialog opened at `directory` with `name` offered.
/// None when the dialog is closed without a choice.
pub fn pick_new_path(directory: &Path, name: &str, cx: &mut App) -> impl Future<Output = Option<PathBuf>> + use<> {
    let picked = cx.prompt_for_new_path(directory, Some(name));
    async move {
        match picked.await {
            Ok(Ok(path)) => path,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{App, AppContext as _, Context, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, VisualTestContext, Window, div};

    use super::{SaveChoice, ask_to_save, confirm_close_project};

    struct Nothing;

    impl Render for Nothing {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// What `ask` hears once `press` has answered the question it puts over a window.
    #[track_caller]
    fn answered<A, F>(cx: &mut TestAppContext, ask: impl FnOnce(&mut Window, &mut App) -> F, press: impl FnOnce(&mut VisualTestContext)) -> A
    where
        A: 'static,
        F: Future<Output = A> + 'static,
    {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Nothing);
            gpui_kit::base::Root::new(view, window, cx)
        });
        let answer = cx.update(ask);
        let answer = cx.foreground_executor().spawn(answer);
        settle(cx);
        assert!(cx.update(|window, cx| window.has_active_dialog(cx)), "nothing was asked");
        press(cx);
        settle(cx);
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)), "the question stayed");
        answer.now_or_never().expect("the answer came")
    }

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        cx.run_until_parked();
    }

    fn click(label: &'static str) -> impl FnOnce(&mut VisualTestContext) {
        move |cx| {
            let at = cx.update(|window, _| window.find_by_label(label).bounds().center());
            cx.simulate_click(at, Modifiers::default());
        }
    }

    fn press(key: &'static str, cx: &mut VisualTestContext) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
        cx.simulate_event(KeyUpEvent { keystroke });
    }

    #[gpui_kit::test]
    fn a_project_is_removed_only_when_the_user_says_so(cx: &mut TestAppContext) {
        let ask = |window: &mut Window, cx: &mut App| confirm_close_project("shop", "Its files stay.".into(), window, cx);
        assert!(answered(cx, ask, click("Remove")));
        assert!(!answered(cx, ask, click("Cancel")));
        assert!(!answered(cx, ask, |cx| press("escape", cx)));
        assert!(!answered(cx, ask, |cx| press("enter", cx)));
    }

    #[gpui_kit::test]
    fn unsaved_work_is_saved_dropped_or_kept_open(cx: &mut TestAppContext) {
        let ask = |window: &mut Window, cx: &mut App| ask_to_save("Save changes to a.rs?", "Save", window, cx);
        assert!(answered(cx, ask, click("Save")) == SaveChoice::Save);
        assert!(answered(cx, ask, |cx| press("enter", cx)) == SaveChoice::Save);
        assert!(answered(cx, ask, click("Don't Save")) == SaveChoice::Discard);
        assert!(answered(cx, ask, click("Cancel")) == SaveChoice::Cancel);
    }
}
