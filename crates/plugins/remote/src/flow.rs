//! The palette steps, as in VS Code's Remote-SSH. Add Remote code-code Machine picks the
//! machine (one connected before, one of `~/.ssh/config`, or one typed); when no
//! code-code runs there and none is on the machine's `PATH`, it asks where it is
//! there. Edit takes the same steps for a machine added, from the address it has.
//! Open Project on a machine browses its folders for one to open there, or makes a new one.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use code_code_core::machine_name::{HERE, added_by, joined, own_name};
use code_code_core::plugin::remote::{Flow, FlowAnswer, FlowStep, Found, Opening, Pick, PickItem, TextQuestion};
use code_code_core::runtime::LocalFuture;
use code_code_remote_protocol::{Entry, Listing, calls};

use crate::hosts::{Hosts, Reach};
use crate::machine::CodeCodeMachine;
use crate::workspace::CodeCodeWorkspace;

/// Where Add Remote code-code Machine, or Edit, is.
#[derive(Clone)]
enum Stage {
    /// Picking the machine, the query box starting with `query`.
    Machine { query: String },
    /// Typing where code-code is on the machine `machine`, where none runs and none is on its `PATH`.
    Program { machine: String },
}

/// The steps of Add Remote code-code Machine, and of Edit on a machine added.
#[derive(Clone)]
pub(crate) struct ReachMachine {
    reach: Reach,
    /// The machine edited, by its name here; `None` to add one.
    editing: Option<String>,
    stage: Rc<RefCell<Stage>>,
}

impl ReachMachine {
    /// The steps that add a machine.
    pub(crate) fn add(reach: &Reach) -> Self {
        Self::new(reach, None)
    }

    /// The steps that change where the machine added as `machine` is reached.
    pub(crate) fn edit(machine: &str, reach: &Reach) -> Self {
        Self::new(reach, Some(machine.to_string()))
    }

    fn new(reach: &Reach, editing: Option<String>) -> Self {
        let stage = Rc::new(RefCell::new(Self::first(editing.as_deref())));
        Self { reach: reach.clone(), editing, stage }
    }

    /// The first stage: picking the machine, from the address of the one edited.
    fn first(editing: Option<&str>) -> Stage {
        Stage::Machine { query: editing.map(own_name).unwrap_or_default().to_string() }
    }

    /// The step after `answer` to the stage shown; a failure shows that stage again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let stage = self.stage.borrow().clone();
        let machine = match (&stage, answer) {
            (Stage::Machine { .. }, FlowAnswer::Item(ix)) => match machines(&self.reach.hosts).into_iter().nth(ix) {
                Some(machine) => machine,
                None => return FlowStep::Pick(self.pick(&stage, Some("No such machine".into()))),
            },
            (Stage::Machine { .. }, FlowAnswer::Typed(machine)) => self.named_here(machine.trim()),
            (Stage::Program { machine }, FlowAnswer::Typed(program)) => {
                self.reach.hosts.set_program(machine, program.trim());
                machine.clone()
            }
            (Stage::Program { .. }, FlowAnswer::Item(_)) => return FlowStep::Pick(self.pick(&stage, Some("Type where code-code is".into()))),
        };
        if let Some(was) = &self.editing
            && let Err(error) = self.reach.prepare_edit(was, &machine)
        {
            return self.failed(stage, &machine, &error);
        }
        let reached = match &self.editing {
            Some(was) => self.reach.edit(was, &machine).await,
            None => self.reach.host(&machine).call(calls::list_projects()).await,
        };
        match reached {
            Ok(_) => FlowStep::Done(self.found(&machine)),
            Err(_) if self.reach.hosts.program_missing(&machine) => {
                let next = Stage::Program { machine };
                let pick = self.pick(&next, None);
                *self.stage.borrow_mut() = next;
                FlowStep::Pick(pick)
            }
            Err(error) => self.failed(stage, &machine, &error),
        }
    }

    /// The name here of the machine typed as `machine`: where the machine that added the one
    /// edited reaches it, when another one did.
    fn named_here(&self, machine: &str) -> String {
        joined(self.editing.as_deref().map_or(HERE, added_by), machine)
    }

    /// What the steps end with once `machine` answered.
    fn found(&self, machine: &str) -> Found {
        let reached = CodeCodeMachine::added(machine, &self.reach);
        match &self.editing {
            Some(was) => Found::Edited { was: was.clone(), machine: reached },
            None => Found::Machine(reached),
        }
    }

    /// `stage` again, saying that reaching `machine` failed with `error`; the address
    /// typed for a machine edited stays, to correct it.
    fn failed(&self, stage: Stage, machine: &str, error: &anyhow::Error) -> FlowStep {
        let stage = match stage {
            Stage::Machine { .. } if self.editing.is_some() => Stage::Machine { query: own_name(machine).to_string() },
            stage => stage,
        };
        let pick = self.pick(&stage, Some(format!("{error:#}")));
        *self.stage.borrow_mut() = stage;
        FlowStep::Pick(pick)
    }

    /// What `stage` shows, with `problem` when the last step failed: over the query box
    /// while that starts with an address, else in it.
    fn pick(&self, stage: &Stage, problem: Option<String>) -> Pick {
        if let (Stage::Machine { query }, Some(was)) = (stage, &self.editing) {
            return Pick {
                placeholder: "Type the machine's address, as user@host".to_string(),
                items: Vec::new(),
                typed: Some("Connect to {}".to_string()),
                working: "Connecting...".to_string(),
                query: query.clone(),
                title: Some(with_problem(format!("Edit {was}"), problem)),
            };
        }
        let (placeholder, items, typed) = match stage {
            Stage::Machine { .. } => (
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

impl Flow for ReachMachine {
    fn start(&self) -> LocalFuture<FlowStep> {
        let first = Self::first(self.editing.as_deref());
        let pick = self.pick(&first, None);
        *self.stage.borrow_mut() = first;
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
    /// Whether the name of a new folder in it is asked, rather than what to do with it.
    naming: Rc<Cell<bool>>,
}

/// What a row of a folder leads to: another folder (`None` for the home folder), or
/// the project to open; or what a typed path does: go into it when it is a folder,
/// else open it; or the new folder of the name typed, in the folder shown.
enum Next {
    Folder(Option<PathBuf>),
    Open(PathBuf),
    Typed(PathBuf),
    New { parent: PathBuf, name: String },
}

impl OpenProject {
    pub(crate) fn new(machine: &str, opening: Opening, reach: &Reach) -> Self {
        Self { machine: machine.to_string(), opening, reach: reach.clone(), listing: Rc::new(RefCell::new(None)), naming: Rc::new(Cell::new(false)) }
    }

    /// The step after `answer` to the folder shown; a failure shows it again, saying why.
    async fn step(&self, answer: FlowAnswer) -> FlowStep {
        let listing = self.listing.borrow().clone();
        let naming = self.naming.take();
        let next = match (answer, &listing) {
            (FlowAnswer::Typed(name), Some(listing)) if naming => Next::New { parent: listing.path.clone(), name: name.trim().to_string() },
            (FlowAnswer::Typed(path), _) => Next::Typed(PathBuf::from(path.trim())),
            (FlowAnswer::Item(ix), Some(listing)) => match folder_rows(listing, &self.opening).into_iter().nth(ix) {
                Some(FolderRow::OpenHere) => Next::Open(listing.path.clone()),
                Some(FolderRow::New) => return self.ask_name(listing),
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
            Next::New { parent, name } => match host.call(calls::create_folder(parent, name)).await {
                Ok(created) => self.show(created, None),
                Err(error) => self.failed(error, listing),
            },
        }
    }

    /// Ask for the name of a new folder in the folder `listing` shows.
    fn ask_name(&self, listing: &Listing) -> FlowStep {
        self.naming.set(true);
        FlowStep::Ask(TextQuestion { prompt: format!("Name of the new folder in {}", listing.path.display()), working: "Creating the folder...".to_string() })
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
        self.naming.set(false);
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

/// A row of a folder: open the folder itself, make a new one in it, go into a folder (or up),
/// or open a project file.
enum FolderRow {
    OpenHere,
    New,
    Enter(PathBuf),
    Open(PathBuf),
}

impl FolderRow {
    /// The row as the flow for `opening` shows it.
    fn item(&self, listing: &Listing, opening: &Opening) -> PickItem {
        match self {
            FolderRow::OpenHere if *opening == Opening::ChooseFolder => PickItem::new("Choose this folder", listing.path.display().to_string()),
            FolderRow::OpenHere => PickItem::new("Open this folder", listing.path.display().to_string()),
            FolderRow::New => PickItem::new("New folder...", ""),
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
/// itself, or a new one in it; or the files of the plugin asked for), then the folders to go
/// into, then the one above.
fn folder_rows(listing: &Listing, opening: &Opening) -> Vec<FolderRow> {
    let here = opening.is_folder().then_some([FolderRow::OpenHere, FolderRow::New]);
    let opens = |entry: &Entry| match opening {
        Opening::ProjectFile { kind, .. } => !entry.folder && entry.kind.as_ref() == Some(kind),
        Opening::Folder | Opening::ChooseFolder => false,
    };
    let files = listing.entries.iter().filter(|entry| opens(entry)).map(|entry| FolderRow::Open(entry.path.clone()));
    let folders = listing.entries.iter().filter(|entry| entry.folder).map(|entry| FolderRow::Enter(entry.path.clone()));
    let parent = listing.parent.clone().map(FolderRow::Enter);
    here.into_iter().flatten().chain(files).chain(folders).chain(parent).collect()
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

    use code_code_core::Ide;
    use code_code_core::plugin::Plugins;
    use code_code_core::plugin::remote::{Flow as _, FlowAnswer, FlowStep, Found, Opening};
    use code_code_core::runtime::{self, Model};
    use code_code_remote_protocol::{Entry, Listing};

    use super::{FolderRow, OpenProject, ReachMachine, folder_query, folder_rows, parse_ssh_hosts};
    use crate::hosts::{Hosts, Reach};
    use crate::machine::CodeCodeMachine;

    /// An engine with machines `names` added, and what reaches them.
    fn with_machines(names: &[&str]) -> (Model<Ide>, Reach) {
        let ide = Ide::in_memory(Plugins::new(Vec::new(), Vec::new()));
        let reach = Reach::new(&Hosts::default(), ide.read().events());
        for name in names {
            ide.update(|ide| ide.add_machine("code-code", CodeCodeMachine::added(name, &reach)));
        }
        (ide, reach)
    }

    fn names(ide: &Model<Ide>) -> Vec<String> {
        ide.read().machines().iter().map(|entry| entry.name()).collect()
    }

    #[test]
    fn an_edited_machine_keeps_its_place_its_lead_and_its_program() {
        let (ide, reach) = with_machines(&["a.invalid", "b.invalid"]);
        reach.hosts.set_program("a.invalid", "/opt/code-code");
        ide.update(|ide| ide.show_lead(Some("a.invalid"))).unwrap();
        reach.prepare_edit("a.invalid", "me@c.invalid").unwrap();
        let machine = CodeCodeMachine::added("me@c.invalid", &reach);
        ide.update(|ide| ide.add_found("code-code", Found::Edited { was: "a.invalid".into(), machine })).unwrap();
        assert_eq!(names(&ide), ["me@c.invalid", "b.invalid"]);
        assert_eq!(ide.read().lead_machine().map(|machine| machine.name()).as_deref(), Some("me@c.invalid"));
        assert_eq!(reach.hosts.program("me@c.invalid").as_deref(), Some("/opt/code-code"));
        assert!(reach.hosts.added_machine("a.invalid").is_none());
    }

    #[test]
    fn a_machine_is_not_edited_into_another_one_added() {
        let (ide, reach) = with_machines(&["a.invalid", "b.invalid"]);
        let flow = ReachMachine::edit("a.invalid", &reach);
        let FlowStep::Pick(first) = runtime::block_on(flow.start()) else {
            panic!("the address isn't asked");
        };
        assert_eq!(first.query, "a.invalid");
        let FlowStep::Pick(again) = runtime::block_on(flow.answer(FlowAnswer::Typed("b.invalid".into()))) else {
            panic!("another machine's address was taken");
        };
        assert_eq!(again.query, "b.invalid");
        assert!(again.title.unwrap().contains("b.invalid is added already"));
        assert_eq!(names(&ide), ["a.invalid", "b.invalid"]);
    }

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
                    FolderRow::New => "new".to_string(),
                    FolderRow::Enter(path) => format!("enter {}", path.display()),
                    FolderRow::Open(path) => format!("open {}", path.display()),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&Opening::Folder), ["open here", "new", "enter /src/Api", "enter /"]);
        assert_eq!(shown(&Opening::ChooseFolder), ["open here", "new", "enter /src/Api", "enter /"]);
        let dotnet = Opening::ProjectFile { kind: "dotnet".into(), label: "Open .net Solution...".into() };
        assert_eq!(shown(&dotnet), ["open /src/Api.slnx", "enter /src/Api", "enter /"]);
    }

    #[test]
    fn a_new_folder_s_name_is_asked_for_in_the_folder_shown() {
        let (_ide, reach) = with_machines(&["a.invalid"]);
        let flow = OpenProject::new("a.invalid", Opening::Folder, &reach);
        flow.show(Listing { path: "/src".into(), parent: Some("/".into()), entries: Vec::new() }, None);
        let FlowStep::Ask(question) = runtime::block_on(flow.answer(FlowAnswer::Item(1))) else {
            panic!("the name isn't asked");
        };
        assert_eq!(question.prompt, "Name of the new folder in /src");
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
