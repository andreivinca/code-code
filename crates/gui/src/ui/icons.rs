//! File-type icons for the Solution Explorer and editor tabs, and the icons of
//! the kinds of project the plugins know.
//!
//! The default GPUI Kit bundle carries only the icons its components use, so the
//! extra Lucide icons named here are embedded alongside it by [`AppAssets`].

use std::borrow::Cow;

use code_code_core::plugin::Plugins;
use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::{AssetSource, Hsla, Result, SharedString, rgb};

icon_assets!(FileIcons, [
    FileCode, FileBraces, FileCog, FileTerminal, FileImage, FileText, FileKey, FileLock, CodeXml, Hash, Database,
    Container, GitBranch, Plug, Bug, Pause, RedoDot, ArrowDownToDot, ArrowUpFromDot, Locate,
    List, ListFilter, ListTree, Monitor,
]);

/// The breakpoint dot in an editor's gutter.
pub const BREAKPOINT: &str = "icons/code-code/breakpoint.svg";
/// The arrow at the line where the debugger stopped.
pub const CURRENT_STATEMENT: &str = "icons/code-code/current-statement.svg";
/// Before the name of a project of another machine: two chevrons facing each other.
pub const REMOTE: &str = "icons/code-code/remote.svg";
/// Gutter marks drawn for code-code (filled shapes, which Lucide does not have).
const DRAWN: [(&str, &str); 2] = [
    (BREAKPOINT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#000"/></svg>"##),
    (CURRENT_STATEMENT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 8h9V3l9 9-9 9v-5H3z" fill="#000"/></svg>"##),
];
/// The [`REMOTE`] icon, which Lucide does not have (VS Code's remote mark).
const REMOTE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 11l4.5 4-4.5 4M19 5l-4.5 4 4.5 4"/></svg>"##;

/// Where the icon of a plugin's projects is, by the plugin's kind.
pub fn project_icon(kind: &str) -> String {
    format!("icons/plugins/{kind}.svg")
}

/// The default component icons plus [`FileIcons`], the drawn marks and the plugins' icons.
pub struct AppAssets {
    /// Each plugin's icon, by its [`project_icon`] path.
    project_icons: Vec<(String, &'static str)>,
}

impl AppAssets {
    pub fn new(plugins: &Plugins) -> Self {
        Self { project_icons: plugins.iter().map(|plugin| (project_icon(plugin.kind()), plugin.icon())).collect() }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = DRAWN.iter().find(|(drawn, _)| *drawn == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        if path == REMOTE {
            return Ok(Some(Cow::Borrowed(REMOTE_SVG.as_bytes())));
        }
        if let Some((_, svg)) = self.project_icons.iter().find(|(icon, _)| icon == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        match FileIcons.load(path)? {
            Some(data) => Ok(Some(data)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Assets.list(path)?;
        all.extend(FileIcons.list(path)?);
        all.extend(DRAWN.iter().map(|(drawn, _)| *drawn).filter(|drawn| drawn.starts_with(path)).map(SharedString::from));
        all.extend([REMOTE].into_iter().filter(|remote| remote.starts_with(path)).map(SharedString::from));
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
                (IconName::FileCog, 0x8f7fe5)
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
            _ => (IconName::File, 0xc5c5c5),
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
}
