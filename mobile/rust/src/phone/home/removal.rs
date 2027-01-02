//! Removing a project from its machine's list, as the desktop's Projects panel does: the
//! machine says what is unsaved in the project, the user answers for exactly that, and the
//! machine closes it as they answered. Its files stay on the machine's disk, unless it is a
//! copy that tests run on.

use std::collections::BTreeSet;
use std::path::PathBuf;

use code_code_core::plugin::remote::{RemoteCloseReview, RemoteProjectInfo, ReviewedClose, UnsavedDocument, removal_detail};
use code_code_remote_client::{Session, calls};
use code_code_touch_kit::{SheetHeader, open_menu};
use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::{App, Context, Entity, ParentElement as _, Point, SharedString, WeakEntity, Window};

use super::HomeScreen;
use crate::machine::Machine;

/// A project the user removes from the list of its machine.
#[derive(Clone)]
struct Removal {
    machine: Entity<Machine>,
    /// The connection the user asked through: the machine's review is known only to it.
    seen: Session,
    path: PathBuf,
    name: String,
    /// What the user is told it does.
    detail: String,
}

impl HomeScreen {
    /// The menu of what can be done with `project` of machine `id`.
    pub(super) fn project_menu(&self, id: &str, project: &RemoteProjectInfo, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let (home, id, project) = (cx.entity().downgrade(), id.to_owned(), project.clone());
        move |window, cx| {
            let (home, id, project) = (home.clone(), id.clone(), project.clone());
            let header = SheetHeader::named(project.name.clone());
            let remove = PopupMenuItem::new("Remove from code-code").icon(IconName::Trash).danger().on_click(move |_, window, cx| {
                let _ = home.update(cx, |home, cx| home.review_removal(&id, &project, window, cx));
            });
            open_menu(header, vec![remove], |_| {}, window, cx);
        }
    }

    /// Have machine `id` say what is unsaved in `project`, then ask the user about it,
    /// unless they left the screen meanwhile.
    fn review_removal(&mut self, id: &str, project: &RemoteProjectInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        let connected = self.fleet.read(cx).connected(id).cloned().and_then(|machine| Some((machine.read(cx).session()?, machine)));
        let Some((seen, machine)) = connected else {
            self.not_removed(&project.name, &anyhow::anyhow!("the machine isn't connected"), cx);
            return;
        };
        let removal = Removal { machine, seen, path: project.path.clone(), name: project.name.clone(), detail: removal_detail(project.tests_of.as_ref()) };
        let path = removal.path.clone();
        let reviewing = removal.machine.read(cx).change(&removal.seen, move |session| async move { session.call(calls::review_close(path)).await });
        cx.spawn_in(window, async move |this, cx| {
            let reviewed = reviewing.await;
            let _ = this.update_in(cx, |this, window, cx| match reviewed {
                Ok(review) if this.visible => ask(cx.entity().downgrade(), removal, review, window, cx),
                Ok(_) => {}
                Err(err) => this.not_removed(&removal.name, &err, cx),
            });
        })
        .detach();
    }

    /// Have the machine close the project of `removal`, which it reviewed as `review`, as
    /// `how` says. The project leaves the list once the machine says its projects changed.
    fn remove_project(&mut self, removal: Removal, review: u64, how: ReviewedClose, cx: &mut Context<Self>) {
        let closing = removal.machine.read(cx).change(&removal.seen, move |session| async move { session.call(calls::close_reviewed(review, how)).await });
        cx.spawn(async move |this, cx| {
            if let Err(err) = closing.await {
                let _ = this.update(cx, |this, cx| this.not_removed(&removal.name, &err, cx));
            }
        })
        .detach();
    }

    /// Say at the top of the list, scrolled there, why the project `name` wasn't removed.
    fn not_removed(&mut self, name: &str, err: &anyhow::Error, cx: &mut Context<Self>) {
        self.error = Some(format!("Could not remove {name}: {err:#}"));
        self.scroll.set_offset(Point::default());
        cx.notify();
    }
}

/// Ask the user whether to remove the project of `removal` or, when its `review` found
/// anything unsaved, whether to save that first; then have `home` do as they answer.
fn ask(home: WeakEntity<HomeScreen>, removal: Removal, review: RemoteCloseReview, window: &mut Window, cx: &mut App) {
    let RemoteCloseReview { review, unsaved } = review;
    let (name, detail) = (removal.name.clone(), removal.detail.clone());
    let answer = move |how: ReviewedClose, cx: &mut App| {
        let _ = home.update(cx, |home, cx| home.remove_project(removal.clone(), review, how, cx));
    };
    if unsaved.is_empty() {
        ask_to_remove(&name, detail, answer, window, cx);
    } else {
        ask_to_save(&name, &unsaved, answer, window, cx);
    }
}

/// Ask whether to remove the project `name`, which has nothing unsaved and is removed as `detail` says.
fn ask_to_remove(name: &str, detail: String, answer: impl Fn(ReviewedClose, &mut App) + Clone + 'static, window: &mut Window, cx: &mut App) {
    let title = SharedString::from(format!("Remove '{name}' from code-code?"));
    let detail = SharedString::from(detail);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let answer = answer.clone();
        alert
            .title(title.clone())
            .description(detail.clone())
            .show_cancel(true)
            .ok_text("Remove")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                answer(ReviewedClose::Save, cx);
                true
            })
    });
}

/// Ask whether to save the `unsaved` documents of the project `name` before removing it.
fn ask_to_save(name: &str, unsaved: &[UnsavedDocument], answer: impl Fn(ReviewedClose, &mut App) + Clone + 'static, window: &mut Window, cx: &mut App) {
    let title = SharedString::from(format!("Remove '{name}' from code-code?"));
    let places: Vec<&str> = unsaved.iter().map(|document| document.place.as_str()).collect::<BTreeSet<_>>().into_iter().collect();
    let question = SharedString::from(format!("Save changes to {} file(s) in {name} ({}) before closing it?", unsaved.len(), places.join(", ")));
    window.open_alert_dialog(cx, move |alert, _, _| {
        let (save, save_by_key, discard) = (answer.clone(), answer.clone(), answer.clone());
        let footer = DialogFooter::new()
            .child(Button::new("cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
            .child(Button::new("discard").label("Don't Save").danger().on_click(move |_, window, cx| {
                window.close_dialog(cx);
                discard(ReviewedClose::Discard, cx);
            }))
            .child(Button::new("save").label("Save All").primary().on_click(move |_, window, cx| {
                window.close_dialog(cx);
                save(ReviewedClose::Save, cx);
            }));
        alert.title(title.clone()).description(question.clone()).footer(footer).on_ok(move |_, _, cx| {
            save_by_key(ReviewedClose::Save, cx);
            true
        })
    });
}
