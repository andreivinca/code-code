//! A run of the workspace's tests on a test machine: the files are sent as they are now, and
//! what the command prints there is read here as if it ran here.

use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::Context as _;
use sha2::{Digest as _, Sha256};
use smol::channel::{Sender, bounded};

use super::{ActiveRun, TestReader, TestRunEnd, Workspace};
use crate::events::TestRunId;
use crate::hex::hex;
use crate::plugin::remote::{OfferedTests, RemoteMachine, SentTests, TestsHeard, TestsThere};
use crate::runtime::{self, LocalFuture, WeakModel};
use crate::sent_files::{Content, FileList, Piece, SentFolders};
use crate::{git, paths};

/// How much of the files is sent at once: little enough that what else the connection carries
/// does not wait long.
const SENT_AT_ONCE: usize = 512 * 1024;

/// How often the files are listed when they change while they are sent.
const TRIES: usize = 3;

/// How many of the files that cannot be sent the output names.
const LEFT_OUT_NAMED: usize = 10;

/// The test machine a run is asked on.
pub struct TestMachine {
    /// Its name, from the machine the workspace is on.
    pub name: String,
    /// Gives it once it is reached.
    pub reaching: LocalFuture<anyhow::Result<Rc<dyn RemoteMachine>>>,
}

/// The project whose tests run there.
struct Tested {
    path: PathBuf,
    dir: PathBuf,
    kind: String,
    /// The other folders it is made of.
    beside: Vec<PathBuf>,
    /// The names of the folders with the output of its builds.
    ignored: &'static [&'static str],
    command: String,
}

/// What is sent next of the files a machine lacks.
enum Sending {
    Pieces(Vec<Piece>),
    /// A file is no longer what it was listed as.
    Changed,
    Failed(anyhow::Error),
}

impl Workspace {
    /// Run `command`, the one chosen for the project when `None`, on `machine`, with the
    /// project's files as they are now. Documents are saved first, as building does.
    pub fn run_tests_on(&mut self, command: Option<&str>, machine: TestMachine) -> anyhow::Result<TestRunId> {
        let run = self.new_test_run(command)?.on(&machine.name);
        let project = self.project.as_ref().ok_or_else(|| anyhow::anyhow!("There is no project to test here"))?;
        let tested = Tested {
            path: project.path().to_path_buf(),
            dir: project.dir().to_path_buf(),
            kind: project.kind().to_string(),
            beside: project.model().watch_roots(),
            ignored: project.model().ignored_dir_names(),
            command: run.command().to_string(),
        };
        let id = run.id();
        let task = runtime::spawn(carry_out_there(self.this.clone(), id, machine, tested));
        Ok(self.begin_test_run(run, ActiveRun { id, process: None, heard: None, _turn: None, _task: task }))
    }

    /// `sent` bytes of the `total` that the test machine lacks for run `id` are there.
    fn test_run_sends(&mut self, id: TestRunId, sent: u64, total: u64) {
        if let Some(run) = self.test_runs.run_mut(id) {
            run.sends(sent, total);
            self.changed();
        }
    }

    /// The test machines that keep a copy of the project's files which no run uses.
    pub fn machines_with_copies(&self) -> Vec<String> {
        self.test_runs.copies.keys().filter(|machine| self.test_runs.leave_copy_on(machine)).cloned().collect()
    }

    /// Forget the copy of the project's files that the test machine `machine` keeps, which is to be
    /// deleted there: its top folder.
    pub fn forget_test_copy(&mut self, machine: &str) -> anyhow::Result<String> {
        let root = self.test_runs.copies.get(machine).cloned().ok_or_else(|| anyhow::anyhow!("No tests run here left a copy of the project on {machine}"))?;
        anyhow::ensure!(self.test_runs.leave_copy_on(machine), "The project's tests still run on {machine}");
        self.test_runs.copies.remove(machine);
        self.changed();
        Ok(root)
    }

    /// The test machine `machine` keeps a copy of the project's files in its folder `root`.
    pub fn remember_test_copy(&mut self, machine: String, root: String) {
        self.test_runs.copies.insert(machine, root);
        self.changed();
    }

    /// The command of run `id` starts on its test machine, which got no files at the paths
    /// `left_out`. What reads its tests; `None` when the project knows no way to.
    fn test_run_started_there(&mut self, id: TestRunId, left_out: &[String]) -> Option<Box<dyn TestReader>> {
        let run = self.test_runs.run_mut(id)?;
        run.start();
        let reader = self.project.as_ref()?.model().test_reader(run.command());
        self.follow_output_of(id);
        if let Some(said) = said_of(left_out) {
            self.test_run_printed(id, &mut None, vec![said]);
        }
        self.changed();
        reader
    }
}

/// What people are told of the files at `left_out`, which could not be sent.
fn said_of(left_out: &[String]) -> Option<String> {
    let named = left_out.iter().take(LEFT_OUT_NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    match left_out.len() {
        0 => None,
        count if count > LEFT_OUT_NAMED => Some(format!("Not sent to the test machine: {named} and {} more", count - LEFT_OUT_NAMED)),
        _ => Some(format!("Not sent to the test machine: {named}")),
    }
}

/// Run the tests of `tested` on `machine`, for run `id` of `workspace`, to their end.
async fn carry_out_there(workspace: WeakModel<Workspace>, id: TestRunId, machine: TestMachine, tested: Tested) {
    let end = match run_there(&workspace, id, machine, tested).await {
        Ok(end) => end,
        Err(error) => TestRunEnd::NotStarted(format!("{error:#}")),
    };
    let _ = workspace.update(|workspace| workspace.end_test_run(id, |run| run.finish(end)));
}

/// How run `id` ended on `machine`; fails when it did not start there.
async fn run_there(workspace: &WeakModel<Workspace>, id: TestRunId, machine: TestMachine, tested: Tested) -> anyhow::Result<TestRunEnd> {
    let TestMachine { name, reaching } = machine;
    let machine = reaching.await.with_context(|| format!("Could not reach {name}"))?;
    let (folders, tests) = runtime::background(move || sent_tests(tested)).await?;
    let here = folders.root().to_string_lossy().into_owned();
    let (there, left_out) = send_files(workspace, id, machine.as_ref(), &folders).await?;
    let heard = there.run(tests).await?;
    let mut reader = None;
    let mut copy: Option<String> = None;
    while let Ok(next) = heard.recv().await {
        match next {
            TestsHeard::Waits(before) => workspace.update(|workspace| workspace.test_run_waits(id, before))?,
            TestsHeard::Started { root } => {
                copy = Some(root.clone());
                reader = workspace.update(|workspace| {
                    workspace.remember_test_copy(name.clone(), root);
                    workspace.test_run_started_there(id, &left_out)
                })?;
            }
            TestsHeard::Printed(mut lines) => {
                if let Some(copy) = &copy {
                    lines.iter_mut().for_each(|line| *line = line.replace(copy, &here));
                }
                workspace.update(|workspace| workspace.test_run_printed(id, &mut reader, lines))?;
            }
            TestsHeard::Ended(end) => {
                workspace.update(|workspace| workspace.test_run_printed_all(id, &mut reader))?;
                return Ok(end);
            }
        }
    }
    let lost = format!("The connection to {name} ended");
    anyhow::ensure!(copy.is_some(), "{lost}");
    Ok(TestRunEnd::Interrupted(lost))
}

/// The folders of `tested` to send, and what to run on them.
fn sent_tests(tested: Tested) -> anyhow::Result<(SentFolders, SentTests)> {
    let Tested { path, dir, kind, beside, ignored, command } = tested;
    let folders = SentFolders::of(&dir, &beside, ignored);
    let root = folders.root();
    let project = path.strip_prefix(root).with_context(|| format!("{} is not in {}", path.display(), root.display()))?;
    let project = project.components().map(|name| name.as_os_str().to_str()).collect::<Option<Vec<_>>>().with_context(|| format!("{} has a name that is no text", path.display()))?.join("/");
    let branch = git::current_branch(paths::folder_of(&path)).unwrap_or_default();
    let tests = SentTests { root: root.to_string_lossy().into_owned(), project, kind, branch, command };
    Ok((folders, tests))
}

/// Send the files of `folders` as they are now to `machine`, for run `id`: the tests to run on
/// them, and the paths of those that cannot be sent.
async fn send_files(workspace: &WeakModel<Workspace>, id: TestRunId, machine: &dyn RemoteMachine, folders: &SentFolders) -> anyhow::Result<(Rc<dyn TestsThere>, Vec<String>)> {
    for _ in 0..TRIES {
        let listing = folders.clone();
        let listed = runtime::background(move || listing.list()).await?;
        let OfferedTests { missing, tests } = machine.offer_tests(listed.list.clone()).await?;
        let (files, total) = lacking(folders, &listed.list, &missing);
        workspace.update(|workspace| workspace.test_run_sends(id, 0, total))?;
        let (read, reading) = bounded(1);
        let _reading = runtime::background(move || read_files(files, &read));
        let (mut sent, mut changed) = (0, false);
        while let Ok(next) = reading.recv().await {
            match next {
                Sending::Pieces(pieces) => {
                    sent += pieces.iter().map(|piece| piece.bytes.len() as u64).sum::<u64>();
                    tests.send(pieces).await?;
                    workspace.update(|workspace| workspace.test_run_sends(id, sent, total))?;
                }
                Sending::Changed => changed = true,
                Sending::Failed(error) => return Err(error),
            }
        }
        if !changed {
            return Ok((tests, listed.left_out));
        }
    }
    anyhow::bail!("The project's files changed each time they were sent: run the tests again once nothing changes them")
}

/// Where the files of `list` are whose hashes are `missing`, each hash once, and how many bytes
/// they hold.
fn lacking(folders: &SentFolders, list: &FileList, missing: &[String]) -> (Vec<(PathBuf, String)>, u64) {
    let held: HashMap<&str, (&str, u64)> = list
        .files
        .iter()
        .filter_map(|file| match &file.content {
            Content::File { hash, size, .. } => Some((hash.as_str(), (file.path.as_str(), *size))),
            Content::Link { .. } => None,
        })
        .collect();
    let files = missing.iter().filter_map(|hash| held.get(hash.as_str()).map(|(path, _)| (folders.root().join(path), hash.clone())));
    (files.collect(), missing.iter().filter_map(|hash| held.get(hash.as_str())).map(|(_, size)| size).sum())
}

/// Read `files`, each with the hash it was listed with, and hand them to `read` in parts, until
/// one changed or nobody takes them.
fn read_files(files: Vec<(PathBuf, String)>, read: &Sender<Sending>) {
    let mut pieces = Vec::new();
    let mut waiting = 0;
    for (path, hash) in files {
        let whole = read_file(&path, &hash, |piece| {
            waiting += piece.bytes.len();
            pieces.push(piece);
            waiting < SENT_AT_ONCE || {
                waiting = 0;
                read.send_blocking(Sending::Pieces(std::mem::take(&mut pieces))).is_ok()
            }
        });
        let problem = match whole {
            Ok(true) => continue,
            Ok(false) => Sending::Changed,
            Err(error) => Sending::Failed(error.context(format!("Could not read {}", path.display()))),
        };
        let _ = read.send_blocking(problem);
        return;
    }
    if !pieces.is_empty() {
        let _ = read.send_blocking(Sending::Pieces(pieces));
    }
}

/// Hand the file at `path` to `take` in parts, until that says to stop. Whether it still is what
/// `hash` says: its last part is handed over only then.
fn read_file(path: &Path, hash: &str, mut take: impl FnMut(Piece) -> bool) -> anyhow::Result<bool> {
    let mut file = match File::open(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        opened => opened?,
    };
    let mut hasher = Sha256::new();
    let mut next_part = || -> anyhow::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.by_ref().take(SENT_AT_ONCE as u64).read_to_end(&mut bytes)?;
        hasher.update(&bytes);
        Ok(bytes)
    };
    let (mut offset, mut bytes) = (0, next_part()?);
    loop {
        let following = next_part()?;
        if following.is_empty() {
            drop(next_part);
            return Ok(hex(&hasher.finalize()) == hash && take(Piece { hash: hash.to_string(), offset, bytes, last: true }));
        }
        let length = bytes.len() as u64;
        if !take(Piece { hash: hash.to_string(), offset, bytes, last: false }) {
            return Ok(false);
        }
        (offset, bytes) = (offset + length, following);
    }
}
