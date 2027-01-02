//! File-type icons for the Solution Explorer and editor tabs, and the icons of
//! the kinds of project the plugins know.
//!
//! The default GPUI Kit bundle carries only the icons its components use, so the
//! extra Lucide icons named here are embedded alongside it by [`AppAssets`], with
//! the chat's (agent-chat's icons, agents' logos and spinner) after them.

use std::borrow::Cow;

use agent_chat_ui::assets::Assets as ChatAssets;
use code_code_core::plugin::icons::{self as kinds, KindLook};
pub use code_code_view_ui::icons::{action_icon, tree_icon};
use gpui_kit::assets::{IconName, icon_assets};
use gpui_kit::component::Icon;
use gpui_kit::{App, AssetSource, Global, Hsla, Result, SharedString, rgb};

use crate::theme;

icon_assets!(FileIcons, [
    FileCode, FileBraces, FileCog, FileTerminal, FileImage, FileText, FileKey, FileLock, CodeXml, Hash, Database,
    Container, GitBranch, Plug, Bug, Pause, RedoDot, ArrowDownToDot, ArrowUpFromDot, Locate,
    List, ListFilter, ListTree, Monitor, FolderTree, MessagesSquare,
    SquareCode, Files, SquareTerminal, CircleArrowUp,
    Table, KeyRound, Key, Columns3, SquareFunction, Workflow, Link, ListOrdered, CircleStop, ListPlus, Trash, ScrollText, Unplug, BrushCleaning,
    Save, TriangleAlert, CopyX, CopyCheck, ClipboardCopy, ClipboardPaste, CirclePlay, CircleSlash, Hammer, PencilRuler,
]);

/// The breakpoint dot in an editor's gutter.
pub const BREAKPOINT: &str = "icons/code-code/breakpoint.svg";
/// The arrow at the line where the debugger stopped.
pub const CURRENT_STATEMENT: &str = "icons/code-code/current-statement.svg";
/// Icons drawn for code-code, which Lucide does not have: the gutter marks (filled shapes).
const DRAWN: [(&str, &str); 2] = [
    (BREAKPOINT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#000"/></svg>"##),
    (CURRENT_STATEMENT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 8h9V3l9 9-9 9v-5H3z" fill="#000"/></svg>"##),
];

/// How the kinds of project this window knows are drawn, by their plugins: a global of
/// the app, set when it starts.
pub struct KindLooks(pub Vec<KindLook>);

impl Global for KindLooks {}

/// The icon of the projects of `kind`: its plugin's, or a folder for a kind no plugin
/// of this app draws.
pub fn project_icon(kind: &str, cx: &App) -> Icon {
    match look(kind, cx) {
        Some(_) => Icon::default().path(kinds::asset(kind)),
        None if kind == code_code_core::plugin::make::KIND => Icon::new(IconName::SquareTerminal),
        None => Icon::new(IconName::Folder),
    }
}

/// The color of the projects of `kind`: its language's, else the accent.
pub fn project_color(kind: &str, cx: &App) -> u32 {
    look(kind, cx).and_then(|known| known.color).unwrap_or(theme::ACCENT)
}

/// How a plugin of this app draws the projects of `kind`.
fn look<'a>(kind: &str, cx: &'a App) -> Option<&'a KindLook> {
    cx.try_global::<KindLooks>().and_then(|looks| looks.0.iter().find(|look| look.kind == kind))
}

/// The default component icons plus [`FileIcons`], the drawn marks, the plugins' icons
/// and the chat's assets.
pub struct AppAssets {
    /// Each plugin's icon, by its [`kinds::asset`] path.
    project_icons: Vec<(String, String)>,
}

impl AppAssets {
    /// The assets with the icons of `looks`, the kinds of project the plugins draw.
    pub fn new(looks: &[KindLook]) -> Self {
        Self { project_icons: looks.iter().map(|look| (kinds::asset(&look.kind), look.icon.clone())).collect() }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = DRAWN.iter().find(|(drawn, _)| *drawn == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        if let Some((_, svg)) = self.project_icons.iter().find(|(icon, _)| icon == path) {
            return Ok(Some(Cow::Owned(svg.clone().into_bytes())));
        }
        match FileIcons.load(path)? {
            Some(data) => Ok(Some(data)),
            None => ChatAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = ChatAssets.list(path)?;
        all.extend(FileIcons.list(path)?);
        all.extend(DRAWN.iter().map(|(drawn, _)| *drawn).filter(|drawn| drawn.starts_with(path)).map(SharedString::from));
        all.extend(self.project_icons.iter().map(|(icon, _)| icon).filter(|icon| icon.starts_with(path)).map(|icon| SharedString::from(icon.clone())));
        Ok(all)
    }
}

/// Icon and color for a file, by name and extension (Visual Studio-like colors).
pub fn file_icon(name: &str) -> (IconName, Hsla) {
    let lower = name.to_ascii_lowercase();
    let (icon, hex) = match lower.as_str() {
        "dockerfile" | ".dockerignore" => (IconName::Container, 0x2496ed),
        ".gitignore" | ".gitattributes" | ".gitmodules" => (IconName::GitBranch, 0xe05d44),
        ".editorconfig" => (IconName::FileCog, 0x9d9d9d),
        _ => match lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or_default() {
            "cs" | "csx" => (IconName::FileCode, 0x68a0ff),
            "fs" | "fsi" | "fsx" => (IconName::FileCode, 0x378bba),
            "vb" => (IconName::FileCode, 0x5c9ccf),
            "razor" | "cshtml" | "vbhtml" => (IconName::CodeXml, 0xa074c4),
            "html" | "htm" => (IconName::CodeXml, 0xe37933),
            "xaml" | "axaml" | "xml" | "resx" | "config" | "manifest" | "nuspec" => (IconName::CodeXml, 0x4ec9b0),
            "csproj" | "fsproj" | "vbproj" | "sqlproj" | "props" | "targets" | "sln" | "slnx" | "slnf" | "slnlaunch" => {
                (IconName::FileCog, theme::ACCENT)
            }
            "json" | "jsonc" => (IconName::FileBraces, 0xcbcb41),
            "ts" | "tsx" | "mts" | "cts" => (IconName::FileCode, 0x519aba),
            "js" | "jsx" | "mjs" | "cjs" => (IconName::FileCode, 0xe8d44d),
            "css" | "scss" | "sass" | "less" => (IconName::Hash, 0x42a5f5),
            "sql" => (IconName::Database, 0xe38c00),
            "yaml" | "yml" | "toml" | "ini" => (IconName::FileCog, 0xa074c4),
            "sh" | "bash" | "ps1" | "psm1" | "cmd" | "bat" => (IconName::FileTerminal, 0x89e051),
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" | "webp" | "bmp" => (IconName::FileImage, 0xa074c4),
            "pfx" | "pem" | "key" | "crt" | "cer" | "snk" => (IconName::FileKey, 0xe0c341),
            "env" => (IconName::FileLock, 0xe0c341),
            "md" | "txt" | "log" => (IconName::FileText, 0x9d9d9d),
            _ => (IconName::File, theme::FILE),
        },
    };
    (icon, rgb(hex).into())
}

#[cfg(test)]
mod tests {
    use super::file_icon;
    use gpui_kit::assets::IconName;

    #[test]
    fn picks_icons_by_name_and_extension() {
        assert!(matches!(file_icon("Program.cs").0, IconName::FileCode));
        assert!(matches!(file_icon("appsettings.Development.json").0, IconName::FileBraces));
        assert!(matches!(file_icon("Index.cshtml").0, IconName::CodeXml));
        assert!(matches!(file_icon("Dockerfile").0, IconName::Container));
        assert!(matches!(file_icon("README").0, IconName::File));
    }

    #[test]
    fn every_file_icon_is_embedded() {
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets { project_icons: Vec::new() };
        for name in ["a.cs", "a.json", "a.cshtml", "a.csproj", "a.css", "a.sql", "a.sh", "a.png", "a.pem", ".env", "a.md", "x", "Dockerfile", ".gitignore"] {
            let path = file_icon(name).0.path();
            assert!(assets.load(&path).unwrap().is_some(), "{name}: {path} not embedded");
        }
    }

    /// Each kind a plugin draws shows its plugin's icon; a kind no plugin draws has none.
    #[test]
    fn the_kinds_of_project_are_drawn_as_their_plugins_say() {
        use gpui_kit::AssetSource as _;
        let look = super::KindLook { kind: "fortran".into(), icon: "<svg/>".into(), color: None, capabilities: Default::default() };
        let assets = super::AppAssets::new(std::slice::from_ref(&look));
        assert_eq!(assets.load(&super::kinds::asset("fortran")).unwrap().as_deref(), Some("<svg/>".as_bytes()));
        assert!(assets.load(&super::kinds::asset("cobol")).is_err());
    }

    #[test]
    fn every_icon_of_the_network_is_embedded() {
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets { project_icons: Vec::new() };
        for icon in [IconName::Network, IconName::Server, IconName::Monitor, IconName::Smartphone, IconName::Unplug, IconName::Ban, IconName::X] {
            assert!(assets.load(&icon.path()).unwrap().is_some(), "{} not embedded", icon.path());
        }
    }

    #[test]
    fn every_icon_of_the_menus_and_questions_is_embedded() {
        use code_code_core::plugin::view::ActionIcon;
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets { project_icons: Vec::new() };
        let shapes = [ActionIcon::Rows, ActionIcon::Edit, ActionIcon::Design, ActionIcon::Query, ActionIcon::Script, ActionIcon::Refresh, ActionIcon::Other];
        let machines = [IconName::SquarePen, IconName::Unplug, IconName::FlaskConical, IconName::Trash];
        let files = [
            IconName::ClipboardCopy, IconName::FolderOpen, IconName::X, IconName::CopyX, IconName::Locate, IconName::RotateCcw, IconName::FileText, IconName::Copy, IconName::Save,
            IconName::SquareTerminal, IconName::Pencil, IconName::FilePlus, IconName::FolderPlus, IconName::ClipboardPaste, IconName::CirclePlay, IconName::Hammer, IconName::FileCode,
        ];
        let others = [IconName::Table, IconName::CopyCheck, IconName::CircleSlash, IconName::TriangleAlert];
        for icon in shapes.map(super::action_icon).into_iter().chain(machines).chain(files).chain(others) {
            assert!(assets.load(&icon.path()).unwrap().is_some(), "{} not embedded", icon.path());
        }
    }

    #[test]
    fn every_icon_of_the_plugin_views_is_embedded() {
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets { project_icons: Vec::new() };
        use code_code_core::plugin::view::ItemIcon;
        let shapes = [ItemIcon::Database, ItemIcon::Folder, ItemIcon::Table, ItemIcon::Eye, ItemIcon::Workflow, ItemIcon::Function, ItemIcon::Column, ItemIcon::Key, ItemIcon::Link, ItemIcon::List, ItemIcon::Other];
        let tree = shapes.into_iter().flat_map(|shape| [super::tree_icon(shape, false).0, super::tree_icon(shape, true).0]);
        let views = [IconName::ListPlus, IconName::Trash, IconName::Undo2, IconName::ScrollText, IconName::Check, IconName::RefreshCw, IconName::Play, IconName::CircleStop, IconName::KeyRound, IconName::Plus, IconName::BrushCleaning];
        for icon in tree.chain(views) {
            let path = icon.path();
            assert!(assets.load(&path).unwrap().is_some(), "{path} not embedded");
        }
    }
}
