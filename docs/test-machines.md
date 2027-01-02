# Test machines: plan

> **Status (2027-01-02): runs on this machine and on test machines are built (steps 1, 2 and 4), the rest is a
> design.** What was built otherwise than planned here is in [What is built](#what-is-built), and goes before the sections it
> is about; the names of what is not built are proposals. What was tried is in [What was tried](#what-was-tried), what is not
> settled in [Open questions](#open-questions).

Run a project's tests with one mechanism, on this machine or on a test machine, with the files
exactly as they are here, uncommitted changes included, and see each test live.

## What is built

See D-52, and [the MCP tools](mcp.md#test-machines). Otherwise than planned below:

- **One row for each checkout, not for each run.** The copy is a project of the test machine, with its runs in its
  Tests tab. It is where a new project goes in the list, moves as one, and stays until it is closed, which deletes it.
  Its row has a flask in the color of test machines, over the branch and the computer it came from.
- **The phone has the tests on the Run page** of a project, and of a copy.
- **The Lead of a test machine is green,** with a flask for its crown, wherever a Lead is golden.
- **The choice of machine is at the top of the Tests tab,** and lists the test machines that are connected. Nothing connects
  to the others to ask them. The one chosen is connected to when a run needs it, after those before it.
- **A run ends with the connection.** It is `interrupted` in the project, and stops there.
- **The protocol keeps its version.** `OfferTests`, `SendTestFiles`, `RunTests` and `EndTests` are requests, and
  `TestsHeard` is what the machine says of them. The project's machine reads the tests from what the command prints.
- **There is no `list_test_machines` or `close_test_run`:** `list_machines` and `close_project` do it. `choose_test_machine` is new.

Left for later, besides steps 3 and 5 to 7: finding the tests there (**Find Tests** works on the project's own machine), runs
at once and the disk limit, files added or left out by the project's settings, asking before the first time a project not in
Git is sent, and editing protection for the copies.

## 1. What it is

- **A test machine is any code-code with "test machine" switched on.** It keeps its projects, its
  Lead and its terminals. The switch is kept on that machine, so it is set once, for everyone who
  sees it.
- **Any project of files can be tested, in Git or not.** A SQL server has no files, so it cannot.
- **A test run is a command, not an AI model.** code-code runs it, and its exit code says whether it
  passed. A test machine needs no agent, and a run there has no chat.
- **The runs show in the project,** in the **Tests** tab of its right panel, whoever started them and wherever
  they run. They have no thread and no chat (D-50).
- **The project's machine does not steer a run.** It asks for it once and gets the report at the end.
- **On the test machine a run shows as a row**, among the projects, with a test icon. Two rows can be
  of the same project. Opened, it lists the tests the same way.
- **The agent chooses where**, here or on a test machine, and every view says where it runs.

Out of scope for now: machines rented on demand, containers, debugging a test there, splitting one
project's tests over several machines. CI stays the last check before a release.

## 2. Which test machines a project can use

The machines its own machine added and those below them, at any depth, when they are test machines.
Never the parent's, nor those of its siblings. This is how machines are seen today (D-19), and
nothing is announced or connected upward. Its own machine always runs its tests too, switched on or
not (section 4).

```text
PC
├── testA
└── workpc
    ├── testB
    └── buildbox
        └── testC
```

| A project on | can use, besides its own machine |
| --- | --- |
| PC | `testA`, `workpc/testB`, `workpc/buildbox/testC` |
| workpc | `testB`, `buildbox/testC` |
| buildbox | `testC` |

To let workpc use `testA` too, add `testA` on workpc.

Today a machine hears of those further down only once it connected to the ones in between. The list
of test machines therefore connects to them level by level when it opens:

- It asks no password meanwhile. A machine that needs one says so, and choosing it asks.
- It leaves alone a machine the user disconnected.
- It does not go into a machine that is already on the way to it (two machines that added each other).
- One that is off shows as offline, with nothing below it.

## 3. Switching it on

- There: **Use as Test Machine** in the command palette.
- From a machine that sees it: right-click its row > **Use as Test Machine**. Many have no screen.
- An agent: `set_test_machine`, with `machine`.

Its settings, kept there too:

| Setting | At first |
| --- | --- |
| Runs at once | 1 |
| Disk space for the tests' folders | 100 GB |

Off is the default. Switched off, it takes no new run from other machines, and the ones it has go on
to their end.
It needs the project's toolchain, and Git only for the projects that use it. A core started for a
window ends with the last window (D-38), so a machine used only for tests runs `code-code serve`.

Anyone who can connect to a machine can already open a terminal on it, so the switch gives nobody
new rights over it. What a run may ask of the project's machine is limited in section 7.

## 4. Starting a run, and where

An agent calls `run_tests`, in place of running the command in its own shell. The user has **Run
Tests...** in the command palette, the run toolbar's menu and the project's menu, which asks for:

1. Where: this machine, or a test machine, each with its system and what it does now (`Linux · free`,
   `Windows · 2 queued`).
2. The command: those the project's plugin offers, the ones used before, or one typed.

Both are remembered with the project, and **Run Tests Again** uses them without asking. Open
documents are saved first, as F5 does. What is tested is the checkout the thread works in.

| | On this machine | On a test machine |
| --- | --- | --- |
| Files | the checkout itself, nothing is copied | sent, as they were when asked for (section 6) |
| Edits during the run | can change its result, as in a terminal | do not reach it |
| Needs | nothing | the machine reached, and the toolchain there |

**Where, when nobody says:** the place chosen for the project, else this machine. An agent may name
another. It is told which test machines there are, their system and how busy they are, and when one is
worth it: a long run, a busy machine here, or another system. With no test machine it always runs
here. A test machine that cannot be reached is an error, never a quiet run here: the user would
believe it passed on Windows.

**Each machine has one queue for all its runs**, its own projects' included. So agents of several
threads that test at the same moment wait for each other, in place of loading the machine together.

## 5. How runs show

### In the project: the Tests tab

- **Every run is there,** an agent's or the user's, on any machine: the one that goes on, and the earlier
  ones under it, each with the machine it is on.
- **No model works during a run**, so a run that passes costs no tokens.
- **Who asked is told once, at the end.** The agent that called `run_tests` ends its turn and is woken
  with the report, in its own thread (D-42). It hears nothing before that, and nothing for a run the user started.
- **Earlier runs stay** while the project is open, also after the test machine cleaned up.

What still goes between the two machines during a run is between the two cores, with no agent in it:
the test machine asks for a file or history it lacks (section 7), and a list of tests somebody looks
at is kept live. With nobody looking, nothing is sent until the report.

### On the test machine: a row

```text
▾ testbox
  ┌──┐ Shop
  │.N│ main
  └──┘
  ┌──┐ code-code                     ◐ 212/840
  │⚗ │ 0.0.41 · andrei@box
  └──┘
  ┌──┐ code-code                     queued
  │⚗ │ fix-login · andrei@box
  └──┘
  ┌──┐ Shop                          ✕ 3 failed
  │⚗ │ andrei@workpc
  └──┘
```

- **Place:** after the machine's own projects, before the machines it added. Running first, then the
  queue in its order, then the ended ones, newest first. They are not dragged.
- **Icon:** a test flask in the color of the project's kind, in the tile of a project's icon.
- **First line:** the project's name, and its state: sending, queued, running, passed, failed,
  stopped, or interrupted (the test machine was restarted).
- **Second line:** the branch, when it has one, and the machine the project is on. That tells apart
  two rows of one project. The tooltip adds the command, when it was asked for and the version.
- **Everyone who sees the machine sees all its runs**, as with its projects. Collapsed, the machine's
  row shows how many run there.
- **No chat.** An ended row stays until it is closed, or until the next run of the same checkout takes
  its folder. The report stays in the project.

Runs of a machine's own projects, tested on itself, show only in those projects.

### The list of tests, the same in both

The project and the row of a test machine show the same view: a **Tests** tab in the right panel, and the
output in a tab of the editor area.

```text
┌ Tests ─ Explorer ─ Search ─ Changes ┐
│ testbox · cargo test   ◐ 212/840    │
│ ✕ 1 failed                          │
│   ✕ login::keeps_the_name     0.2s  │
│ ◐ running                           │
│   ◐ chat::follow::wakes_once        │
│ ▸ ✓ core                       180  │
│ ▸ ✓ mcp                         31  │
└─────────────────────────────────────┘
```

- **Failed first**, then running, then the rest by package or class, collapsed.
- **A click on a test opens its details** in the editor area: its message, its own output, how long it
  took, and where in the code it is. In the project that opens its file. On the test
  machine it opens the file as it was tested, read-only, since the next run would overwrite an edit.
  Documents cannot be read-only today, so that is part of the work.
- **Several machines:** in the project, each run has its own part of the list, headed by its
  machine. The row of a test machine has only its own run.
- **Menu:** **Stop**, **Run Again** (the files as they are now), **Run Failed Again**, and on the row
  **Open the Project**, when this window sees it, and **Close**.

Each plugin reads the tests from what its tool writes: the lines of `cargo test`, `go test -json`,
`dotnet test`, and of Jest, Vitest, Mocha and `node --test`. A tool that only writes a
report at the end fills the list at the end. A command nobody can read shows its output and exit
code, and no list. The exit code decides in every case: a list that is incomplete never makes a
failed run look passed.

The phone and the terminal UI have the same rows, names and steps.

## 6. Sending the files

Only for a run on a test machine. One way for all projects, which does not depend on Git.

1. The project's machine lists the files: path, size, SHA-256, whether it is executable, and where a
   link points. It keeps the hashes by size and time, so that it reads again only what changed.
2. The test machine answers which contents it lacks.
3. Those are sent in pieces, over the connection there is, so that terminals stay quick meanwhile.
4. The test machine keeps contents by hash. Two worktrees of a project share what is the same.

This happens when the run is asked for, not when its turn comes: what is tested is what was there
then, whatever is edited while it waits. **The hash of the list is the version tested.** Two
machines that show the same one tested the same files. A file that changes while it is sent makes
the project's machine list it again. If files keep changing, the run does not start, and says which.

### Which files

| Project | Root | Left out |
| --- | --- | --- |
| In Git | the whole checkout, since a build often reads files above the project | `.git`, and what `.gitignore` leaves out |
| Not in Git | the project's folder, and its plugin's `watch_roots` (.NET projects outside the solution's folder) | the plugin's `ignored_dir_names` (`bin`, `obj`, `node_modules`, ...) |

- With several roots, they keep their places relative to each other, under the closest folder that
  holds them all. Roots on different Windows drives are refused.
- The project's settings add files to send (`.env`, test data, a `Directory.Build.props` above) and
  files to leave out.
- **The first time, a project not in Git shows how many files would go and how large they are**, with
  the largest folders, before anything is sent. An agent gets the same as an answer, to confirm.

### The folder there

Each checkout has a folder of its own there, known by the machine it is on and its path. It stays
between runs, so that builds are incremental.

- A file that did not change is not touched, so that build tools do not build it again.
- A file deleted here is deleted there only when it was sent. What a build wrote stays.
- No path leads out of the folder: absolute paths, `..` and links out of it are refused.
- Two paths that differ only by case fail on Windows and macOS, with both names.
- Above the disk limit, the folders unused for longest go first, never one of a run that goes on or waits.

### The command

The test machine opens the folder with its own plugin for that kind of project and asks it for the
command, since where `cargo` or `npm` is differs there. Plugins offer what fits them: `cargo test
--workspace`, `go test ./...`, `dotnet test`, and a package's `test` script after installing its
dependencies, which are not sent. A typed command runs in the test machine's shell.

Stopping a run ends everything it started. On the project's own machine the same plugin gives the
same command.

## 7. What a run can ask of the project's machine

The test machine first gets what every run needs. The rest it asks for, over the same connection,
and the core of the project's machine answers, with or without a window.

| What | How |
| --- | --- |
| **Git history** | The folder there has a `.git` with the commits and the folders' listings, and not the contents of older files. Git itself asks for those when something reads them (`git show`, `git diff`, `git blame`). |
| **A file not sent** | `code-code fetch <path>`, from a script or a test. It waits for the file. |
| **A service here** (a database on `localhost:5432`) | The port opens there and leads here. |
| **Secrets** | Given to the one command as environment variables, never written to disk or shown. |

**A test that just opens a file that was not sent gets "file not found"**: the system answers it, and
code-code does not hear of it. So when a run fails and its output names a file that was left out,
it offers **Send It and Run Again**, and the project remembers it. The agent is told the same in the report.

Limits:

- **Only for this run.** What it asks with is made for it, and is worth nothing once it ends. The
  test machine learns nothing else of the machine, and can start nothing there.
- **Only to read**, and only this project: its repository's history, and the files its settings
  allow. An ignored file the settings do not name is refused, with how to allow it, since it may hold
  passwords. Ports and secrets are those named in the settings.
- **The same version.** A file asked for later can have changed since the run was asked for. It is
  sent, and the report says so.
- **When the connection is lost** the run goes on. What it asks waits a minute for the project's
  machine to come back, then fails naming that machine, so that it does not look like a broken test.
  The report is kept there until the project's machine has it.
- The run lists what it asked for. What is asked each time is better sent from the start.

What Git cannot do there: `git status` shows the same changes, but what is staged shows as not
staged. Submodules' files are sent, not their history.

## 8. In the code

### Core (`crates/core`)

- `tests/`: a run and its state, the machine's queue, the switch and its settings, the folders, the
  contents by hash. The queue is saved, so a restart goes on with what waited and marks what ran as
  interrupted. A run here and one elsewhere are the same type, with another place.
- The list of files, which the project's machine makes, and the settings of a project (`solutions[<path>]`).
- `ProjectModel::test_commands`, and the reader of each command's tests, both empty unless the plugin
  gives them. The engine knows no toolchain.
- A run's folder opens as a workspace, so that output, Explorer and the phone work as for a project.
- The project's machine keeps which runs it asked for, to answer them and take their reports after a restart.

### Chat (`crates/agent-chat`, `crates/chat`)

- The agent that asked is woken by what tells agents of work they sent (`follow.rs`).
- Closing its thread stops the runs it waits for (D-40).

### Protocol (`crates/remote-protocol`)

A new protocol version. The machines in between only pass messages on, so only the two ends need it;
an older one shows as not being a test machine.

| Message | From | What |
| --- | --- | --- |
| `WatchTestMachine` / `TestMachine` | client / server | Whether it is one, its system and settings, its runs and their states, and each change |
| `WatchRun` / `RunUpdate` | client / server | The tests and output of one run, live, while somebody looks |
| `RunEnded` / `TakeReport` | server / client | The report, kept there until it was taken |
| `SetTestMachine` | client | Switch it on or off, and its settings |
| `RunTests` | client | Ask for a run: the project, its kind, the command, the list of files |
| `StopRun`, `CloseRun` | client | |
| `RunAsks` / `AnswerRun` | server / client | Contents by hash, a file by path |
| `RunStream` | both | Bytes both ways, for Git and for ports |
| `ResumeRun` | client | After a lost connection: answer for this run again |

`RunAsks` is a question of the server to the client, as `WindowCall` and `TunnelAsks` are. Its first
use is sending the files, so the way back exists from the first step.

### MCP

- `list_test_machines` (system, free or busy, and why one cannot be reached), `set_test_machine`.
- `run_tests`: the command, and where in `on`, because `machine` already says where a tool runs.
  Without `on`, the place chosen for the project. It answers at once with where it runs.
- `list_test_runs`, `get_test_run` (the report, each test, the output), `stop_test_run`, `close_test_run`.
- `test_run_ended` among the events of `wait_for_events`, for clients that are no thread's agent.
- The instructions of a thread's agent say to test with `run_tests`, to end its turn, and that the report
  wakes it.

## 9. Steps

Each one can be used when it is done.

1. **Runs on this machine:** `run_tests`, the queue, waking the agent with the report, and the Tests tab
   with cargo's tests. Desktop and MCP. Done. It is useful alone, and all of it is used by the next steps.
2. **Runs on a test machine:** the switch, sending the files, the rows there. Done, but for what
   [What is built](#what-is-built) leaves for later.
3. **The way back:** Git history, `code-code fetch`, **Send It and Run Again**, lost connections.
4. **The other toolchains' tests:** .NET, Go, Node.js. Done for runs on this machine, with finding the tests
   before they run (`find_tests`). On a test machine they are to be found there, by the same search.
5. **The phone and the terminal UI.**
6. **Ports and secrets.**
7. **Several machines at once** (Linux, Windows, macOS) for one version.

### Tests of it

On temporary folders, with two cores in one test as the remote plugin's tests do:

- The list of files: in Git, not in Git, roots outside the folder, links, a file that changes meanwhile.
- The folder there: unchanged files keep their time, only sent files are deleted, no way out of it.
- The queue: two runs of one checkout, two of different ones, a run of the machine's own, restart, disk limit.
- The agent that asked: the report once, its thread stopped or closed meanwhile.
- Reading the tests: each tool's output as it writes it, cut in any place, and one nobody can read.
- The way back: a file not allowed, a run that ended, a lost connection, through a machine in between.
- The list of test machines: nothing of the parent or its siblings, two machines that added each other.
- By hand: Windows and macOS as test machines, and a large project over a slow connection.

## What was tried

On 2027-01-01, on one Linux machine with Git 2.56, in temporary folders. Git was reached through a
script in place of our connection (`ext::`), not yet between two machines.

- A clone of this repository without files' contents (`--filter=blob:none`) took 1 MB, against 53 MB
  of `.git` here. `git log` asked for nothing more. An old file was asked for once, at its first reading.
- With such a `.git` put over files copied separately, `git status` showed the same as the original,
  an untracked file included, without asking for contents. `git diff` and `git show` of an older
  commit asked for what they needed.
- With the script gone, Git failed with a clear error.

## Other ways considered

- **rsync over ssh**, as CLion does: needs rsync at both ends, which Windows lacks, and ssh from here
  to each machine, which one below another may not have.
- **[Crabbox](https://github.com/openclaw/crabbox)**, the closest existing tool (MIT): it also runs
  uncommitted changes on one's own machines. It has a list of machines and connections of its own,
  and would not show in code-code.
- **A Git snapshot pushed there:** simpler, and no use for projects not in Git.
- **Building here and sending only the binaries** (cargo-nextest archives): Rust only, same system
  only, and the build is the heavy part.
- **A virtual disk** that brings a file when it is opened: made differently on each system, and some
  need administrator rights. Worth it only for projects with many large files of which a test reads few.

## Open questions

1. **The disk limit** of 100 GB: this repository's own `target` is 127 GB here, after many builds.
2. **Windows and macOS:** which machines are there to try step 2 on, besides Linux?
