//! File-type icons for the Solution Explorer and editor tabs.
//!
//! The default GPUI Kit bundle carries only the icons its components use, so the
//! extra Lucide icons named here are embedded alongside it by [`AppAssets`].

use std::borrow::Cow;

use gpui_kit::assets::{Assets, IconName, icon_assets};
use gpui_kit::{AssetSource, Hsla, Result, SharedString, rgb};

icon_assets!(FileIcons, [
    FileCode, FileBraces, FileCog, FileTerminal, FileImage, FileText, FileKey, FileLock, CodeXml, Hash, Database,
    Container, GitBranch, Plug, Bug, Pause, RedoDot, ArrowDownToDot, ArrowUpFromDot, Locate,
]);

/// The breakpoint dot in an editor's gutter.
pub const BREAKPOINT: &str = "icons/code-code/breakpoint.svg";
/// The arrow at the line where the debugger stopped.
pub const CURRENT_STATEMENT: &str = "icons/code-code/current-statement.svg";
/// The .NET project logo from Simple Icons (CC0).
pub const DOTNET: &str = "icons/code-code/dotnet.svg";

/// Gutter marks drawn for code-code (filled shapes, which Lucide does not have).
const DRAWN: [(&str, &str); 3] = [
    (BREAKPOINT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="#000"/></svg>"##),
    (CURRENT_STATEMENT, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 8h9V3l9 9-9 9v-5H3z" fill="#000"/></svg>"##),
    (DOTNET, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M24 8.77h-2.468v7.565h-1.425V8.77h-2.462V7.53H24zm-6.852 7.565h-4.821V7.53h4.63v1.24h-3.205v2.494h2.953v1.234h-2.953v2.604h3.396zm-6.708 0H8.882L4.78 9.863a2.896 2.896 0 0 1-.258-.51h-.036c.032.189.048.592.048 1.21v5.772H3.157V7.53h1.659l3.965 6.32c.167.261.275.442.323.54h.024c-.04-.233-.06-.629-.06-1.185V7.529h1.372zm-8.703-.693a.868.829 0 0 1-.869.829.868.829 0 0 1-.868-.83.868.829 0 0 1 .868-.828.868.829 0 0 1 .869.829Z"/></svg>"##),
];

/// The default component icons plus [`FileIcons`].
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = DRAWN.iter().find(|(drawn, _)| *drawn == path) {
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
        for name in ["a.cs", "a.json", "a.cshtml", "a.csproj", "a.css", "a.sql", "a.sh", "a.png", "a.pem", ".env", "a.md", "x", "Dockerfile", ".gitignore"] {
            let path = file_icon(name).0.path();
            assert!(super::AppAssets.load(&path).unwrap().is_some(), "{name}: {path} not embedded");
        }
    }
}
