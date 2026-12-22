//! The palette steps, as in VS Code's Remote-SSH. Add Remote code-code Machine picks the
//! machine (one connected before, one of `~/.ssh/config`, or one typed); when no
//! code-code runs there and none is on the machine's `PATH`, it asks where it is
//! there. Open Project on a machine browses its folders for one to open there.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, Found, Opening, Pick, PickItem};
use code_code_core::runtime::LocalFuture;
use code_code_remote_protocol::{Entry, Listing, calls};

use crate::hosts::{Hosts, Reach};
use crate::machine::CodeCodeMachine;
use crate::workspace::CodeCodeWorkspace;

/// Where Add Remote code-code Machine is.
#[derive(Clone)]
enum Stage {
    /// Picking the machine.
    Machine,
    /// Typing where code-code is on the machine `machine`, where none runs and none is on its `PATH`.
    Program { machine: String },
}

/// The steps of Add Remote code-code Machine.
#[derive(Clone)]
pub(crate) struct AddMachine {
    reach: Reach,
    stage: Rc<RefCell<Stage>>,
}

impl AddMachine {
    pub(crate) fn new(reach: &Reach) -> Self {
        Self { reach: reach.clone(), stage: Rc::new(RefCell::new(Stage::Machine)) }
    }

    /// The step after `answer` to the stage shown; a failure shows that stage again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let stage = self.stage.borrow().clone();
        let machine = match (&stage, answer) {
            (Stage::Machine, FlowAnswer::Item(ix)) => match machines(&self.reach.hosts).into_iter().nth(ix) {
                Some(machine) => machine,
                None => return FlowStep::Pick(self.pick(&stage, Some("No such machine".into()))),
            },
            (Stage::Machine, FlowAnswer::Typed(machine)) => machine.trim().to_string(),
            (Stage::Program { machine }, FlowAnswer::Typed(program)) => {
                self.reach.hosts.set_program(machine, program.trim());
                machine.clone()
            }
            (Stage::Program { .. }, FlowAnswer::Item(_)) => return FlowStep::Pick(self.pick(&stage, Some("Type where code-code is".into()))),
        };
        let host = self.reach.host(&machine);
        match host.call(calls::list_projects()).await {
            Ok(_) => FlowStep::Done(Found::Machine(CodeCodeMachine::added(&machine, &self.reach))),
            Err(_) if host.program_missing() => {
                let next = Stage::Program { machine };
                let pick = self.pick(&next, None);
                *self.stage.borrow_mut() = next;
                FlowStep::Pick(pick)
            }
            Err(error) => FlowStep::Pick(self.pick(&stage, Some(format!("{error:#}")))),
        }
    }

    /// What `stage` shows, with `problem` in the query box when the last step failed.
    fn pick(&self, stage: &Stage, problem: Option<String>) -> Pick {
        let (placeholder, items, typed) = match stage {
            Stage::Machine => (
                "Pick the machine, or type user@host".to_string(),
                machines(&self.reach.hosts).into_iter().map(|machine| PickItem::new(machine, "")).collect(),
                "Connect to {}",
            ),
            Stage::Program { machine } => {
                let tried = self.reach.hosts.program(machine).map_or_else(|| "on its PATH".to_string(), |program| format!("at {program}"));
                (
                    format!("No code-code runs on {machine}, and none is {tried}. Start code-code there, or type where it is, like C:\\Tools\\code-code\\code-code.exe"),
                    Vec::new(),
                    "Run {}",
                )
            }
        };
        Pick {
            placeholder: with_problem(placeholder, problem),
            items,
            typed: Some(typed.to_string()),
            working: "Connecting...".to_string(),
            query: String::new(),
            title: None,
        }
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

/// The steps of Open Project on a machine added here: its folders, from its home folder,
/// down to the project file or the folder to open.
#[derive(Clone)]
pub(crate) struct OpenProject {
    /// The machine's name here: as `ssh` names it, after the machines it is reached through.
    machine: String,
    opening: Opening,
    reach: Reach,
    /// The folder shown, once listed.
    listing: Rc<RefCell<Option<Listing>>>,
}

/// What a row of a folder leads to: another folder (`None` for the home folder), or
/// the project to open; or what a typed path does: go into it when it is a folder,
/// else open it.
enum Next {
    Folder(Option<PathBuf>),
    Open(PathBuf),
    Typed(PathBuf),
}

impl OpenProject {
    pub(crate) fn new(machine: &str, opening: Opening, reach: &Reach) -> Self {
        Self { machine: machine.to_string(), opening, reach: reach.clone(), listing: Rc::new(RefCell::new(None)) }
    }

    /// The step after `answer` to the folder shown; a failure shows it again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let listing = self.listing.borrow().clone();
        let next = match (answer, &listing) {
            (FlowAnswer::Typed(path), _) => Next::Typed(PathBuf::from(path.trim())),
            (FlowAnswer::Item(ix), Some(listing)) => match folder_rows(listing, &self.opening).into_iter().nth(ix) {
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
        let host = self.reach.host(&self.machine);
        match next {
            Next::Folder(path) => match host.call(calls::list_directory(path)).await {
                Ok(listing) => self.show(listing, None),
                Err(error) => self.failed(error, listing),
            },
            Next::Open(path) => self.open(path, listing).await,
            Next::Typed(path) => match host.call(calls::list_directory(Some(path.clone()))).await {
                Ok(listing) => self.show(listing, None),
                Err(error) if self.opening.is_folder() => self.failed(error, listing),
                Err(_) => self.open(path, listing).await,
            },
        }
    }

    /// Open the project at `path`, or give the folder at `path` when the flow chooses
    /// one; a failure shows the folder `listing` again, saying why.
    async fn open(&self, path: PathBuf, listing: Option<Listing>) -> FlowStep {
        if self.opening == Opening::ChooseFolder {
            return FlowStep::Chosen(path);
        }
        let host = self.reach.host(&self.machine);
        match CodeCodeWorkspace::open(&host, path, &self.reach).await {
            Ok(project) => FlowStep::Done(Found::Projects(vec![project])),
            Err(error) => self.failed(error, listing),
        }
    }

    /// The folder `listing` again (`None` before any), saying that the last step failed with `error`.
    fn failed(&self, error: anyhow::Error, listing: Option<Listing>) -> FlowStep {
        let problem = Some(format!("{error:#}"));
        match listing {
            Some(listing) => self.show(listing, problem),
            None => FlowStep::Pick(self.folder_pick(Vec::new(), String::new(), problem)),
        }
    }

    /// Show the folder `listing`, its path in the query box to edit, with `problem` over
    /// it when the last step failed.
    fn show(&self, listing: Listing, problem: Option<String>) -> FlowStep {
        let items = folder_rows(&listing, &self.opening).iter().map(|row| row.item(&listing, &self.opening)).collect();
        let query = folder_query(&listing.path);
        *self.listing.borrow_mut() = Some(listing);
        FlowStep::Pick(self.folder_pick(items, query, problem))
    }

    /// What a folder shows: its rows `items`, its path `query` in the query box, and
    /// `problem` over it when the last step failed.
    fn folder_pick(&self, items: Vec<PickItem>, query: String, problem: Option<String>) -> Pick {
        Pick {
            placeholder: "Type a path".to_string(),
            items,
            typed: Some("Go to {}".to_string()),
            working: "Opening...".to_string(),
            query,
            title: Some(with_problem(self.title(), problem)),
        }
    }

    /// What the steps are for, as the menu entry that started them says: "Open Folder on workpc".
    fn title(&self) -> String {
        format!("{} on {}", self.opening.label().trim_end_matches("..."), self.machine)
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
    /// The row as the flow for `opening` shows it.
    fn item(&self, listing: &Listing, opening: &Opening) -> PickItem {
        match self {
            FolderRow::OpenHere if *opening == Opening::ChooseFolder => PickItem::new("Choose this folder", listing.path.display().to_string()),
            FolderRow::OpenHere => PickItem::new("Open this folder", listing.path.display().to_string()),
            FolderRow::Enter(path) if Some(path) == listing.parent.as_ref() => PickItem::new("..", "the folder above"),
            FolderRow::Enter(path) => entry_item(listing, path, "/"),
            FolderRow::Open(path) => entry_item(listing, path, ""),
        }
    }
}

/// The row of the entry of `listing` at `path`: its name, then `mark`, and the kind of
/// project it opens as.
fn entry_item(listing: &Listing, path: &Path, mark: &str) -> PickItem {
    let entry = listing.entries.iter().find(|entry| entry.path == path);
    let name = entry.map_or_else(|| path.display().to_string(), |entry| entry.name.clone());
    let kind = entry.and_then(|entry| entry.kind.clone()).unwrap_or_default();
    PickItem::new(format!("{name}{mark}"), kind)
}

/// The rows of `listing` for `opening`, in the order shown: what opens first (the folder
/// itself, or the files of the plugin asked for), then the folders to go into, then the
/// one above.
fn folder_rows(listing: &Listing, opening: &Opening) -> Vec<FolderRow> {
    let open_here = opening.is_folder().then_some(FolderRow::OpenHere);
    let opens = |entry: &Entry| match opening {
        Opening::ProjectFile { kind, .. } => !entry.folder && entry.kind.as_ref() == Some(kind),
        Opening::Folder | Opening::ChooseFolder => false,
    };
    let files = listing.entries.iter().filter(|entry| opens(entry)).map(|entry| FolderRow::Open(entry.path.clone()));
    let folders = listing.entries.iter().filter(|entry| entry.folder).map(|entry| FolderRow::Enter(entry.path.clone()));
    let parent = listing.parent.clone().map(FolderRow::Enter);
    open_here.into_iter().chain(files).chain(folders).chain(parent).collect()
}

/// The folder `path` as the query box starts with it: ending with its separator, so
/// what is typed after it narrows its entries.
fn folder_query(path: &Path) -> String {
    let path = path.display().to_string();
    let separator = if path.contains('\\') {
        '\\'
    } else {
        '/'
    };
    match path.ends_with(['/', '\\']) {
        true => path,
        false => format!("{path}{separator}"),
    }
}

/// The machines to offer: those connected to before, then the hosts of `~/.ssh/config`.
fn machines(hosts: &Hosts) -> Vec<String> {
    let mut machines = hosts.names();
    for machine in ssh_config_hosts() {
        if !machines.contains(&machine) {
            machines.push(machine);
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
    use std::path::{Path, PathBuf};

    use code_code_core::plugin::remote::Opening;
    use code_code_remote_protocol::{Entry, Listing};

    use super::{FolderRow, folder_query, folder_rows, parse_ssh_hosts};

    #[test]
    fn a_folder_is_opened_from_its_rows_and_a_project_file_from_its_plugins_files() {
        let entry = |name: &str, kind: Option<&str>| Entry { name: name.into(), path: PathBuf::from(format!("/src/{name}")), folder: kind.is_none(), kind: kind.map(str::to_string) };
        let entries = vec![entry("Api", None), entry("Api.slnx", Some("dotnet")), entry("main.go", Some("go"))];
        let listing = Listing { path: "/src".into(), parent: Some("/".into()), entries };
        let shown = |opening: &Opening| {
            folder_rows(&listing, opening)
                .into_iter()
                .map(|row| match row {
                    FolderRow::OpenHere => "open here".to_string(),
                    FolderRow::Enter(path) => format!("enter {}", path.display()),
                    FolderRow::Open(path) => format!("open {}", path.display()),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&Opening::Folder), ["open here", "enter /src/Api", "enter /"]);
        assert_eq!(shown(&Opening::ChooseFolder), ["open here", "enter /src/Api", "enter /"]);
        let dotnet = Opening::ProjectFile { kind: "dotnet".into(), label: "Open .net Solution...".into() };
        assert_eq!(shown(&dotnet), ["open /src/Api.slnx", "enter /src/Api", "enter /"]);
    }

    #[test]
    fn a_folder_starts_the_query_with_its_separator() {
        assert_eq!(folder_query(Path::new("/src")), "/src/");
        assert_eq!(folder_query(Path::new("/")), "/");
        assert_eq!(folder_query(Path::new("E:\\A2Z")), "E:\\A2Z\\");
        assert_eq!(folder_query(Path::new("E:\\")), "E:\\");
    }

    #[test]
    fn ssh_config_hosts_leave_patterns_out() {
        let config = "Host build-server dev\n  HostName 10.0.0.2\nhost *.internal\nHost !bad gpu\nHostName other\n";
        assert_eq!(parse_ssh_hosts(config), vec!["build-server", "dev", "gpu"]);
    }
}
