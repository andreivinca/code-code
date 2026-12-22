//! The tools projects need besides what the user installs (a debugger, a
//! language server). Once a project of a kind is in the Projects panel, its
//! plugin's missing tools are installed in the background, so they are ready
//! when first needed.

use super::Ide;
use crate::runtime;

impl Ide {
    /// Install the tools that are missing, the first time a project of each kind is listed.
    pub(super) fn install_missing_tools(&mut self) {
        let mut kinds: Vec<String> = Vec::new();
        for project in self.projects.iter().filter(|p| !p.is_remote()) {
            if !self.tools_checked.contains(&project.kind) && !kinds.contains(&project.kind) {
                kinds.push(project.kind.clone());
            }
        }
        for kind in kinds {
            self.tools_checked.push(kind.clone());
            let Some(tools) = self.plugins.of_kind(&kind).ok().and_then(|plugin| plugin.missing_tools()) else {
                continue;
            };
            self.show_status(tools.status);
            let install = runtime::background(tools.install);
            let (this, done) = (self.this.clone(), tools.done);
            runtime::spawn(async move {
                let errors = install.await;
                let status = match errors.is_empty() {
                    true => done,
                    false => errors.join("; "),
                };
                let _ = this.update(|this| this.show_status(status));
            })
            .detach();
        }
    }
}
