//! The tools of this machine as the code-codes of other machines call them: on its
//! projects, and in the workspaces of its threads.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_chat::test_runs::PROJECT_TESTS;
use code_code_chat::{bindings, branches};
use code_code_core::Ide;
use code_code_core::chat::open_here;
use code_code_core::events::FrontendId;
use code_code_core::ide::ThreadBinding;
use code_code_core::plugin::remote::AgentTools;
use code_code_core::plugin::view::FormValues;
use code_code_core::plugin::{PreparedThread, Requester, ThreadChoices};
use code_code_core::runtime::{LocalFuture, Model, WeakModel};
use serde_json::Value;

use super::target::Asker;
use super::{call_tool, chat, test_runs};
use crate::tools::PluginTool;
use crate::{ToolArgs, ToolId};

/// Runs the tools that code-codes of other machines call on this machine's projects.
pub(crate) struct RemoteCalls {
    frontend: Option<FrontendId>,
    ide: WeakModel<Ide>,
    plugin_tools: Vec<PluginTool>,
}

impl RemoteCalls {
    pub(crate) fn new(ide: &Model<Ide>, plugin_tools: Vec<PluginTool>) -> Self {
        Self { ide: ide.downgrade(), plugin_tools, frontend: None }
    }
}

impl AgentTools for RemoteCalls {
    fn for_frontend(&self, id: FrontendId) -> Option<Rc<dyn AgentTools>> {
        Some(Rc::new(Self { ide: self.ide.clone(), plugin_tools: self.plugin_tools.clone(), frontend: Some(id) }))
    }

    fn call(&self, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        let tool = ToolId::find(&name, &self.plugin_tools);
        let frontend = self.frontend;
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
            let asker = Asker::Free { home: None };
            if name == PROJECT_TESTS {
                return test_runs::project_tests(&ide, &ToolArgs::new(args), asker).await.map_err(|e| format!("{e:#}"));
            }
            let tool = tool.ok_or_else(|| format!("Unknown tool: {name}"))?;
            call_tool(&ide, tool, &ToolArgs::new(args), asker, frontend).await.map_err(|e| format!("{e:#}"))
        })
    }

    fn thread_binding(&self, thread: String) -> LocalFuture<Result<Option<ThreadBinding>, String>> {
        Box::pin(async move {
            let link = open_here().map_err(|e| format!("{e:#}"))?;
            let record = bindings::record(link, thread).await.map_err(|e| format!("{e:#}"))?;
            Ok(record.binding)
        })
    }

    fn call_in_thread(&self, binding: ThreadBinding, name: String, args: Value) -> LocalFuture<Result<Value, String>> {
        let tool = ToolId::find(&name, &self.plugin_tools);
        let frontend = self.frontend;
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
            if name == branches::SWITCH_THREAD_BRANCH {
                return chat::switch_bound_branch(&ide, binding, ToolArgs::new(args)).await.map_err(|error| format!("{error:#}"));
            }
            let asker = Asker::Thread { binding: Box::new(binding), confined: true };
            if name == PROJECT_TESTS {
                return test_runs::project_tests(&ide, &ToolArgs::new(args), asker).await.map_err(|e| format!("{e:#}"));
            }
            let tool = tool.ok_or_else(|| format!("Unknown tool: {name}"))?;
            call_tool(&ide, tool, &ToolArgs::new(args), asker, frontend).await.map_err(|e| format!("{e:#}"))
        })
    }

    fn thread_choices(&self, project: PathBuf) -> LocalFuture<Result<ThreadChoices, String>> {
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let (ide, ix) = open_here_at(ide, &project)?;
            let (_, listing) = bindings::owner_and_choices(&ide.read(), ix).map_err(|e| format!("{e:#}"))?;
            listing.await.map_err(|e| format!("{e:#}"))
        })
    }

    fn configure_thread(&self, project: PathBuf, choice: String, values: FormValues) -> LocalFuture<Result<PreparedThread, String>> {
        let ide = self.ide.upgrade();
        Box::pin(async move {
            let (ide, ix) = open_here_at(ide, &project)?;
            let preparing = bindings::prepare(&ide, ix, Requester::Person, Some(choice), values).map_err(|e| format!("{e:#}"))?;
            preparing.await.map_err(|e| format!("{e:#}"))
        })
    }
}

/// The engine `ide`, while code-code is open, with the index of its project at
/// `project`, which must be one of this machine.
fn open_here_at(ide: Option<Model<Ide>>, project: &Path) -> Result<(Model<Ide>, usize), String> {
    let ide = ide.ok_or_else(|| "code-code is closing".to_string())?;
    let ix = ide.read().index_here(project);
    let ix = ix.ok_or_else(|| format!("No project {} is open here", project.display()))?;
    Ok((ide, ix))
}
