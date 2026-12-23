//! The panels of the window.

pub mod changes;
pub mod debug;
pub mod explorer;
pub mod plugin_tree;
pub mod projects;
pub mod search;
pub mod terminals;

pub use changes::ChangesPanel;
pub use debug::DebugPanel;
pub use explorer::Explorer;
pub use plugin_tree::PluginTreePanel;
pub use projects::ProjectsPanel;
pub use search::SearchPanel;

/// The color of files and folders, by what the row is.
pub mod colors {
    use ratatui::style::Color;

    use code_code_tui_kit::theme::rgb;

    pub const FOLDER: Color = rgb(0xdcb67a);
    pub const FILE: Color = rgb(0xc5c5c5);
}
