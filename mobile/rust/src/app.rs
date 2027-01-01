//! The app on a device: the machines kept in its folder, its key in the
//! platform's secret store, and the phone's screens in its window.

use std::path::Path;
use std::sync::Arc;

use agent_chat_ui::chat::PasteContent;
use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc::{Receiver, UnboundedReceiver};
use futures::future::join;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Application, AsyncApp, ClipboardItem, Entity, TaskExt as _, WindowOptions};

use crate::assets::Assets;
use crate::chats::Chats;
use crate::fonts;
use crate::machine::SshDial;
use crate::phone::{self, CanOpen, Phone, Setup};
use crate::profiles::Profiles;
use crate::secrets::{self, Secrets};

/// What the soft keyboard pastes from its own clipboard (images it offers), on a
/// platform that hands it over.
pub type KeyboardContent = Receiver<ClipboardItem>;

/// The links to code-code the user opens (`codecode://…`), on a platform that hands them over.
pub type Links = UnboundedReceiver<String>;

/// What the platform hands the app while it runs.
#[derive(Default)]
pub struct FromPlatform {
    pub keyboard: Option<KeyboardContent>,
    pub links: Option<Links>,
    pub can_open: Option<CanOpen>,
}

/// The most the soft keyboard may paste at once, in bytes: what a chat attaches.
pub const MAX_PASTED_BYTES: usize = agent_chat_ui::MAX_ATTACHMENT_BYTES;

/// The folder of the app's own where the messages not sent yet are.
const OUTBOX_FOLDER: &str = "outbox";

/// Run the app on `application` (the platform's GPUI application), keeping
/// its machines in `dir` and its key in `secrets`, taking what comes `from_platform`.
/// The machines it connects to know it as `device`.
/// Returns when the app ends, on a phone never.
pub fn run(application: Application, dir: &Path, secrets: &dyn Secrets, device: &str, from_platform: FromPlatform) -> Result<()> {
    let key = secrets::device_key(secrets)?;
    let (profiles, chats) = (Profiles::load(dir)?, Chats::load(dir)?);
    let runtime = tokio::runtime::Runtime::new()?;
    let handle = runtime.handle().clone();
    let setup = Setup { profiles, chats, outbox: dir.join(OUTBOX_FOLDER), dial: Arc::new(SshDial::new(key, device)), runtime: handle };
    application.with_assets(gpui_kit_material::icons::Assets::with(Assets)).run(move |cx| {
        install(setup, WindowOptions::default(), from_platform, cx);
        cx.activate(true);
    });
    Ok(())
}

/// Install the phone into `cx`, an application running with [`Assets`]: its
/// fonts, GPUI's components, its screens working on `setup`'s runtime, what comes
/// `from_platform`, and one window of `options` showing `setup`'s machines.
pub fn install(setup: Setup, options: WindowOptions, from_platform: FromPlatform, cx: &mut App) {
    fonts::add(cx);
    gpui_kit::init(cx);
    phone::init(setup.runtime.clone(), cx);
    let FromPlatform { keyboard, links, can_open } = from_platform;
    if let Some(can_open) = can_open {
        cx.set_global(can_open);
    }
    let opened = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Phone::new(setup, window, cx)));
    cx.spawn(async move |cx| {
        let (window, phone) = opened.await?;
        let mut linked = cx.clone();
        let pasting = async {
            if let Some(content) = keyboard {
                paste_into(window, content, cx).await;
            }
        };
        let linking = async {
            if let Some(links) = links {
                open_links(window, phone, links, &mut linked).await;
            }
        };
        join(pasting, linking).await;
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

/// Have `phone`, in `window`, open the `links` the user opens, as they come, until the
/// window is gone.
async fn open_links(window: AnyWindowHandle, phone: Entity<Phone>, mut links: Links, cx: &mut AsyncApp) {
    while let Some(link) = links.next().await {
        if window.update(cx, |_, window, cx| phone.update(cx, |phone, cx| phone.open_link(&link, window, cx))).is_err() {
            return;
        }
    }
}
