//! This machine's settings for telling the user's phone that an agent waits, beside the
//! state: an engine kept in memory has none.

use std::future::ready;
use std::path::PathBuf;

use anyhow::Context as _;
use serde_json::json;

use super::Ide;
use crate::phone_notifications::{FILE, PhoneNotifications};
use crate::runtime::LocalFuture;

/// The tool that says how this machine tells the phone, and where its settings are (`path`).
pub const GET_PHONE_NOTIFICATIONS: &str = "get_phone_notifications";

impl Ide {
    /// Where the settings are.
    pub fn phone_notifications_path(&self) -> anyhow::Result<PathBuf> {
        let state = self.state.borrow();
        let folder = state.folder().context("This code-code keeps no settings")?;
        Ok(folder.join(FILE))
    }

    /// The settings, written first when there are none.
    pub fn phone_notifications(&self) -> anyhow::Result<PhoneNotifications> {
        PhoneNotifications::load_or_create(&self.phone_notifications_path()?)
    }

    /// Keep `settings` from now on.
    pub fn set_phone_notifications(&self, settings: &PhoneNotifications) -> anyhow::Result<()> {
        settings.save(&self.phone_notifications_path()?)
    }

    /// The settings to tell the phone by now; `None` while the user wants nothing sent.
    pub fn told_phone(&self) -> anyhow::Result<Option<PhoneNotifications>> {
        let Ok(path) = self.phone_notifications_path() else {
            return Ok(None);
        };
        Ok(PhoneNotifications::load(&path)?.filter(|settings| settings.enabled))
    }

    /// The file of the settings, written first when there is none, for the frontend that
    /// shows it to the user. This machine's own engine says where it is when this one shows
    /// it, and watches the threads from then on.
    pub fn phone_notifications_file(&self) -> LocalFuture<anyhow::Result<PathBuf>> {
        let Some(core) = self.core() else {
            return Box::pin(ready(self.phone_notifications().and_then(|_| self.phone_notifications_path())));
        };
        let asking = core.call_tool(GET_PHONE_NOTIFICATIONS.to_string(), json!({}));
        Box::pin(async move {
            let answer = asking.await?;
            let path = answer["path"].as_str().context("code-code did not say where the settings are")?;
            Ok(PathBuf::from(path))
        })
    }
}
