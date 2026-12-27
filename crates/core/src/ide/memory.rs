//! Where the memory a project's agents share is, for the frontend that shows it to the user.

use std::future::ready;
use std::path::PathBuf;

use serde_json::json;

use super::Ide;
use crate::project_memory::ProjectMemory;
use crate::runtime::LocalFuture;

/// The tool that opens a project's memory on the machine the project is on, and answers
/// where it is (`opened`).
pub const OPEN_PROJECT_MEMORY: &str = "open_project_memory";

impl Ide {
    /// The file of the memory of the project at `ix`, on the machine it is on, written
    /// first when there is none.
    pub fn project_memory_file(&self, ix: usize) -> LocalFuture<anyhow::Result<PathBuf>> {
        let project = &self.projects[ix];
        let Some(remote) = project.remote() else {
            return Box::pin(ready(ProjectMemory::of(&project.path).and_then(|memory| memory.ensure())));
        };
        let opening = remote.call_tool(OPEN_PROJECT_MEMORY.to_string(), json!({ "project": project.path }));
        Box::pin(async move {
            let answer = opening.await?;
            let opened = answer["opened"].as_str().ok_or_else(|| anyhow::anyhow!("The project's machine did not say where its memory is"))?;
            Ok(PathBuf::from(opened))
        })
    }
}
