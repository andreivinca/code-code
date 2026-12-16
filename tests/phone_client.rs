//! The phone's client ([`code_code_remote_client`]) against this code-code, as
//! SSH would run it on a computer: `code-code --remote-stdio`, relaying to a
//! `code-code serve`. Both run in a home of the test's own, with folders and a
//! port of their own, so they never meet the code-code of the user running it.
//! Only where the environment moves those folders: on Windows they are the
//! user's own, whatever the environment says.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use code_code_remote_client::{Event, Session};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::UnboundedReceiver;

/// How long code-code may take to start or to answer.
const PATIENCE: Duration = Duration::from_secs(60);

/// A computer with code-code serving a project, in a folder of the test's own.
struct Computer {
    root: tempfile::TempDir,
    /// `code-code serve`, stopped when dropped.
    _server: Child,
}

impl Computer {
    /// code-code serving the folder project `work/api` of its home.
    async fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        for dir in ["home/work/api", "home/work/web", "config", "data", "run", "state", "cache"] {
            std::fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(root.path().join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let config = app_dir(root.path(), "config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("state.json"), format!("{{\"mcp_port\":{port}}}")).unwrap();
        let server = code_code(root.path()).arg("serve").arg(root.path().join("home/work/api")).spawn().unwrap();
        let computer = Self { root, _server: server };
        let endpoint = app_dir(computer.root.path(), "run").join("remote.json");
        let started = tokio::time::Instant::now();
        while !endpoint.exists() {
            assert!(started.elapsed() < PATIENCE, "code-code serve didn't start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        computer
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// The phone's session, through the relay SSH would run.
    async fn connect(&self) -> (Session, UnboundedReceiver<Event>, Child) {
        let mut relay = code_code(self.root.path()).arg("--remote-stdio").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let stream = tokio::io::join(relay.stdout.take().unwrap(), relay.stdin.take().unwrap());
        let (session, events) = tokio::time::timeout(PATIENCE, Session::connect(stream)).await.unwrap().unwrap();
        (session, events, relay)
    }
}

/// code-code's folder that the XDG variable of `xdg` (`config`, `run`) moves
/// into the computer in `root`. macOS keeps both in the home's Application Support.
fn app_dir(root: &Path, xdg: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        root.join("home/Library/Application Support/code-code")
    } else {
        root.join(xdg).join("code-code")
    }
}

/// code-code, with the home and folders of the computer in `root`.
fn code_code(root: &Path) -> Command {
    let dir = |name: &str| root.join(name);
    let mut command = Command::new(env!("CARGO_BIN_EXE_code-code"));
    command
        .env("HOME", dir("home"))
        .env("XDG_CONFIG_HOME", dir("config"))
        .env("XDG_DATA_HOME", dir("data"))
        .env("XDG_RUNTIME_DIR", dir("run"))
        .env("XDG_STATE_HOME", dir("state"))
        .env("XDG_CACHE_HOME", dir("cache"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

#[tokio::test]
async fn the_phone_watches_the_projects_of_a_computer_without_attaching() {
    let computer = Computer::start().await;
    let (session, mut events, _relay) = computer.connect().await;
    assert_eq!(session.welcome().home, Some(computer.home()));

    let projects = session.watch_projects().await.unwrap();
    let api = computer.home().join("work/api");
    assert_eq!(projects.iter().map(|project| &project.dir).collect::<Vec<_>>(), [&api]);

    let listing = session.list_directory(Some(computer.home().join("work"))).await.unwrap();
    let names: Vec<&str> = listing.entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["api", "web"]);

    let web = computer.home().join("work/web");
    let opened = session.open_project(web.clone()).await.unwrap();
    assert_eq!(opened.dir, web);
    let changed = loop {
        match tokio::time::timeout(PATIENCE, events.recv()).await.unwrap() {
            Some(Event::Projects(projects)) if projects.len() == 2 => break projects,
            Some(Event::Projects(_)) => {}
            other => panic!("the list didn't change: {other:?}"),
        }
    };
    assert!(changed.iter().any(|project| project.dir == web));
}

#[tokio::test]
async fn the_phone_runs_the_tools_of_a_computer() {
    let computer = Computer::start().await;
    let (session, _, _relay) = computer.connect().await;
    let listed = session.tool("list_projects", serde_json::json!({})).await.unwrap();
    assert!(listed.to_string().contains("api"), "{listed}");
    assert!(session.tool("no_such_tool", serde_json::json!({})).await.is_err());
}
