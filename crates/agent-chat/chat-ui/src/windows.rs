// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/windows.rs, and changed: embedded chats find their store by window and thread.
//! Route a thread's file and image links to its store in the embedding window.

use crate::store::AppStore;
use gpui_kit::{AnyWindowHandle, App, Global};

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

/// The store of the chat in `window` that holds `thread`.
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
