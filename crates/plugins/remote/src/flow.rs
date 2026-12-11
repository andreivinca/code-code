//! Add Remote code-code Project: the palette steps, as in VS Code's Remote-SSH.
//! Pick the machine (one connected before, one of `~/.ssh/config`, or one typed),
//! then a project of its code-code's list, all of them (and those it gets later),
//! or browse its folders for one. When no
//! code-code runs there and none is on the machine's `PATH`, the flow asks where
//! it is there.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::Events;
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, LocalFuture, Pick, PickItem, RemoteProjectInfo};

use crate::host::{Host, Hosts};
use crate::protocol::Listing;
use crate::workspace::CodeCodeWorkspace;

/// Where the flow is.
#[derive(Clone)]
enum Stage {
    /// Picking the machine.
    Machine,
    /// Typing where code-code is on the machine `name`, where none runs and none is on its `PATH`.
    Program { name: String },
    /// Picking a project of the machine's list, or to browse its folders.
    Project { host: Rc<Host>, projects: Vec<RemoteProjectInfo> },
    /// Browsing the machine's folders.
    Folder { host: Rc<Host>, listing: Listing },
}

/// The steps of Add Remote code-code Project.
#[derive(Clone)]
pub(crate) struct AddProject {
    hosts: Hosts,
    events: Events,
    stage: Rc<RefCell<Stage>>,
}

/// What a step leads to: the next stage, the project found, or all of the machine's.
enum Next {
    Stage(Stage),
    Open { host: Rc<Host>, path: PathBuf },
    All { host: Rc<Host>, projects: Vec<RemoteProjectInfo> },
}

impl AddProject {
    pub(crate) fn new(hosts: &Hosts, events: &Events) -> Self {
        Self { hosts: hosts.clone(), events: events.clone(), stage: Rc::new(RefCell::new(Stage::Machine)) }
    }

    /// The step after `answer` to the stage shown; a failure shows that stage again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let stage = self.stage.borrow().clone();
        let next = match self.next(&stage, answer).await {
            Ok(next) => next,
            Err(error) => return FlowStep::Pick(self.pick(&stage, Some(format!("{error:#}")))),
        };
        match next {
            Next::Stage(next) => {
                let pick = self.pick(&next, None);
                *self.stage.borrow_mut() = next;
                FlowStep::Pick(pick)
            }
            Next::Open { host, path } => match host.open_project(path).await {
                Ok(project) => FlowStep::Done(vec![CodeCodeWorkspace::project(host.name(), project, &self.hosts, &self.events)]),
                Err(error) => FlowStep::Pick(self.pick(&stage, Some(format!("{error:#}")))),
            },
            Next::All { host, projects } => {
                self.hosts.import_all(host.name(), &projects);
                let projects = projects.into_iter().map(|project| CodeCodeWorkspace::project(host.name(), project, &self.hosts, &self.events));
                FlowStep::Done(projects.collect())
            }
        }
    }

    async fn next(&self, stage: &Stage, answer: FlowAnswer) -> anyhow::Result<Next> {
        match (stage, answer) {
            (Stage::Machine, answer) => {
                let name = match answer {
                    FlowAnswer::Item(ix) => machines(&self.hosts).into_iter().nth(ix).ok_or_else(|| anyhow::anyhow!("No such machine"))?,
                    FlowAnswer::Typed(name) => name.trim().to_string(),
                };
                self.connect(name).await
            }
            (Stage::Program { name }, FlowAnswer::Typed(program)) => {
                self.hosts.set_program(name, program.trim());
                self.connect(name.clone()).await
            }
            (Stage::Program { .. }, FlowAnswer::Item(_)) => anyhow::bail!("Type where code-code is"),
            (Stage::Project { host, projects }, FlowAnswer::Item(ix)) => {
                let row = project_rows(projects).into_iter().nth(ix).ok_or_else(|| anyhow::anyhow!("No such project"))?;
                match row {
                    ProjectRow::Browse => {
                        let listing = host.list_directory(None).await?;
                        Ok(Next::Stage(Stage::Folder { host: host.clone(), listing }))
                    }
                    ProjectRow::All => Ok(Next::All { host: host.clone(), projects: projects.clone() }),
                    ProjectRow::Open(project) => Ok(Next::Open { host: host.clone(), path: project.path }),
                }
            }
            (Stage::Project { host, .. } | Stage::Folder { host, .. }, FlowAnswer::Typed(path)) => {
                Ok(Next::Open { host: host.clone(), path: PathBuf::from(path.trim()) })
            }
            (Stage::Folder { host, listing }, FlowAnswer::Item(ix)) => {
                let rows = folder_rows(listing);
                let row = rows.into_iter().nth(ix).ok_or_else(|| anyhow::anyhow!("No such entry"))?;
                match row {
                    FolderRow::OpenHere => Ok(Next::Open { host: host.clone(), path: listing.path.clone() }),
                    FolderRow::Enter(path) => {
                        let listing = host.list_directory(Some(path)).await?;
                        Ok(Next::Stage(Stage::Folder { host: host.clone(), listing }))
                    }
                    FolderRow::Open(path) => Ok(Next::Open { host: host.clone(), path }),
                }
            }
        }
    }

    /// Connect to the machine `name` and list its projects; when code-code is not
    /// where ssh looked, ask where it is.
    async fn connect(&self, name: String) -> anyhow::Result<Next> {
        let host = self.hosts.get(&name, &self.events);
        match host.list_projects().await {
            Ok(projects) => Ok(Next::Stage(Stage::Project { host, projects })),
            Err(_) if host.program_missing() => Ok(Next::Stage(Stage::Program { name })),
            Err(error) => Err(error),
        }
    }

    /// What `stage` shows, with `problem` in the query box when the last step failed.
    fn pick(&self, stage: &Stage, problem: Option<String>) -> Pick {
        let (placeholder, items, typed, working) = match stage {
            Stage::Machine => (
                "Pick the machine, or type user@host".to_string(),
                machines(&self.hosts).into_iter().map(|name| PickItem::new(name, "")).collect(),
                Some("Connect to {}".to_string()),
                "Connecting...".to_string(),
            ),
            Stage::Program { name } => {
                let tried = self.hosts.program(name).map_or_else(|| "on its PATH".to_string(), |program| format!("at {program}"));
                (
                    format!("No code-code runs on {name}, and none is {tried}. Start code-code there, or type where it is, like C:\\Tools\\code-code\\code-code.exe"),
                    Vec::new(),
                    Some("Run {}".to_string()),
                    "Connecting...".to_string(),
                )
            }
            Stage::Project { host, projects } => (
                format!("Pick a project of {}, or type its path there", host.name()),
                project_rows(projects).iter().map(|row| row.item(host.name(), projects.len())).collect(),
                Some("Open {}".to_string()),
                "Opening...".to_string(),
            ),
            Stage::Folder { host, listing } => (
                format!("{} on {}: pick a folder or a project file, or type a path", listing.path.display(), host.name()),
                folder_rows(listing).iter().map(|row| row.item(listing)).collect(),
                Some("Open {}".to_string()),
                "Opening...".to_string(),
            ),
        };
        let placeholder = match problem {
            Some(problem) => format!("{problem}. {placeholder}"),
            None => placeholder,
        };
        Pick { placeholder, items, typed, working }
    }
}

impl Flow for AddProject {
    fn start(&self) -> LocalFuture<FlowStep> {
        *self.stage.borrow_mut() = Stage::Machine;
        let pick = self.pick(&Stage::Machine, None);
        Box::pin(async move { FlowStep::Pick(pick) })
    }

    fn answer(&self, answer: FlowAnswer) -> LocalFuture<FlowStep> {
        let this = self.clone();
        Box::pin(async move { this.step(answer).await })
    }
}

/// A row of a machine's projects: browse its folders, add all of them, or add one.
enum ProjectRow {
    Browse,
    All,
    Open(RemoteProjectInfo),
}

impl ProjectRow {
    /// The row on machine `host`, which has `count` projects.
    fn item(&self, host: &str, count: usize) -> PickItem {
        match self {
            ProjectRow::Browse => PickItem::new(format!("Open a project on {host}..."), "browse its folders"),
            ProjectRow::All => PickItem::new(format!("Add All Projects of {host}"), format!("the {count} it has, and those it gets later")),
            ProjectRow::Open(project) => PickItem::new(&project.name, project.path.display().to_string()),
        }
    }
}

/// The rows of a machine with `projects`, in the order shown; adding them all is
/// offered when it has any.
fn project_rows(projects: &[RemoteProjectInfo]) -> Vec<ProjectRow> {
    let all = (!projects.is_empty()).then_some(ProjectRow::All);
    let listed = projects.iter().cloned().map(ProjectRow::Open);
    std::iter::once(ProjectRow::Browse).chain(all).chain(listed).collect()
}

/// A row of a folder: open the folder itself, go into a folder (or up), or open a project file.
enum FolderRow {
    OpenHere,
    Enter(PathBuf),
    Open(PathBuf),
}

impl FolderRow {
    fn item(&self, listing: &Listing) -> PickItem {
        match self {
            FolderRow::OpenHere => PickItem::new("Open this folder", listing.path.display().to_string()),
            FolderRow::Enter(path) if Some(path) == listing.parent.as_ref() => PickItem::new("..", "the folder above"),
            FolderRow::Enter(path) | FolderRow::Open(path) => {
                let entry = listing.entries.iter().find(|entry| &entry.path == path);
                let name = entry.map_or_else(|| path.display().to_string(), |entry| entry.name.clone());
                let kind = entry.and_then(|entry| entry.kind.clone()).unwrap_or_default();
                let label = if matches!(self, FolderRow::Enter(_)) { format!("{name}/") } else { name };
                PickItem::new(label, kind)
            }
        }
    }
}

/// The rows of `listing`, in the order shown.
fn folder_rows(listing: &Listing) -> Vec<FolderRow> {
    let parent = listing.parent.clone().map(FolderRow::Enter);
    let entries = listing.entries.iter().map(|entry| match entry.folder {
        true => FolderRow::Enter(entry.path.clone()),
        false => FolderRow::Open(entry.path.clone()),
    });
    std::iter::once(FolderRow::OpenHere).chain(parent).chain(entries).collect()
}

/// The machines to offer: those connected to before, then the hosts of `~/.ssh/config`.
fn machines(hosts: &Hosts) -> Vec<String> {
    let mut machines = hosts.names();
    for name in ssh_config_hosts() {
        if !machines.contains(&name) {
            machines.push(name);
        }
    }
    machines
}

/// The `Host` names of `~/.ssh/config`, patterns left out.
fn ssh_config_hosts() -> Vec<String> {
    let Some(config) = dirs::home_dir().and_then(|home| std::fs::read_to_string(home.join(".ssh").join("config")).ok()) else {
        return Vec::new();
    };
    parse_ssh_hosts(&config)
}

fn parse_ssh_hosts(config: &str) -> Vec<String> {
    config
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (keyword, names) = line.split_once(char::is_whitespace)?;
            keyword.eq_ignore_ascii_case("host").then_some(names)
        })
        .flat_map(str::split_whitespace)
        .filter(|name| !name.contains(['*', '?', '!']))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use code_code_core::plugin::remote::RemoteProjectInfo;

    use super::{ProjectRow, parse_ssh_hosts, project_rows};

    #[test]
    fn adding_all_projects_is_offered_when_the_machine_has_any() {
        let project = |name: &str| RemoteProjectInfo { name: name.into(), path: name.into(), dir: name.into(), kind: "folder".into(), detail: String::new() };
        let rows = project_rows(&[project("api"), project("web")]);
        assert!(matches!(rows.as_slice(), [ProjectRow::Browse, ProjectRow::All, ProjectRow::Open(a), ProjectRow::Open(b)] if a.name == "api" && b.name == "web"));
        assert!(matches!(project_rows(&[]).as_slice(), [ProjectRow::Browse]));
    }

    #[test]
    fn ssh_config_hosts_leave_patterns_out() {
        let config = "Host build-server dev\n  HostName 10.0.0.2\nhost *.internal\nHost !bad gpu\nHostName other\n";
        assert_eq!(parse_ssh_hosts(config), vec!["build-server", "dev", "gpu"]);
    }
}
