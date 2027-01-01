//! Renaming a thread from where it is listed: the menu of its row, and the phone's prompt for
//! its new title, which it has at once.

use agent_chat_model::renaming::new_title;
use agent_chat_model::threads::row_title;
use code_code_touch_kit::{ContextSheetExt, SheetHeader, open_menu};
use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::{AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Task, TestSupportExt as _, Window, div};
use loft_protocol::{Request, ThreadId};

use crate::store::AppStore;

/// The row of a thread in a list, which a right click, or a long press on a phone, opens a
/// menu on.
pub trait ThreadMenu: ContextMenuExt + ContextSheetExt + IntoElement + 'static {
    /// The menu of the thread called `title`, whose Rename does `rename`.
    fn thread_menu(self, title: impl Into<SharedString>, phone: bool, rename: impl Fn(&mut Window, &mut App) + Clone + 'static) -> AnyElement {
        let item = move || {
            let rename = rename.clone();
            PopupMenuItem::new("Rename").on_click(move |_, window, cx| rename(window, cx))
        };
        if !phone {
            return self.context_menu(move |menu, _, _| menu.item(item())).into_any_element();
        }
        let title = title.into();
        self.context_sheet(move |window, cx| open_menu(SheetHeader::named(title.clone()), vec![item().icon(IconName::Pencil)], |_| {}, window, cx)).into_any_element()
    }
}

impl<T: ContextMenuExt + ContextSheetExt + IntoElement + 'static> ThreadMenu for T {}

/// A thread the user renames.
#[derive(Clone)]
pub struct ThreadRename {
    /// A client of the thread's host.
    store: Entity<AppStore>,
    thread: ThreadId,
}

impl ThreadRename {
    pub fn new(store: Entity<AppStore>, thread: ThreadId) -> Self {
        Self { store, thread }
    }

    /// The title it has; `None` once it is gone.
    pub fn current(&self, cx: &App) -> Option<String> {
        self.store.read(cx).workspace.thread(&self.thread).map(|thread| row_title(thread).to_owned())
    }

    /// Ask in `window` for its new title, starting from the one it has, in a dialog a finger
    /// can use. The desktop asks in its palette.
    pub fn ask(self, window: &mut Window, cx: &mut App) {
        let Some(current) = self.current(cx) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).default_value(current.clone());
            input.set_selected_range(0..current.len(), cx);
            input
        });
        let field = input.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (rename, input, current) = (self.clone(), input.clone(), current.clone());
            alert
                .title("Rename Thread")
                .child(div().id("thread-title").test_support().child(Input::new(&input)))
                .show_cancel(true)
                .ok_text("Rename")
                .on_ok(move |_, window, cx| {
                    let typed = input.read(cx).value();
                    rename.answer(&current, &typed, window, cx);
                    true
                })
        });
        field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// The user, asked for a new title while it was called `current`, typed `typed`. Nothing,
    /// or the same, leaves it as it is.
    pub fn answer(&self, current: &str, typed: &str, window: &mut Window, cx: &mut App) {
        if let Some(title) = new_title(current, typed) {
            self.rename(title, window, cx);
        }
    }

    /// Call it `title`, saying in `window` when that fails.
    fn rename(&self, title: String, window: &mut Window, cx: &mut App) {
        let renaming = self.store.update(cx, |store, cx| store.rename(&self.thread, title, cx));
        window
            .spawn(cx, async move |cx| {
                let Err(error) = renaming.await else {
                    return;
                };
                let _ = cx.update(|window, cx| {
                    let failed = Notification::new().title("Could not rename the thread").message(error).with_type(NotificationType::Error);
                    window.push_notification(failed, cx);
                });
            })
            .detach();
    }
}

impl AppStore {
    /// Call the thread `id` `title`, which it is called here from now on; the task says why
    /// its host did not take that, and it has its title of before again.
    fn rename(&mut self, id: &ThreadId, title: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        self.renames.start(&mut self.workspace.threads, id, &title);
        cx.notify();
        let (answer, answered) = tokio::sync::oneshot::channel();
        let id = id.clone();
        self.request_result(Request::RenameThread { thread_id: id.clone(), title }, cx, move |store, result, cx| {
            store.renames.answered(&mut store.workspace.threads, &id, result.is_ok());
            cx.notify();
            let _ = answer.send(result.map(drop).map_err(|error| error.message));
        });
        cx.foreground_executor().spawn(async move { answered.await.unwrap_or(Ok(())) })
    }

    /// Call the thread `id` `title`, as its user typed after `/rename`.
    pub(crate) fn rename_as_typed(&mut self, id: &ThreadId, title: String, cx: &mut Context<Self>) {
        let renaming = self.rename(id, title, cx);
        cx.spawn(async move |store, cx| {
            if let Err(error) = renaming.await {
                let _ = store.update(cx, |store, cx| store.toast_error(error, cx));
            }
        })
        .detach();
    }
}
