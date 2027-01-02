//! The icons the phone draws: the chat's (`agent-chat-ui`), the few more the
//! desktop's Projects and Changes panels and a server's tree show that the chat's bundle doesn't carry, and
//! the icons of the kinds of project, as the machines connected said them.

use std::borrow::Cow;
use std::sync::RwLock;

use agent_chat_ui::assets::Assets as ChatAssets;
use code_code_core::plugin::icons::{self, KindLook};
use gpui_kit::assets::icon_assets;
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(PhoneIcons, [Bell, BrushCleaning, CirclePlay, CircleSlash, ClipboardPaste, CopyCheck, CornerLeftUp, Image, ListOrdered, ListPlus, PencilRuler, Share2, SquareFunction, Unplug, Workflow]);

/// How the kinds of project are drawn, as the machines connected said: the phone has
/// none of the plugins.
static LOOKS: RwLock<Vec<KindLook>> = RwLock::new(Vec::new());

/// Remember how a machine draws its kinds of project; a kind told of again takes the
/// latest look.
pub fn learn(looks: &[KindLook]) {
    let mut known = LOOKS.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    for look in looks {
        known.retain(|old| old.kind != look.kind);
        known.push(look.clone());
    }
}

/// How the projects of `kind` are drawn, when a machine said it.
pub fn look(kind: &str) -> Option<KindLook> {
    LOOKS.read().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().find(|look| look.kind == kind).cloned()
}

/// Where the icon of the projects of `kind` is, when a machine said it.
pub fn project_icon(kind: &str) -> Option<String> {
    look(kind).map(|_| icons::asset(kind))
}

/// The chat's assets, `PhoneIcons` and the icons of the kinds of project.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let looks = LOOKS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(look) = looks.iter().find(|look| icons::asset(&look.kind) == path) {
            return Ok(Some(Cow::Owned(look.icon.clone().into_bytes())));
        }
        match PhoneIcons.load(path)? {
            Some(data) => Ok(Some(data)),
            None => ChatAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = ChatAssets.list(path)?;
        all.extend(PhoneIcons.list(path)?);
        let looks = LOOKS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        all.extend(looks.iter().map(|look| icons::asset(&look.kind)).filter(|icon| icon.starts_with(path)).map(SharedString::from));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;
    use gpui_kit::component::IconNamed as _;

    use super::*;

    #[test]
    fn material_and_custom_icons_load_from_the_same_bundle() {
        use gpui_material_symbols::{Style, Symbol};

        let assets = gpui_kit_material::icons::Assets::with(Assets);
        for symbol in [Symbol::ADD, Symbol::LIST, Symbol::ACCOUNT_TREE, Symbol::FOLDER_OPEN, Symbol::COMPUTER] {
            for selected in [false, true] {
                let path = symbol.icon().style(Style::Rounded).filled(selected).asset_path();
                assert!(assets.load(&path).unwrap().is_some(), "missing {path}");
            }
        }
        for icon in [
            IconName::FolderTree, IconName::Search, IconName::GitCompare, IconName::Play, IconName::MessageSquare, IconName::Crown, IconName::Monitor, IconName::Bell,
            IconName::Code, IconName::Eye, IconName::ExternalLink, IconName::ZoomIn, IconName::ZoomOut,
            IconName::Image, IconName::Copy, IconName::Download, IconName::Share2,
            IconName::Database, IconName::Folder, IconName::Table, IconName::Workflow, IconName::SquareFunction, IconName::Columns3,
            IconName::KeyRound, IconName::Link, IconName::ListOrdered, IconName::File, IconName::FileCode, IconName::Square, IconName::X,
            IconName::Plus, IconName::Ellipsis, IconName::ChevronDown, IconName::Check, IconName::FolderOpen,
            IconName::ListPlus, IconName::Trash, IconName::Undo2, IconName::ScrollText, IconName::RefreshCw,
            IconName::Frame, IconName::Bug, IconName::RotateCw, IconName::CornerLeftUp, IconName::Unplug, IconName::Ban, IconName::Network, IconName::Server, IconName::Smartphone,
            IconName::BrushCleaning, IconName::CirclePlay, IconName::CircleSlash, IconName::ClipboardPaste, IconName::CopyCheck, IconName::Pencil, IconName::PencilRuler, IconName::FilePlus,
        ] {
            assert!(assets.load(&icon.path()).unwrap().is_some(), "missing {}", icon.path());
        }
        let close = gpui_kit::component::IconName::Close.path();
        assert!(assets.load(&close).unwrap().is_some(), "missing {close}");
    }

    #[test]
    fn the_lead_shows_the_desktop_crown_and_the_chat_its_icons() {
        assert!(Assets.load(&IconName::Crown.path()).unwrap().is_some(), "no crown for the Lead");
        assert!(Assets.load(&IconName::Monitor.path()).unwrap().is_some(), "the chat's icons are gone");
    }

    #[test]
    fn a_project_of_a_kind_a_machine_drew_shows_its_icon() {
        learn(&[KindLook { kind: "fortran".into(), icon: "<svg/>".into(), color: Some(0x123456), capabilities: Default::default() }]);
        let icon = project_icon("fortran").unwrap();
        assert_eq!(Assets.load(&icon).unwrap().as_deref(), Some("<svg/>".as_bytes()));
        assert_eq!(look("fortran").and_then(|look| look.color), Some(0x123456));
        assert_eq!(project_icon("folder"), None);
        assert_eq!(project_icon("cobol"), None);
    }
}
