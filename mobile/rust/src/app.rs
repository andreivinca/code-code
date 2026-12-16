//! The app on a device: the machines kept in its folder, its key in the
//! platform's secret store, and the phone's screens in its window.

use std::path::Path;
use std::sync::Arc;

use agent_chat_ui::chat::PasteContent;
use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc::Receiver;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Application, AsyncApp, ClipboardItem, TaskExt as _, WindowOptions};

use crate::assets::Assets;
use crate::chats::Chats;
use crate::fonts;
use crate::keyboard::{self, TellField};
use crate::machine::SshDial;
use crate::phone::{self, Phone, Setup};
use crate::profiles::Profiles;
use crate::secrets::{self, Secrets};

/// What the soft keyboard pastes from its own clipboard (images it offers), on a
/// platform that hands it over.
pub type KeyboardContent = Receiver<ClipboardItem>;

/// The most the soft keyboard may paste at once, in bytes: what a chat attaches.
pub const MAX_PASTED_BYTES: usize = agent_chat_ui::MAX_ATTACHMENT_BYTES;

/// What the platform's soft keyboard does for the app beyond GPUI, where it does.
#[derive(Default)]
pub struct SoftKeyboard {
    /// What it pastes from its own clipboard, for the focused composer.
    pub content: Option<KeyboardContent>,
    /// Tells it what the focused field is for ([`keyboard`]).
    pub field: Option<TellField>,
}

/// Run the app on `application` (the platform's GPUI application), keeping
/// its machines in `dir` and its key in `secrets`, its text fields typed into
/// with `soft_keyboard`. Returns when the app ends, on a phone never.
pub fn run(application: Application, dir: &Path, secrets: &dyn Secrets, soft_keyboard: SoftKeyboard) -> Result<()> {
    let key = secrets::device_key(secrets)?;
    let (profiles, chats) = (Profiles::load(dir)?, Chats::load(dir)?);
    let runtime = tokio::runtime::Runtime::new()?;
    let handle = runtime.handle().clone();
    let setup = Setup { profiles, chats, dial: Arc::new(SshDial::new(key)), runtime: handle };
    application.with_assets(Assets).run(move |cx| {
        install(setup, WindowOptions::default(), soft_keyboard, cx);
        cx.activate(true);
    });
    Ok(())
}

/// Install the phone into `cx`, an application running with [`Assets`]: its
/// fonts, GPUI's components, its screens working on `setup`'s runtime, the
/// `soft_keyboard`, and one window of `options` showing `setup`'s machines.
pub fn install(setup: Setup, options: WindowOptions, soft_keyboard: SoftKeyboard, cx: &mut App) {
    fonts::add(cx);
    gpui_kit::init(cx);
    phone::init(setup.runtime.clone(), cx);
    if let Some(field) = soft_keyboard.field {
        keyboard::init(field, cx);
    }
    let opened = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Phone::new(setup, window, cx)));
    cx.spawn(async move |cx| {
        let (window, _) = opened.await?;
        if let Some(content) = soft_keyboard.content {
            paste_into(window, content, cx).await;
        }
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Paste what `keyboard` brings into the composer focused in `window`, as it comes,
/// until the window or the keyboard is gone.
async fn paste_into(window: AnyWindowHandle, mut keyboard: KeyboardContent, cx: &mut AsyncApp) {
    while let Some(item) = keyboard.next().await {
        if window.update(cx, |_, window, cx| window.dispatch_action(Box::new(PasteContent(item)), cx)).is_err() {
            return;
        }
    }
}
