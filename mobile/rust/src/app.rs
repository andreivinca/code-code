//! The app on a device: the machines kept in its folder, its key in the
//! platform's secret store, and the phone's screens in its window.

use std::path::Path;
use std::sync::Arc;

use agent_chat_ui::chat::PasteContent;
use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::{AnyWindowHandle, AppContext as _, Application, AsyncApp, ClipboardItem, TaskExt as _, WindowOptions};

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
pub type KeyboardContent = UnboundedReceiver<ClipboardItem>;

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
    let setup = Setup { profiles, chats, dial: Arc::new(SshDial::new(key)) };
    let runtime = tokio::runtime::Runtime::new()?;
    let handle = runtime.handle().clone();
    application.with_assets(Assets).run(move |cx| {
        fonts::add(cx);
        gpui_kit::init(cx);
        phone::init(handle, cx);
        if let Some(field) = soft_keyboard.field {
            keyboard::init(field, cx);
        }
        let opened = gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| cx.new(|cx| Phone::new(setup, window, cx)));
        cx.spawn(async move |cx| {
            let (window, _) = opened.await?;
            if let Some(content) = soft_keyboard.content {
                paste_into(window, content, cx).await;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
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
