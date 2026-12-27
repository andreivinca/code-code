//! Whether and where this machine tells the user's phone that an agent waits for them
//! ([`code_code_core::phone_notifications`]).

use code_code_chat::follow;
use code_code_core::Ide;
use code_code_core::phone_notifications::PhoneNotifications;
use code_code_core::runtime::{self, Model};
use serde_json::{Value, json};

use crate::ToolArgs;

/// The settings, written first when there are none. This machine's threads are watched from
/// then on, so that the phone is told once the user turns it on in the file.
pub(super) fn get_phone_notifications(ide: &Model<Ide>) -> anyhow::Result<Value> {
    let settings = ide.read().phone_notifications()?;
    follow::watch(ide, None);
    told(ide, &settings)
}

/// Turn the notifications on or off, at `address` when one is given. Turned on, they are
/// tried out first: nothing changes when the phone's server does not take a message.
pub(super) async fn set_phone_notifications(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let mut settings = ide.read().phone_notifications()?;
    settings.enabled = args.boolean("enabled", settings.enabled)?;
    if let Some(address) = args.text("address") {
        settings.address = address.to_string();
    }
    if settings.enabled {
        let tried = settings.clone();
        runtime::background(move || tried.try_out()).await?;
    }
    ide.read().set_phone_notifications(&settings)?;
    follow::watch(ide, None);
    told(ide, &settings)
}

/// `settings` as an agent hears them: the token stays in the file.
fn told(ide: &Model<Ide>, settings: &PhoneNotifications) -> anyhow::Result<Value> {
    let path = ide.read().phone_notifications_path()?;
    Ok(json!({ "path": path, "enabled": settings.enabled, "address": settings.address, "has_token": settings.token.is_some() }))
}
