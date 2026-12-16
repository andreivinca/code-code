//! File-type icons for the Solution Explorer and editor tabs, and the icons of
//! the kinds of project the plugins know.
//!
//! The default GPUI Kit bundle carries only the icons its components use, so the
//! extra Lucide icons named here are embedded alongside it by [`AppAssets`], with
//! the chat's (agent-chat's icons, agents' logos and spinner) after them.

use std::borrow::Cow;

use agent_chat_ui::assets::Assets as ChatAssets;
use code_code_core::plugin::icons as kinds;
use gpui_kit::assets::{IconName, icon_assets};
use gpui_kit::component::Icon;
use gpui_kit::{AssetSource, Hsla, Result, SharedString, rgb};

use crate::theme;

icon_assets!(FileIcons, [
    FileCode, FileBraces, FileCog, FileTerminal, FileImage, FileText, FileKey, FileLock, CodeXml, Hash, Database,
    Container, GitBranch, Plug, Bug, Pause, RedoDot, ArrowDownToDot, ArrowUpFromDot, Locate,
    List, ListFilter, ListTree, Monitor, Crown, FolderTree, MessagesSquare,
    SquareCode, Files, SquareTerminal, CircleArrowUp,
    Table, KeyRound, Key, Columns3, SquareFunction, Workflow, Link, ListOrdered, CircleStop, ListPlus, Trash, ScrollText,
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

/// The icon of the projects of `kind`: its plugin's, or a folder for a kind
/// the catalog lacks ([`kinds::of`]).
pub fn project_icon(kind: &str) -> Icon {
    match kinds::of(kind) {
        Some(_) => Icon::default().path(kinds::asset(kind)),
        None => Icon::new(IconName::Folder),
    }
}

/// The color of the projects of `kind`: its language's, else the accent.
pub fn project_color(kind: &str) -> u32 {
    kinds::of(kind).and_then(|known| known.color).unwrap_or(theme::ACCENT)
}

/// The default component icons plus [`FileIcons`], the drawn marks, the plugins' icons
/// and the chat's assets.
pub struct AppAssets {
    /// Each plugin's icon, by its [`kinds::asset`] path.
    project_icons: Vec<(String, &'static str)>,
}

impl AppAssets {
    /// The assets with the plugins' `icons`: each kind of project with its icon's SVG.
    pub fn new<'a>(icons: impl IntoIterator<Item = (&'a str, &'static str)>) -> Self {
        Self { project_icons: icons.into_iter().map(|(kind, svg)| (kinds::asset(kind), svg)).collect() }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = DRAWN.iter().find(|(drawn, _)| *drawn == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        if let Some((_, svg)) = self.project_icons.iter().find(|(icon, _)| icon == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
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

/// Icon and color of an item of a plugin's tree, by what it is (`table`, `column`...);
/// a folder is open while `expanded`.
pub fn tree_icon(kind: &str, expanded: bool) -> (IconName, Hsla) {
    let (icon, hex) = match kind {
        "server" | "database" => (IconName::Database, theme::ACCENT),
        "schema" | "folder" if expanded => (IconName::FolderOpen, theme::FOLDER),
        "schema" | "folder" => (IconName::Folder, theme::FOLDER),
        "table" => (IconName::Table, theme::RENAMED),
        "view" => (IconName::Eye, theme::ADDED),
        "procedure" => (IconName::Workflow, 0xc586c0),
        "function" => (IconName::SquareFunction, 0xc586c0),
        "column" => (IconName::Columns3, theme::FILE),
        "key" => (IconName::KeyRound, theme::MODIFIED),
        "foreign_key" => (IconName::Link, theme::RENAMED),
        "index" => (IconName::ListOrdered, theme::FILE),
        _ => (IconName::File, theme::FILE),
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

    /// Each kind of the catalog shows its plugin's icon in its color, as the
    /// phone's tiles do, and a kind the catalog lacks shows in the accent.
    #[test]
    fn the_kinds_of_project_are_drawn_as_the_catalog_has_them() {
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets::new(super::kinds::KINDS.iter().map(|kind| (kind.name, kind.icon)));
        for kind in super::kinds::KINDS {
            assert!(assets.load(&super::kinds::asset(kind.name)).unwrap().is_some(), "no icon for {} projects", kind.name);
            assert_eq!(super::project_color(kind.name), kind.color.unwrap_or(crate::theme::ACCENT));
        }
        assert_eq!(super::project_color("cobol"), crate::theme::ACCENT);
    }

    #[test]
    fn every_icon_of_the_plugin_views_is_embedded() {
        use gpui_kit::AssetSource as _;
        let assets = super::AppAssets { project_icons: Vec::new() };
        let kinds = ["server", "database", "schema", "folder", "table", "view", "procedure", "function", "column", "key", "foreign_key", "index", "other"];
        let tree = kinds.into_iter().flat_map(|kind| [super::tree_icon(kind, false).0, super::tree_icon(kind, true).0]);
        let views = [IconName::ListPlus, IconName::Trash, IconName::Undo2, IconName::ScrollText, IconName::Check, IconName::RefreshCw, IconName::Play, IconName::CircleStop, IconName::KeyRound, IconName::Plus];
        for icon in tree.chain(views) {
            let path = icon.path();
            assert!(assets.load(&path).unwrap().is_some(), "{path} not embedded");
        }
    }
}
