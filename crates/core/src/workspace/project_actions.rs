//! What the project's plugin adds to the workspace beyond build and run: its
//! explorer rows (what they open, what their menus offer, which are bold) and
//! the tools it gives agents.

use std::path::PathBuf;

use serde_json::Value;

use super::Workspace;
use crate::plugin::RowCommand;

impl Workspace {
    /// Do what a row's menu entry says.
    pub fn run_row_command(&mut self, command: RowCommand) -> anyhow::Result<()> {
        match command {
            RowCommand::Select { section, choice } => self.select_run_options(&[(section, choice)]),
            RowCommand::Build(scope) => self.build(scope, false),
            RowCommand::OpenFile(path) => {
                self.open_file(&path, true);
                Ok(())
            }
        }
    }

    /// Run the plugin's agent tool `name` on this project.
    pub fn call_agent_tool(&mut self, name: &str, args: &Value) -> anyhow::Result<Value> {
        let unsaved: Vec<PathBuf> = self.docs.iter().filter(|d| d.is_dirty()).map(|d| d.path.clone()).collect();
        let project = self.project.as_mut().ok_or_else(|| anyhow::anyhow!("No project is open"))?;
        let result = project.model_mut().call_agent_tool(name, args, &unsaved)?;
        self.persist();
        self.changed();
        Ok(result)
    }
}
