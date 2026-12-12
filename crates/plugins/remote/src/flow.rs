//! The palette steps, as in VS Code's Remote-SSH. Add Remote code-code Machine picks the
//! machine (one connected before, one of `~/.ssh/config`, or one typed); when no
//! code-code runs there and none is on the machine's `PATH`, it asks where it is
//! there. Open Project on a machine browses its folders for one to open there.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use code_code_core::events::Events;
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, Found, LocalFuture, Pick, PickItem};

use crate::host::Hosts;
use crate::machine::CodeCodeMachine;
use crate::protocol::Listing;
use crate::workspace::CodeCodeWorkspace;

/// Where Add Remote code-code Machine is.
#[derive(Clone)]
enum Stage {
    /// Picking the machine.
    Machine,
    /// Typing where code-code is on the machine `name`, where none runs and none is on its `PATH`.
    Program { name: String },
}

/// The steps of Add Remote code-code Machine.
#[derive(Clone)]
pub(crate) struct AddMachine {
    hosts: Hosts,
    events: Events,
    stage: Rc<RefCell<Stage>>,
}

impl AddMachine {
    pub(crate) fn new(hosts: &Hosts, events: &Events) -> Self {
        Self { hosts: hosts.clone(), events: events.clone(), stage: Rc::new(RefCell::new(Stage::Machine)) }
    }

    /// The step after `answer` to the stage shown; a failure shows that stage again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let stage = self.stage.borrow().clone();
        let name = match (&stage, answer) {
            (Stage::Machine, FlowAnswer::Item(ix)) => match machines(&self.hosts).into_iter().nth(ix) {
                Some(name) => name,
                None => return FlowStep::Pick(self.pick(&stage, Some("No such machine".into()))),
            },
            (Stage::Machine, FlowAnswer::Typed(name)) => name.trim().to_string(),
            (Stage::Program { name }, FlowAnswer::Typed(program)) => {
                self.hosts.set_program(name, program.trim());
                name.clone()
            }
            (Stage::Program { .. }, FlowAnswer::Item(_)) => return FlowStep::Pick(self.pick(&stage, Some("Type where code-code is".into()))),
        };
        let host = self.hosts.get(&name, &self.events);
        match host.list_projects().await {
            Ok(_) => FlowStep::Done(Found::Machine(CodeCodeMachine::added(&name, &self.hosts, &self.events))),
            Err(_) if host.program_missing() => {
                let next = Stage::Program { name };
                let pick = self.pick(&next, None);
                *self.stage.borrow_mut() = next;
                FlowStep::Pick(pick)
            }
            Err(error) => FlowStep::Pick(self.pick(&stage, Some(format!("{error:#}")))),
        }
    }

    /// What `stage` shows, with `problem` in the query box when the last step failed.
    fn pick(&self, stage: &Stage, problem: Option<String>) -> Pick {
        let (placeholder, items) = match stage {
            Stage::Machine => (
                "Pick the machine, or type user@host".to_string(),
                machines(&self.hosts).into_iter().map(|name| PickItem::new(name, "")).collect(),
            ),
            Stage::Program { name } => {
                let tried = self.hosts.program(name).map_or_else(|| "on its PATH".to_string(), |program| format!("at {program}"));
                (
                    format!("No code-code runs on {name}, and none is {tried}. Start code-code there, or type where it is, like C:\\Tools\\code-code\\code-code.exe"),
                    Vec::new(),
                )
            }
        };
        let typed = match stage {
            Stage::Machine => "Connect to {}",
            Stage::Program { .. } => "Run {}",
        };
        Pick { placeholder: with_problem(placeholder, problem), items, typed: Some(typed.to_string()), working: "Connecting...".to_string() }
    }
}

impl Flow for AddMachine {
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

/// The steps of Open Project on a machine added here: its folders, from its home folder.
#[derive(Clone)]
pub(crate) struct OpenProject {
    /// The machine, as `ssh` names it.
    name: String,
    hosts: Hosts,
    events: Events,
    /// The folder shown, once listed.
    listing: Rc<RefCell<Option<Listing>>>,
}

/// What a row of a folder leads to: another folder (`None` for the home folder), or
/// the project to open.
enum Next {
    Folder(Option<PathBuf>),
    Open(PathBuf),
}

impl OpenProject {
    pub(crate) fn new(name: &str, hosts: &Hosts, events: &Events) -> Self {
        Self { name: name.to_string(), hosts: hosts.clone(), events: events.clone(), listing: Rc::new(RefCell::new(None)) }
    }

    /// The step after `answer` to the folder shown; a failure shows it again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let listing = self.listing.borrow().clone();
        let next = match (answer, &listing) {
            (FlowAnswer::Typed(path), _) => Next::Open(PathBuf::from(path.trim())),
            (FlowAnswer::Item(ix), Some(listing)) => match folder_rows(listing).into_iter().nth(ix) {
                Some(FolderRow::OpenHere) => Next::Open(listing.path.clone()),
                Some(FolderRow::Enter(path)) => Next::Folder(Some(path)),
                Some(FolderRow::Open(path)) => Next::Open(path),
                None => return self.show(listing.clone(), Some("No such entry".into())),
            },
            (FlowAnswer::Item(_), None) => Next::Folder(None),
        };
        self.go(next, listing).await
    }

    /// Go where `next` leads from the folder `listing` shows (`None` before any).
    async fn go(&self, next: Next, listing: Option<Listing>) -> FlowStep {
        let host = self.hosts.get(&self.name, &self.events);
        let failed = |error: anyhow::Error| match listing.clone() {
            Some(listing) => self.show(listing, Some(format!("{error:#}"))),
            None => FlowStep::Pick(Pick { placeholder: format!("{error:#}"), items: Vec::new(), typed: Some("Open {}".into()), working: "Opening...".into() }),
        };
        match next {
            Next::Folder(path) => match host.list_directory(path).await {
                Ok(listing) => self.show(listing, None),
                Err(error) => failed(error),
            },
            Next::Open(path) => match host.open_project(path).await {
                Ok(project) => FlowStep::Done(Found::Projects(vec![CodeCodeWorkspace::project(&self.name, project, &self.hosts, &self.events)])),
                Err(error) => failed(error),
            },
        }
    }

    /// Show the folder `listing`, with `problem` in the query box when the last step failed.
    fn show(&self, listing: Listing, problem: Option<String>) -> FlowStep {
        let placeholder = format!("{} on {}: pick a folder or a project file, or type a path", listing.path.display(), self.name);
        let items = folder_rows(&listing).iter().map(|row| row.item(&listing)).collect();
        *self.listing.borrow_mut() = Some(listing);
        FlowStep::Pick(Pick { placeholder: with_problem(placeholder, problem), items, typed: Some("Open {}".to_string()), working: "Opening...".to_string() })
    }
}

impl Flow for OpenProject {
    fn start(&self) -> LocalFuture<FlowStep> {
        *self.listing.borrow_mut() = None;
        let this = self.clone();
        Box::pin(async move { this.go(Next::Folder(None), None).await })
    }

    fn answer(&self, answer: FlowAnswer) -> LocalFuture<FlowStep> {
        let this = self.clone();
        Box::pin(async move { this.step(answer).await })
    }
}

/// `placeholder`, after `problem` when the last step failed.
fn with_problem(placeholder: String, problem: Option<String>) -> String {
    match problem {
        Some(problem) => format!("{problem}. {placeholder}"),
        None => placeholder,
    }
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
    use super::parse_ssh_hosts;

    #[test]
    fn ssh_config_hosts_leave_patterns_out() {
        let config = "Host build-server dev\n  HostName 10.0.0.2\nhost *.internal\nHost !bad gpu\nHostName other\n";
        assert_eq!(parse_ssh_hosts(config), vec!["build-server", "dev", "gpu"]);
    }
}
