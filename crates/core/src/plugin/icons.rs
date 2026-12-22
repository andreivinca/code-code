//! How the projects of a kind are drawn: the icon and color their plugin gives
//! ([`super::ProjectPlugin::icon`], [`super::ProjectPlugin::color`]). A program that
//! draws another machine's projects without its plugins (the phone) hears them from
//! that machine, and draws a kind it was not told of as a folder.

use serde::{Deserialize, Serialize};

use super::{Capabilities, ProjectPlugin};

/// A kind of project, as every program draws its projects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindLook {
    /// The kind's name ([`super::ProjectPlugin::kind`]).
    pub kind: String,
    /// Its icon's SVG, with a 24×24 view box.
    pub icon: String,
    /// Its color as `0xRRGGBB`, its language's; `None` for the program's accent.
    pub color: Option<u32>,
    /// What its projects have, which the pages shown of them follow. A code-code too old
    /// to say it leaves its kinds as projects of files.
    #[serde(default)]
    pub capabilities: Capabilities,
}

impl KindLook {
    /// How the projects of `plugin` are drawn.
    pub fn of(plugin: &dyn ProjectPlugin) -> Self {
        Self { kind: plugin.kind().to_string(), icon: plugin.icon().to_string(), color: plugin.color(), capabilities: plugin.capabilities() }
    }
}

/// Where a program keeps the icon of the projects of `kind` among its assets.
pub fn asset(kind: &str) -> String {
    format!("icons/plugins/{kind}.svg")
}
