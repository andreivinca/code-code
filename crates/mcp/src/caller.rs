//! The project an agent works in, as the folder its stdio bridge was started in says: an
//! agent of a project's chat works in the project's folder. Its calls act on that project
//! unless they name another, the handshake tells it about the project, and `tools/list`
//! holds only the tools the project takes. The Lead works in no project, so none of this
//! changes anything for it.

use std::path::{Path, PathBuf};

use code_code_core::Ide;
use code_code_core::workspace::WorkspaceState;
use serde_json::Value;

use crate::tools::Feature;

/// The key of a request's `_meta` that says the folder its caller works in, which the
/// stdio bridge adds.
pub(crate) const CALLER_FOLDER: &str = "code-code/folder";

/// The folder the caller of a request with `params` works in, when its client says.
pub(crate) fn folder_of(params: &Value) -> Option<PathBuf> {
    params.get("_meta").and_then(|meta| meta.get(CALLER_FOLDER)).and_then(Value::as_str).map(PathBuf::from)
}

/// The project of this machine an agent works in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Caller {
    pub name: String,
    pub path: PathBuf,
    pub kind: String,
    /// What the project is called ("Solution", "SQL Server").
    pub noun: String,
    /// What its plugin tells the agent of it.
    pub brief: Option<String>,
    /// What it has that tools need.
    pub features: Vec<Feature>,
}

impl Caller {
    /// The project of this machine whose folder holds `folder`, loaded if needed; `None`
    /// when no project does (the Lead's home folder).
    pub(crate) fn of(ide: &mut Ide, folder: &Path) -> Option<Caller> {
        let ix = ide.project_holding(None, folder)?;
        let workspace = ide.loaded_workspace(ix).ok()?;
        let workspace = workspace.read();
        let project = workspace.project()?;
        let features = [
            (Feature::Files, workspace.plugin_tree().is_none()),
            (Feature::Runs, workspace.run_menu().is_some()),
            (Feature::Tree, workspace.plugin_tree().is_some()),
            (Feature::Queries, workspace.text_runner().is_some()),
            (Feature::Views, workspace.plugin_tree().is_some() || workspace.text_runner().is_some()),
            (Feature::Terminals, workspace.has_terminals()),
        ];
        Some(Caller {
            name: project.name().to_string(),
            path: project.path().to_path_buf(),
            kind: project.kind().to_string(),
            noun: project.model().noun().to_string(),
            brief: project.model().agent_brief(),
            features: features.into_iter().filter(|(_, has)| *has).map(|(feature, _)| feature).collect(),
        })
    }

    pub(crate) fn has(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    /// What the handshake tells the agent of its project.
    pub(crate) fn instructions(&self) -> String {
        let about = format!(
            "You work in the project {}, a {} (`{}`) at {}. Tools act on it when given no `project`, `path` or `machine`, \
             and the tools listed are the ones it takes.",
            self.name,
            self.noun,
            self.kind,
            self.path.display()
        );
        match &self.brief {
            Some(brief) => format!("{about} {brief}"),
            None => about,
        }
    }
}

#[cfg(test)]
mod tests {
    use code_code_core::Ide;
    use code_code_core::plugin::Plugins;

    use super::Caller;
    use crate::tools::Feature;

    #[test]
    fn a_folder_in_a_project_names_it_and_what_it_has() {
        let root = std::env::temp_dir().join(format!("code-code-caller-of-{}", std::process::id()));
        let project = root.join("app");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let path = ide.update(|ide| ide.open_project(project)).map(|opened| ide.read().projects()[opened.index].path().to_path_buf()).unwrap();
        let caller = ide.update(|ide| Caller::of(ide, &path.join("src"))).unwrap();
        assert_eq!((caller.name.as_str(), caller.kind.as_str(), caller.path.as_path()), ("app", "folder", path.as_path()));
        assert!(caller.has(Feature::Files) && caller.has(Feature::Terminals) && !caller.has(Feature::Tree) && !caller.has(Feature::Queries));
        assert!(caller.instructions().starts_with("You work in the project app"));
        assert_eq!(ide.update(|ide| Caller::of(ide, &root)), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
