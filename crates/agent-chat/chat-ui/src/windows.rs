// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/windows.rs, and changed: one kind of window, the chat, with no session to restore, or chats inside another program's window, whose rows find their store by their thread.
//! Windows: each shows one thread, with its own connection to the host.

use crate::chat::ChatView;
use crate::project_threads::ChatScope;
use crate::store::{AppStore, Open};
use agent_chat_connect::Where;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Global, TitlebarOptions, WindowBounds,
    WindowOptions, point, px, size,
};

/// Process-wide context every window needs to start its store.
pub struct AppEnv {
    pub runtime: crate::host::Runtime,
    /// The stores of the chats that show in each window.
    open: Vec<(AnyWindowHandle, gpui_kit::WeakEntity<AppStore>)>,
}
impl Global for AppEnv {}

pub fn init(runtime: crate::host::Runtime, cx: &mut App) {
    crate::host::init(cx);
    cx.set_global(AppEnv {
        runtime,
        open: Vec::new(),
    });
}

/// The store of the chat in `window` that holds `thread`: the one chat of a
/// chat window, or one of the chats another program's window shows.
pub(crate) fn store_of(
    window: &gpui_kit::Window,
    thread: &loft_protocol::ThreadId,
    cx: &App,
) -> Option<gpui_kit::Entity<AppStore>> {
    let handle = window.window_handle();
    cx.try_global::<AppEnv>()?
        .open
        .iter()
        .filter(|(open, _)| *open == handle)
        .filter_map(|(_, store)| store.upgrade())
        .find(|store| store.read(cx).threads.contains_key(thread))
}

/// The chat of `store` shows in `window`, another program's, from now on,
/// beside the others that show there: what its rows open goes to `store`.
pub fn embed(window: AnyWindowHandle, store: &gpui_kit::Entity<AppStore>, cx: &mut App) {
    let env = cx.global_mut::<AppEnv>();
    env.open.retain(|(open, s)| {
        s.upgrade().is_some() && !(*open == window && s == &store.downgrade())
    });
    env.open.push((window, store.downgrade()));
}

/// Open a window on the thread `open`, with the agents on `place`.
pub fn open_window(place: Where, open: Open, cx: &mut App) {
    let runtime = cx.global::<AppEnv>().runtime.clone();
    let title: gpui_kit::SharedString = match place.machine() {
        Some(machine) => format!("Agent chat — {machine}").into(),
        None => "Agent chat".into(),
    };
    let start_on_list = matches!(open, Open::List { .. });
    let store = cx.new(|cx| AppStore::new(runtime, place, open, ChatScope::Standalone, cx));
    let bounds = Bounds::centered(None, size(px(920.), px(820.)), cx);
    let opening = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(480.), px(400.))),
            titlebar: Some(TitlebarOptions {
                title: Some(title),
                appears_transparent: false,
                traffic_light_position: Some(point(px(16.), px(18.))),
            }),
            ..Default::default()
        },
        cx,
        {
            let store = store.clone();
            move |window, cx| cx.new(|cx| ChatView::new(store.clone(), start_on_list, window, cx))
        },
    );
    let weak = store.downgrade();
    cx.spawn(async move |cx| match opening.await {
        Ok((handle, _)) => {
            cx.update(|cx| {
                let env = cx.global_mut::<AppEnv>();
                env.open.retain(|(_, s)| s.upgrade().is_some());
                env.open.push((handle, weak));
            });
        }
        Err(err) => tracing::error!("open window: {err:#}"),
    })
    .detach();
}
