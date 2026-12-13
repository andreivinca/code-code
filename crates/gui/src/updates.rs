//! Checking for a newer code-code: at startup, every few hours after, and when the
//! user asks from the main menu. A newer release shows in the status bar. Nothing is
//! downloaded or installed until the user clicks it: on Windows a click downloads its
//! installer, and a second click closes code-code (asking to save first, as closing
//! does), installs the release and opens code-code again. Elsewhere a click opens the
//! release's page.

use std::path::PathBuf;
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
    /// The user asked to install the newer release; its installer is downloading.
    Downloading(Release),
    /// The release's installer is downloaded, waiting for the user to restart into it.
    Downloaded(Release, PathBuf),
    /// Downloading or starting the release's installer failed; a click tries again.
    InstallFailed(Release, String),
}

impl Found {
    /// Whether the user started installing a release, which checks leave alone.
    fn installing(&self) -> bool {
        matches!(self, Found::Downloading(_) | Found::Downloaded(..) | Found::InstallFailed(..))
    }
}

/// The app's checks for a newer release and what they found.
#[derive(Default)]
pub(crate) struct Updates {
    found: Found,
    /// Whether the user asked for the running check or the last one, so the status bar
    /// shows its answer even when there is no newer release.
    asked: bool,
    /// Whether the user clicked to restart into the downloaded release, until the window
    /// takes the request ([`take_restart`]).
    restart: bool,
}

impl Global for Updates {}

/// What the status bar shows about updates, while it shows something.
pub struct Notice {
    pub label: SharedString,
    pub tooltip: SharedString,
    /// What a click on the notice does.
    pub click: Click,
}

/// What a click on the status bar's notice does.
pub enum Click {
    /// Open the newer release's page.
    OpenPage(String),
    /// Download the newer release's installer.
    Download,
    /// Close code-code and install the downloaded release.
    Restart,
    /// Hide the answer to the user's check.
    Dismiss,
    /// Nothing, while the answer or the installer is on its way.
    Nothing,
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
    let (label, tooltip, click) = match &updates.found {
        Found::Newer(release) if update::CAN_INSTALL && release.installer().is_some() => (
            format!("Update available: {}", release.tag),
            format!("code-code {} is out (this is {}). Click to download it.", release.tag, update::CURRENT),
            Click::Download,
        ),
        Found::Newer(release) => (
            format!("Update available: {}", release.tag),
            format!("code-code {} is out (this is {}). Click to open its page.", release.tag, update::CURRENT),
            Click::OpenPage(release.url.clone()),
        ),
        Found::Downloading(release) => (format!("Downloading {}…", release.tag), format!("Downloading the installer of code-code {}", release.tag), Click::Nothing),
        Found::Downloaded(release, _) => (
            format!("Restart to update to {}", release.tag),
            format!("code-code {} is downloaded. Click to close code-code, install it and open code-code again.", release.tag),
            Click::Restart,
        ),
        Found::InstallFailed(release, error) => (format!("Could not update to {}", release.tag), format!("{error} (click to try again)"), Click::Download),
        _ if !updates.asked => {
            return None;
        }
        Found::Nothing | Found::Checking => ("Checking for updates…".to_string(), "Asking GitHub for the latest release".to_string(), Click::Nothing),
        Found::UpToDate => (format!("code-code {} is up to date", update::CURRENT), "Click to hide".to_string(), Click::Dismiss),
        Found::Failed(error) => ("Could not check for updates".to_string(), format!("{error} (click to hide)"), Click::Dismiss),
    };
    Some(Notice { label: label.into(), tooltip: tooltip.into(), click })
}

/// Hide the answer to the user's check.
pub fn dismiss(cx: &mut App) {
    cx.update_global::<Updates, _>(|updates, _| updates.asked = false);
    cx.refresh_windows();
}

/// Download the installer of the newer release, off the UI thread; the status bar shows
/// when it is ready to install.
pub fn download(cx: &mut App) {
    let release = match &cx.global::<Updates>().found {
        Found::Newer(release) | Found::InstallFailed(release, _) => release.clone(),
        _ => {
            return;
        }
    };
    set(Some(Found::Downloading(release.clone())), false, cx);
    cx.spawn(async move |cx| {
        let downloading = release.clone();
        let downloaded = cx.background_executor().spawn(async move { update::download_installer(&downloading) }).await;
        let found = match downloaded {
            Ok(installer) => Found::Downloaded(release, installer),
            Err(error) => Found::InstallFailed(release, format!("{error:#}")),
        };
        cx.update(|cx| set(Some(found), false, cx));
    })
    .detach();
}

/// Ask the window to close code-code and install the downloaded release.
pub fn request_restart(cx: &mut App) {
    cx.update_global::<Updates, _>(|updates, _| updates.restart = true);
}

/// Whether the user asked to restart into the downloaded release since the last call.
pub(crate) fn take_restart(cx: &mut App) -> bool {
    let requested = cx.global::<Updates>().restart;
    if requested {
        cx.update_global::<Updates, _>(|updates, _| updates.restart = false);
    }
    requested
}

/// Start the downloaded release's installer, which opens code-code again once it is
/// done, and say whether it started; when it did not, the status bar says why.
pub(crate) fn start_installer(cx: &mut App) -> bool {
    let Found::Downloaded(release, installer) = cx.global::<Updates>().found.clone() else {
        return false;
    };
    match update::start_installer(&installer, true) {
        Ok(()) => true,
        Err(error) => {
            set(Some(Found::InstallFailed(release, format!("{error:#}"))), false, cx);
            false
        }
    }
}

/// Ask GitHub for the latest release, off the UI thread. A check of the app's own that
/// fails keeps what the last one found. Once the user started installing a release, no
/// check runs.
async fn check(asked: bool, cx: &mut AsyncApp) {
    if cx.update(|cx| cx.global::<Updates>().found.installing()) {
        return;
    }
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
