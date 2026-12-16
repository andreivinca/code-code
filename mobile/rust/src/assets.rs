//! The icons the phone draws: the chat's (`agent-chat-ui`), the few more the
//! desktop's Projects and Changes panels show that the chat's bundle doesn't carry, and
//! the icons of the kinds of project, each its plugin's, as the desktop draws them.

use std::borrow::Cow;

use agent_chat_ui::assets::Assets as ChatAssets;
use code_code_core::plugin::ProjectPlugin;
use code_code_dotnet::DotNetPlugin;
use code_code_go::GoPlugin;
use code_code_nodejs::NodePlugin;
use code_code_rust::RustPlugin;
use gpui_kit::assets::icon_assets;
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(PhoneIcons, [Crown, List, ListTree]);

/// The plugins whose kinds of project the phone draws with their icons.
const PLUGINS: [&dyn ProjectPlugin; 4] = [&DotNetPlugin, &NodePlugin, &GoPlugin, &RustPlugin];

/// Where the icon of the projects of `kind` is, when the phone carries one.
pub fn project_icon(kind: &str) -> Option<String> {
    PLUGINS.iter().any(|plugin| plugin.kind() == kind).then(|| icon_path(kind))
}

/// Where the icon of the projects of `kind` is kept.
fn icon_path(kind: &str) -> String {
    format!("icons/plugins/{kind}.svg")
}

/// The chat's assets, [`PhoneIcons`] and the plugins' icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(plugin) = PLUGINS.iter().find(|plugin| icon_path(plugin.kind()) == path) {
            return Ok(Some(Cow::Borrowed(plugin.icon().as_bytes())));
        }
        match PhoneIcons.load(path)? {
            Some(data) => Ok(Some(data)),
            None => ChatAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = ChatAssets.list(path)?;
        all.extend(PhoneIcons.list(path)?);
        all.extend(PLUGINS.iter().map(|plugin| icon_path(plugin.kind())).filter(|icon| icon.starts_with(path)).map(SharedString::from));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;

    use super::*;

    #[test]
    fn the_lead_shows_the_desktop_crown_and_the_chat_its_icons() {
        assert!(Assets.load(&IconName::Crown.path()).unwrap().is_some(), "no crown for the Lead");
        assert!(Assets.load(&IconName::Monitor.path()).unwrap().is_some(), "the chat's icons are gone");
    }

    #[test]
    fn a_project_of_a_plugin_shows_its_icon() {
        for kind in ["rust", "nodejs", "go", "dotnet"] {
            let icon = project_icon(kind).unwrap();
            assert!(Assets.load(&icon).unwrap().is_some(), "no icon for {kind} projects");
        }
        assert_eq!(project_icon("folder"), None);
    }
}
