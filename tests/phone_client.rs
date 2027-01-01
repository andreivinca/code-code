//! The phone's client ([`code_code_remote_client`]) against this code-code, as
//! SSH would run it on a computer: `code-code --remote-stdio`, relaying to a
//! `code-code serve`. Both run in a home of the test's own, with folders and a
//! port of their own, so they never meet the code-code of the user running it.
//! Only where the environment moves those folders: on Windows they are the
//! user's own, whatever the environment says.
#![cfg(unix)]

mod home;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use code_code_core::plugin::Capabilities;
use code_code_core::plugin::remote::Caller;
use code_code_core::plugin::view::FormValues;
use code_code_remote_client::{Event, Session, calls};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::UnboundedReceiver;

use home::{Home, app_dir, environment, free_port};

/// How long code-code may take to start or to answer.
const PATIENCE: Duration = Duration::from_secs(60);

/// The name the phone gives the computers it connects to.
const PHONE: &str = "a phone";

/// The password of the computer another one added.
const PASSWORD: &str = "hunter2";

/// An `ssh` that runs what it is given with the variables `{there}`, once its askpass
/// helper gave it `{password}` in one of three tries. What it runs has no helper, as
/// `ssh` passes none on. While a file `away` is beside it, the computer isn't reached.
const SSH: &str = r#"#!/bin/sh
if [ -e "$(dirname "$0")/away" ]; then
  echo "No route to host" >&2
  exit 255
fi
while [ "$1" != -- ]; do
  [ $# -gt 0 ] || exit 1
  shift
done
shift
for try in 1 2 3; do
  given=$("$SSH_ASKPASS" "me@far's password: ") || break
  if [ "$given" = "{password}" ]; then
    unset SSH_ASKPASS SSH_ASKPASS_REQUIRE CODE_CODE_ASKPASS
    exec env{there} sh -c "$*"
  fi
done
echo "Permission denied (publickey,password)." >&2
exit 255
"#;

/// A computer with code-code serving a project, in a folder of the test's own.
struct Computer {
    /// Its home and folders, removed when dropped.
    _home: Home,
    /// The folder they are in.
    root: PathBuf,
    port: u16,
    /// `code-code serve`, stopped when dropped.
    server: Child,
}

impl Computer {
    /// code-code serving the folder project `work/api` of its home.
    async fn start() -> Self {
        Self::start_with(serde_json::json!([]), |_| {}).await
    }

    /// code-code serving as [`Computer::start`]'s, which added `far` as the machine
    /// `far`. Its `ssh` runs what it is given on `far`, once it was given [`PASSWORD`] as
    /// `ssh` asks for it, and forwards no ports, so that it connects through code-code's
    /// relay there.
    async fn start_before(far: &Computer) -> Self {
        let machines = serde_json::json!([{ "plugin": "code-code", "data": { "host": "far", "program": env!("CARGO_BIN_EXE_code-code") } }]);
        let there: String = environment(&far.root).iter().map(|(name, value)| format!(" {name}='{}'", value.display())).collect();
        let ssh = SSH.replace("{password}", PASSWORD).replace("{there}", &there);
        Self::start_with(machines, |root| {
            use std::os::unix::fs::PermissionsExt as _;
            let path = root.join("bin/ssh");
            std::fs::write(&path, ssh).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        })
        .await
    }

    /// code-code serving the folder project `work/api` of its home, with `machines`
    /// added as its state keeps them, once `prepare` had its way with its folder.
    async fn start_with(machines: serde_json::Value, prepare: impl FnOnce(&Path)) -> Self {
        let port = free_port();
        let home = Home::new(port, machines);
        let root = home.root.clone();
        prepare(&root);
        let server = code_code(&root).arg("serve").arg(root.join("home/work/api")).spawn().unwrap();
        let computer = Self { _home: home, root, port, server };
        let endpoint = app_dir(&computer.root, "run").join("remote.json");
        let started = tokio::time::Instant::now();
        while !endpoint.exists() {
            assert!(started.elapsed() < PATIENCE, "code-code serve didn't start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        computer
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The phone's session, through the relay SSH would run.
    async fn connect(&self) -> (Session, UnboundedReceiver<Event>, Child) {
        let mut relay = code_code(&self.root).arg("--remote-stdio").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let stream = tokio::io::join(relay.stdout.take().unwrap(), relay.stdin.take().unwrap());
        let (session, events) = tokio::time::timeout(PATIENCE, Session::connect(stream, &Caller::named(PHONE))).await.unwrap().unwrap();
        (session, events, relay)
    }
}

/// code-code, with the home and folders of the computer in `root` and the
/// programs in its `bin` before the others.
fn code_code(root: &Path) -> Command {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(root.join("bin")).chain(std::env::split_paths(&inherited))).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_code-code"));
    command
        .envs(environment(root))
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

/// An external HTTP client with no thread or folder uses the active project's
/// original files without opening the chat host.
#[tokio::test]
async fn external_http_tools_need_no_chat_host() {
    use std::io::{Read as _, Write as _};
    use serde_json::{Value, json};

    let computer = Computer::start().await;
    let api = computer.home().join("work/api");
    let file = api.join("external.txt");
    let body = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "initialize" },
        { "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "get_status", "arguments": {} } },
        { "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "write_file", "arguments": { "path": file, "text": "external" } } }
    ]).to_string();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", computer.port)).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    write!(stream, "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let result: Value = serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert!(result[0]["result"]["instructions"].is_string(), "{result}");
    let status: Value = serde_json::from_str(result[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(status["project"], json!(api));
    assert_eq!(result[2]["result"]["isError"], false, "{result}");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "external");
    assert!(!computer.root.join("chat").exists());
}

#[tokio::test]
async fn the_phone_watches_the_projects_of_a_computer_without_attaching() {
    let computer = Computer::start().await;
    let (session, mut events, _relay) = computer.connect().await;
    assert_eq!(session.welcome().home, Some(computer.home()));

    let projects = session.call(calls::watch_projects()).await.unwrap();
    let api = computer.home().join("work/api");
    assert_eq!(projects.iter().map(|project| &project.dir).collect::<Vec<_>>(), [&api]);

    let listing = session.call(calls::list_directory(Some(computer.home().join("work")))).await.unwrap();
    let names: Vec<&str> = listing.entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["api", "web"]);

    let work = computer.home().join("work");
    let created = session.call(calls::create_folder(work.clone(), "new".into())).await.unwrap();
    assert_eq!((&created.path, created.entries.len()), (&work.join("new"), 0));
    assert!(created.path.is_dir());
    for refused in ["new", "../other", ""] {
        session.call(calls::create_folder(work.clone(), refused.into())).await.unwrap_err();
    }

    let web = computer.home().join("work/web");
    let opened = session.call(calls::open_project(web.clone())).await.unwrap();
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

/// A computer knows the clients connected to it by the names they said, until they go.
#[tokio::test]
async fn a_computer_knows_who_is_connected_to_it() {
    let computer = Computer::start().await;
    let (first, _, _relay) = computer.connect().await;
    let (second, _, _second_relay) = computer.connect().await;
    assert_eq!(clients(&first).await, [PHONE, PHONE]);
    second.close();
    let started = tokio::time::Instant::now();
    while clients(&first).await != [PHONE] {
        assert!(started.elapsed() < PATIENCE, "the client that went is still listed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The names of the clients connected to the computer of `session`.
async fn clients(session: &Session) -> Vec<String> {
    let listed = session.call(calls::tool("list_machines", serde_json::json!({}))).await.unwrap();
    listed["clients"].as_array().unwrap().iter().map(|client| client["computer"].as_str().unwrap().to_owned()).collect()
}

/// A code-code that was killed leaves behind where it took connections. The next connection
/// starts another one, though a program that says nothing listens there by now.
#[tokio::test]
async fn a_computer_whose_code_code_was_killed_starts_another() {
    let mut computer = Computer::start().await;
    computer.server.kill().await.unwrap();
    let left = app_dir(&computer.root, "config").join("core.json");
    let stranger = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut address: serde_json::Value = serde_json::from_slice(&std::fs::read(&left).unwrap()).unwrap();
    address["port"] = stranger.local_addr().unwrap().port().into();
    std::fs::write(&left, address.to_string()).unwrap();

    let (session, _, _relay) = computer.connect().await;
    let home = session.welcome().home.clone();
    let stopped = code_code(&computer.root).args(["stop", "--discard"]).status().await.unwrap();
    assert_eq!(home, Some(computer.home()));
    assert!(stopped.success(), "the code-code started in its place still runs");
}

/// The phone reaches a computer another one added through that one, whose
/// code-code runs `ssh` to it: the phone is asked for the password `ssh` wants, once.
#[tokio::test]
async fn the_phone_reaches_a_computer_through_the_one_that_added_it() {
    let far = Computer::start().await;
    let near = Computer::start_before(&far).await;
    let (session, _, _relay) = near.connect().await;
    assert_eq!(session.call(calls::watch_machines()).await.unwrap(), ["far"]);
    let (questions, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let connect = |machine: &'static str| {
        let (session, questions) = (session.clone(), questions.clone());
        tokio::spawn(async move { tokio::time::timeout(PATIENCE, session.connect_through(machine, questions)).await.unwrap() })
    };
    assert!(connect("nowhere").await.unwrap().is_err());

    let declined = connect("far");
    drop(asked.recv().await.unwrap());
    let refused = declined.await.unwrap().err().unwrap().to_string();
    assert_eq!(refused, "Permission denied (publickey,password).");

    let connecting = connect("far");
    for typed in ["wrong", PASSWORD] {
        let question = asked.recv().await.unwrap();
        assert_eq!((question.prompt.as_str(), question.secret), ("me@far's password: ", true));
        question.answer(Some(typed.into()));
    }
    let (first, _events) = connecting.await.unwrap().unwrap();
    first.close();
    let (through, _events) = connect("far").await.unwrap().unwrap();
    assert!(asked.try_recv().is_err(), "the password was asked again");
    assert_eq!(through.welcome().home, Some(far.home()));
    assert!(clients(&through).await.contains(&PHONE.to_owned()), "the far computer doesn't know the phone");
    let web = far.home().join("work/web");
    through.call(calls::open_project(web.clone())).await.unwrap();
    let there: Vec<PathBuf> = through.call(calls::watch_projects()).await.unwrap().into_iter().map(|project| project.dir).collect();
    assert_eq!(there, [far.home().join("work/api"), web]);
    let here = session.call(calls::list_projects()).await.unwrap();
    assert_eq!(here.len(), 1, "the project opened on the computer in between");
}

/// A computer that lost the one it added shows it online again once the phone got there
/// through it, asking nobody for the password the phone gave.
#[tokio::test]
async fn a_computer_the_phone_goes_through_connects_again_to_the_one_it_added() {
    let far = Computer::start().await;
    let near = Computer::start_before(&far).await;
    let (session, _, _relay) = near.connect().await;
    let away = near.root.join("bin/away");
    std::fs::write(&away, "").unwrap();
    session.call(calls::tool("list_remote_directory", serde_json::json!({ "host": "far" }))).await.unwrap_err();
    assert_eq!(connection_to_far(&session).await, "offline");
    std::fs::remove_file(away).unwrap();

    let (questions, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let connecting = tokio::spawn({
        let session = session.clone();
        async move { tokio::time::timeout(PATIENCE, session.connect_through("far", questions)).await.unwrap() }
    });
    asked.recv().await.unwrap().answer(Some(PASSWORD.into()));
    let (through, _events) = connecting.await.unwrap().unwrap();
    let started = tokio::time::Instant::now();
    while connection_to_far(&session).await != "online" {
        assert!(started.elapsed() < PATIENCE, "the computer in between didn't connect");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    through.close();
    assert_eq!(connection_to_far(&session).await, "online", "its connection ended with the phone's");
}

/// How the computer of `session` says its connection to the machine `far` is.
async fn connection_to_far(session: &Session) -> String {
    let listed = session.call(calls::tool("list_machines", serde_json::json!({}))).await.unwrap();
    let far = listed["machines"].as_array().unwrap().iter().find(|machine| machine["host"] == "far").unwrap();
    far["connection"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn the_phone_runs_the_tools_of_a_computer() {
    let computer = Computer::start().await;
    let (session, _, _relay) = computer.connect().await;
    let listed = session.call(calls::tool("list_projects", serde_json::json!({}))).await.unwrap();
    assert!(listed.to_string().contains("api"), "{listed}");
    assert!(session.call(calls::tool("no_such_tool", serde_json::json!({}))).await.is_err());
    let machines = session.call(calls::tool("list_machines", serde_json::json!({}))).await.unwrap();
    assert!(machines["load_here"]["memory"]["used_bytes"].as_u64().is_some_and(|used| used > 0), "{machines}");
}

/// The phone knows a SQL server's pages from what the computer says as it connects. A
/// query is opened, written, read and closed there with the phone's tools, though no
/// server answers at the address.
#[tokio::test]
async fn the_phone_writes_a_query_of_a_sql_server() {
    use serde_json::json;
    let computer = Computer::start().await;
    let (session, _, _relay) = computer.connect().await;
    let look = session.welcome().looks.iter().find(|look| look.kind == "sql").unwrap();
    assert_eq!(look.capabilities, Capabilities { files: false, tree: true, runs_text: true });

    let values = FormValues::from([("name".into(), "shop".into()), ("connection_string".into(), "postgres://app@127.0.0.1:1/shop".into())]);
    let project = session.call(calls::create_project("sql".into(), values)).await.unwrap().path;
    let opened = session.call(calls::tool("open_query", json!({ "project": project }))).await.unwrap();
    let document = &opened["document"];
    session.call(calls::tool("set_query_text", json!({ "project": project, "document": document, "text": "select 1" }))).await.unwrap();
    let query = session.call(calls::tool("get_query", json!({ "project": project, "document": document }))).await.unwrap();
    assert_eq!((&query["text"], &query["running"]), (&json!("select 1"), &json!(false)));
    session.call(calls::tool("close_query", json!({ "project": project, "document": document }))).await.unwrap();
    assert!(session.call(calls::tool("get_query", json!({ "project": project, "document": document }))).await.is_err());
}

/// A jump addresses the caller even when another device most recently
/// showed the project. Neither phone needs an editor on the server.
#[tokio::test]
async fn mcp_navigation_targets_one_viewer_at_the_requested_position() {
    use serde_json::json;
    let computer = Computer::start().await;
    let (a, _, _relay_a) = computer.connect().await;
    let (b, _, _relay_b) = computer.connect().await;
    let project = computer.home().join("work/api");
    let path = project.join("example.rs");
    std::fs::write(&path, "first\nsecond\n").unwrap();
    let mut one = a.watch_navigation(project.clone(), None).await.unwrap();
    let mut two = b.watch_navigation(project.clone(), None).await.unwrap();
    a.call(calls::tool("open_file", json!({ "project": project, "path": path, "line": 2, "column": 4 }))).await.unwrap();
    let jump = tokio::time::timeout(PATIENCE, one.next_location()).await.unwrap().unwrap();
    assert_eq!(jump, (path, 2, 4));
    assert!(tokio::time::timeout(Duration::from_millis(100), two.next_location()).await.is_err());
    let status = a.call(calls::tool("get_status", json!({ "project": project }))).await.unwrap();
    assert_eq!(status["open_files"], json!([]));
}

/// Text and binary reads do not touch the desktop's open documents.
#[tokio::test]
async fn phone_reads_leave_the_desktop_tabs_alone() {
    use serde_json::json;

    let computer = Computer::start().await;
    let (session, _, _relay) = computer.connect().await;
    let project = computer.home().join("work/api");
    let icon = include_bytes!("../assets/code-code.ico");
    let desktop = project.join("desktop.ico");
    let phone = project.join("phone.ico");
    std::fs::write(&desktop, icon).unwrap();
    std::fs::write(&phone, icon).unwrap();
    session.call(calls::tool("open_file", json!({ "project": project, "path": desktop }))).await.unwrap();

    let status = || session.call(calls::tool("get_status", json!({ "project": project })));
    let before = status().await.unwrap();
    for file in [desktop.clone(), phone.clone()] {
        assert_eq!(session.read_bytes(project.clone(), None, file).await.unwrap(), icon);
    }
    let raw = project.join("raw.bin");
    std::fs::write(&raw, [0, 255, 10, 13, 0]).unwrap();
    assert_eq!(session.read_bytes(project.clone(), None, raw).await.unwrap(), [0, 255, 10, 13, 0]);
    std::fs::remove_file(&phone).unwrap();
    assert!(session.read_bytes(project.clone(), None, phone).await.is_err());
    let after = status().await.unwrap();
    assert_eq!(after["open_files"], before["open_files"]);
    assert_eq!(after["active_file"], json!(desktop));
}

/// A revert by the versions the phone was given reverts only what is still as
/// it was given: an edit of the same size, a staged edit, a new commit, a new
/// file rewritten, and a stale last change of a batch each refuse the whole
/// revert; an edit of another file doesn't.
#[tokio::test]
async fn a_revert_takes_only_the_changes_as_the_phone_was_given_them() {
    let computer = Computer::start().await;
    let api = computer.home().join("work/api");
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git").arg("-C").arg(&api).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).stdout(Stdio::null()).status().unwrap();
        assert!(status.success(), "git {args:?}");
    };
    let put = |file: &str, text: &str| std::fs::write(api.join(file), text).unwrap();
    let read = |file: &str| std::fs::read_to_string(api.join(file)).unwrap();
    git(&["init", "-q", "-b", "main"]);
    for file in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        put(file, "committed");
    }
    put("context.txt", "first\nabove\nold\nbelow\nlast\n");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    put("context.txt", "first\nabove\nnew\nbelow\nlast\n");
    for file in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        put(file, "edit-1");
    }
    put("new.txt", "new-1");
    let (session, _, _relay) = computer.connect().await;
    let project = api.to_string_lossy().into_owned();
    for lines in 0..=2 {
        let args = serde_json::json!({ "project": project, "path": api.join("context.txt"), "diff": true, "context_lines": lines });
        let patch = session.call(calls::tool("get_git_changes", args)).await.unwrap();
        let changes = patch["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["relative_path"], "context.txt");
        assert_eq!(changes[0]["context_lines"], lines);
        let diff = changes[0]["diff"].as_str().unwrap();
        assert!(diff.contains("-old\n+new"));
        for (i, line) in ["above", "first"].iter().enumerate() {
            assert_eq!(diff.lines().any(|row| row == format!(" {line}")), i < lines);
        }
        assert_eq!(diff.contains("\n below"), lines >= 1);
        assert_eq!(diff.contains("\n last"), lines >= 2);
    }

    let counted = session.call(calls::tool("get_git_changes", serde_json::json!({ "project": project, "count_only": true }))).await.unwrap();
    let listed = session.call(calls::tool("get_git_changes", serde_json::json!({ "project": project }))).await.unwrap();
    assert_eq!(counted["changed_files"], listed["changes"].as_array().unwrap().len());
    assert_eq!((&counted["repository"], &counted["branch"]), (&listed["repository"], &listed["branch"]));
    assert!(counted.get("changes").is_none());

    let versions = || async {
        let listed = session.call(calls::tool("get_git_changes", serde_json::json!({ "project": project, "include_revert_versions": true }))).await.unwrap();
        let changes = listed["changes"].as_array().unwrap().clone();
        move |rel: &str| {
            let change = changes.iter().find(|change| change["relative_path"] == rel).unwrap();
            serde_json::json!({ "relative_path": rel, "revert_version": change["revert_version"].as_str().unwrap() })
        }
    };
    let revert = |reviewed: Vec<serde_json::Value>| session.call(calls::tool("revert_git_changes", serde_json::json!({ "project": project, "reviewed_changes": reviewed })));

    let seen = versions().await;
    put("a.txt", "edit-2");
    assert!(revert(vec![seen("a.txt")]).await.is_err(), "an edit of the same size wasn't seen");
    assert_eq!(read("a.txt"), "edit-2");

    git(&["add", "b.txt"]);
    assert!(revert(vec![seen("b.txt")]).await.is_err(), "a staged edit wasn't seen");
    assert_eq!(read("b.txt"), "edit-1");

    put("new.txt", "new-2");
    assert!(revert(vec![seen("new.txt")]).await.is_err(), "a rewritten new file wasn't seen");
    assert_eq!(read("new.txt"), "new-2");

    let seen = versions().await;
    put("d.txt", "edit-2");
    assert!(revert(vec![seen("c.txt"), seen("d.txt")]).await.is_err(), "a stale last change of a batch wasn't seen");
    assert_eq!((read("c.txt"), read("d.txt")), ("edit-1".to_owned(), "edit-2".to_owned()));

    let seen = versions().await;
    git(&["commit", "-q", "-m", "more", "--", "b.txt"]);
    assert!(revert(vec![seen("c.txt")]).await.is_err(), "a new commit wasn't seen");
    assert_eq!(read("c.txt"), "edit-1");

    let seen = versions().await;
    put("e.txt", "elsewhere");
    let left = revert(vec![seen("c.txt")]).await.unwrap();
    assert_eq!(read("c.txt"), "committed");
    assert_eq!(read("e.txt"), "elsewhere");
    let changes = left["changes"].as_array().unwrap();
    assert!(changes.iter().all(|change| change["revert_version"].is_string()), "{left}");
    assert!(!changes.iter().any(|change| change["relative_path"] == "c.txt"));
}

#[tokio::test]
async fn phone_reads_only_the_requested_turn_after_later_edits() {
    let computer = Computer::start().await;
    let project = computer.home().join("work/api");
    let path = project.join("a.txt");
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git").current_dir(&project)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    let commit = |text| {
        std::fs::write(&path, text).unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-qm", text]);
        git(&["rev-parse", "HEAD"])
    };
    let before = commit("before");
    let after = commit("edited");
    std::fs::write(&path, "later").unwrap();
    let (session, _, _relay) = computer.connect().await;
    let args = serde_json::json!({"project":project, "comparison":{"Turn":{"before":before,"after":after}}, "include_revert_versions":true});
    let listing = session.call(calls::tool("get_git_changes", args)).await.unwrap();
    assert_eq!(listing["compared"], true);
    assert_eq!(listing["changes"][0]["relative_path"], "a.txt");
    assert!(listing["changes"][0].get("revert_version").is_none());
    for range in [listing["changes"][0]["range"].clone(), serde_json::json!({"Turns":[[before,after]]})] {
        let args = serde_json::json!({"project":project, "path":path, "range":range, "diff":true});
        let patch = session.call(calls::tool("get_git_changes", args)).await.unwrap();
        let diff = patch["changes"][0]["diff"].as_str().unwrap();
        assert!(diff.contains("+edited") && !diff.contains("later"), "{diff}");
    }
}
