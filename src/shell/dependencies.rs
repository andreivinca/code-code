//! The tools code-code runs for .NET solutions besides the SDK: netcoredbg to
//! debug, and the Roslyn language server for C# code intelligence. Once a .NET
//! solution is in the Projects panel, the missing ones are installed in the
//! background, so they are ready when first needed.

use gpui_kit::*;

use super::Shell;
use crate::project::ProjectKind;
use crate::{debugger, language_server};

impl Shell {
    /// Install the .NET tools that are missing, the first time a .NET solution is listed.
    pub(super) fn install_missing_tools(&mut self, cx: &mut Context<Self>) {
        if self.dotnet_tools_checked || !self.projects.iter().any(|p| p.kind == ProjectKind::DotNet) {
            return;
        }
        self.dotnet_tools_checked = true;
        let debugger_missing = debugger::find_netcoredbg().is_none();
        let roslyn_missing = language_server::find_roslyn().is_none();
        if !debugger_missing && !roslyn_missing {
            return;
        }
        self.show_status("Installing the .NET tools (debugger, C# language server), only this once...", cx);
        let install = cx.background_spawn(async move {
            let mut errors = Vec::new();
            if debugger_missing {
                if let Err(error) = debugger::ensure_netcoredbg() {
                    errors.push(format!("{error:#}"));
                }
            }
            if roslyn_missing {
                if let Err(error) = language_server::ensure_roslyn() {
                    errors.push(format!("{error:#}"));
                }
            }
            errors
        });
        cx.spawn(async move |this, cx| {
            let errors = install.await;
            let status = match errors.is_empty() {
                true => "The .NET tools are installed".to_string(),
                false => errors.join("; "),
            };
            let _ = this.update(cx, |this, cx| this.show_status(status, cx));
        })
        .detach();
    }

    /// Show `status` in the status bar of the project on screen.
    fn show_status(&self, status: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(workspace) = self.current() {
            workspace.update(cx, |w, cx| w.set_status(status, cx));
        }
    }
}
