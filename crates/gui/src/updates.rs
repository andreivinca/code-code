//! Checking for a newer code-code: at startup, every few hours after, and when the
//! user asks from the main menu. A newer release shows in the status bar, which links
//! to its page; nothing is downloaded or replaced.

use std::time::Duration;

use code_code_core::update::{self, Release};
use gpui_kit::*;

/// How long the app waits between two checks of its own.
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// What the last check found.
#[derive(Clone, Default)]
enum Found {
    #[default]
    Nothing,
    Checking,
    UpToDate,
    Newer(Release),
    Failed(String),
}

/// The app's checks for a newer release and what they found.
#[derive(Default)]
struct Updates {
    found: Found,
    /// Whether the user asked for the running check or the last one, so the status bar
    /// shows its answer even when there is no newer release.
    asked: bool,
}

impl Global for Updates {}

/// What the status bar shows about updates, while it shows something.
pub struct Notice {
    pub label: SharedString,
    pub tooltip: SharedString,
    /// The page of the newer release, which a click opens; without one a click hides the notice.
    pub url: Option<String>,
}

/// Check now, and then every [`INTERVAL`], for as long as the app runs.
pub fn start(cx: &mut App) {
    cx.set_global(Updates::default());
    cx.spawn(async move |cx| {
        loop {
            check(false, cx).await;
            cx.background_executor().timer(INTERVAL).await;
        }
    })
    .detach();
}

/// Check now because the user asked: the status bar shows the answer, whatever it is.
pub fn check_now(cx: &mut App) {
    cx.spawn(async move |cx| check(true, cx).await).detach();
}

/// What the status bar shows about updates now, if anything.
pub fn notice(cx: &App) -> Option<Notice> {
    let updates = cx.try_global::<Updates>()?;
    let (label, tooltip, url) = match &updates.found {
        Found::Newer(release) => {
            (format!("Update available: {}", release.tag), format!("code-code {} is out (this is {}). Click to open its page.", release.tag, update::CURRENT), Some(release.url.clone()))
        }
        _ if !updates.asked => {
            return None;
        }
        Found::Nothing | Found::Checking => ("Checking for updates…".to_string(), "Asking GitHub for the latest release".to_string(), None),
        Found::UpToDate => (format!("code-code {} is up to date", update::CURRENT), "Click to hide".to_string(), None),
        Found::Failed(error) => ("Could not check for updates".to_string(), format!("{error} (click to hide)"), None),
    };
    Some(Notice { label: label.into(), tooltip: tooltip.into(), url })
}

/// Hide the answer to the user's check.
pub fn dismiss(cx: &mut App) {
    cx.update_global::<Updates, _>(|updates, _| updates.asked = false);
    cx.refresh_windows();
}

/// Ask GitHub for the latest release, off the UI thread. A check of the app's own that
/// fails keeps what the last one found.
async fn check(asked: bool, cx: &mut AsyncApp) {
    if asked {
        cx.update(|cx| set(Some(Found::Checking), true, cx));
    }
    let result = cx.background_executor().spawn(async { update::newer_release() }).await;
    let found = match result {
        Ok(Some(release)) => Some(Found::Newer(release)),
        Ok(None) => Some(Found::UpToDate),
        Err(error) if asked => Some(Found::Failed(format!("{error:#}"))),
        Err(_) => None,
    };
    cx.update(|cx| set(found, asked, cx));
}

/// Keep `found`, if any, and whether the user asked, and redraw the status bars.
fn set(found: Option<Found>, asked: bool, cx: &mut App) {
    cx.update_global::<Updates, _>(|updates, _| {
        if let Some(found) = found {
            updates.found = found;
        }
        updates.asked |= asked;
    });
    cx.refresh_windows();
}
