//! The project an agent works for, as its stdio bridge says: an agent of a project's chat
//! works in the project's folder, or in another folder the chat started its thread in, and
//! the bridge says both the folder and the thread. Its calls act on that project unless
//! they name another, the handshake tells it about the project, and `tools/list` holds only
//! the tools the project takes. The Lead works in no project, so none of this changes
//! anything for it.

use std::path::PathBuf;

use code_code_core::Ide;
use code_code_core::workspace::WorkspaceState;
use serde_json::Value;

use crate::tools::Feature;

/// The key of a request's `_meta` that says the folder its caller works in, which the
/// stdio bridge adds.
pub(crate) const CALLER_FOLDER: &str = "code-code/folder";

/// The key of a request's `_meta` that says the chat thread its caller is the agent of,
/// which the stdio bridge adds when it was started for one.
pub(crate) const CALLER_THREAD: &str = "code-code/thread";

/// Where the caller of a request works, as its client says in the request's `_meta`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Origin {
    /// The chat thread the caller is the agent of.
    pub thread: Option<String>,
    /// The folder it works in.
    pub folder: Option<PathBuf>,
}

impl Origin {
    /// Where the caller of a request with `params` works.
    pub(crate) fn of(params: &Value) -> Origin {
        let said = |key: &str| params.get("_meta").and_then(|meta| meta.get(key)).and_then(Value::as_str);
        Origin { thread: said(CALLER_THREAD).map(str::to_string), folder: said(CALLER_FOLDER).map(PathBuf::from) }
    }

    /// Whether its client said nothing of where it works.
    pub(crate) fn is_unknown(&self) -> bool {
        self.thread.is_none() && self.folder.is_none()
    }

    /// The project of this machine the caller works for: for the agent of a thread a chat
    /// started in another folder than its own, that chat's project (none for the Lead's);
    /// else the one whose folder holds the folder it works in.
    pub(crate) fn project(&self, ide: &Ide) -> Option<usize> {
        if let Some(chat) = self.thread.as_deref().and_then(|thread| ide.chat_of_thread_elsewhere(None, thread)) {
            return ide.project_holding(None, &chat);
        }
        ide.project_holding(None, self.folder.as_deref()?)
    }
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
    /// The project of this machine a caller from `origin` works for ([`Origin::project`]),
    /// loaded if needed; `None` when there is none (the Lead).
    pub(crate) fn of(ide: &mut Ide, origin: &Origin) -> Option<Caller> {
        let ix = origin.project(ide)?;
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

    use super::{Caller, Origin};
    use crate::tools::Feature;

    /// A caller working in `folder`, for no thread.
    fn in_folder(folder: &std::path::Path) -> Origin {
        Origin { thread: None, folder: Some(folder.to_path_buf()) }
    }

    #[test]
    fn a_folder_in_a_project_names_it_and_what_it_has() {
        let root = std::env::temp_dir().join(format!("code-code-caller-of-{}", std::process::id()));
        let project = root.join("app");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let path = ide.update(|ide| ide.open_project(project)).map(|opened| ide.read().projects()[opened.index].path().to_path_buf()).unwrap();
        let caller = ide.update(|ide| Caller::of(ide, &in_folder(&path.join("src")))).unwrap();
        assert_eq!((caller.name.as_str(), caller.kind.as_str(), caller.path.as_path()), ("app", "folder", path.as_path()));
        assert!(caller.has(Feature::Files) && caller.has(Feature::Terminals) && !caller.has(Feature::Tree) && !caller.has(Feature::Queries));
        assert!(caller.instructions().starts_with("You work in the project app"));
        assert_eq!(ide.update(|ide| Caller::of(ide, &in_folder(&root))), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_thread_a_chat_started_elsewhere_works_for_the_chats_project() {
        let root = std::env::temp_dir().join(format!("code-code-caller-elsewhere-{}", std::process::id()));
        let (app, other) = (root.join("app"), root.join("other"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let app = ide.update(|ide| ide.open_project(app)).map(|opened| ide.read().projects()[opened.index].dir().to_path_buf()).unwrap();
        let other = ide.update(|ide| ide.open_project(other)).map(|opened| ide.read().projects()[opened.index].dir().to_path_buf()).unwrap();
        ide.update(|ide| ide.add_chat_thread_elsewhere(None, &app.to_string_lossy(), "t1".into()));
        ide.update(|ide| ide.add_chat_thread_elsewhere(None, &root.join("home").to_string_lossy(), "lead".into()));
        let project_of = |thread: &str| ide.update(|ide| Caller::of(ide, &Origin { thread: Some(thread.into()), folder: Some(other.clone()) })).map(|caller| caller.name);
        assert_eq!(project_of("t1").as_deref(), Some("app"));
        assert_eq!(project_of("lead"), None);
        assert_eq!(project_of("not-elsewhere").as_deref(), Some("other"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
